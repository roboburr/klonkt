/**
 * Je account opheffen (shaer-5k8g).
 *
 * In twee stappen, en dat is Barts keuze. Op het verzoek gaat het account meteen
 * dicht: niemand ziet het nog, en je apps zijn uitgelogd. Veertien dagen later
 * gaat het echt weg. Tot dan kun je nog downloaden, verhuizen, je bedenken, of
 * zeggen dat het nu moet.
 *
 * Er is geen tweede bevestiging na die veertien dagen. Wie nooit terugkomt heeft
 * zijn verzoek al gedaan; een account dat dan alleen maar dicht blijft is niet
 * opgeheven, en dat is wat er beloofd is.
 */
import fs from 'node:fs/promises';
import fsSync from 'node:fs';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import db from '../config/database.js';
import { papEnabled } from '../config/features.js';
import { AUDIO_ROOT, MEDIA_ROOT, resolveAudioPath } from '../config/paths.js';
import { mailerConfigured, sendMail } from '../config/mailer.js';
import * as Guardianship from './guardianship/index.js';
import { AP_CONTEXT, PUBLIC, actorId } from './ap-core.js';
import { fetchActor, enqueueDelivery, getOrCreateKeys, processDeliveryQueue } from './ap-transport.js';
import { buildActor } from './ActivityPubService.js';
import { forgetActor } from './ap-forget.js';
import { endSessionsOf } from './AccountSessions.js';
import { accountVisibilityChanged } from './PapAccounts.js';
import { papMediaHeldBy } from './PapStorage.js';
import { recordPapAudit } from './PapAudit.js';
import { THUMB_SIZES } from './ThumbnailService.js';
import { t } from './i18n.js';

export const CLOSING_DAYS = 14;
export const DELETE_GATE = 'shaer:accountDelete';
const DAY_MS = 24 * 60 * 60 * 1000;

const baseUrl = () => (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
const sitesOf = (userId) => db.prepare('SELECT * FROM sites WHERE owner_id = ? ORDER BY created_at').all(userId);
const json = (text, fallback) => { try { return JSON.parse(text) ?? fallback; } catch { return fallback; } };

/**
 * Waarom kan dit account niet opgeheven worden? Null als het wel kan.
 *
 * 'administrator'  zonder beheerder is er niemand meer die de server beheert
 * 'guardians'      een kind vraagt het eerst aan zijn guardians, net als verhuizen
 */
export function deletionBlocked(userId) {
  if (db.prepare('SELECT role FROM users WHERE id = ?').get(userId)?.role === 'god') return 'administrator';
  const held = sitesOf(userId).some((site) => !Guardianship.wardGateAllowed(
    site.gate_account_delete, Guardianship.listGuardians(site.slug).length > 0));
  return held ? 'guardians' : null;
}

/** Wie past er op dit kind als jij weg bent? De kinderen waar je op past, voor de waarschuwing. */
export function wardsOf(userId) {
  return sitesOf(userId).flatMap((site) => Guardianship.listWards(site.slug)).map((w) => w.other_handle || w.other_uri);
}

export function closingOf(userId) {
  const row = db.prepare('SELECT pap_closing_at, pap_delete_at FROM users WHERE id = ?').get(userId);
  return row?.pap_closing_at ? { since: row.pap_closing_at, deleteAt: row.pap_delete_at } : null;
}

/** Dicht, nu. Alle sessies en apps eruit, behalve de sessie die het vraagt. */
export const requestDeletion = db.transaction((userId, { keepSid = null, now = Date.now() } = {}) => {
  const user = db.prepare('SELECT username, pap_suspended_at, pap_closing_at FROM users WHERE id = ?').get(userId);
  if (!user) return { error: 'unknown' };
  if (user.pap_closing_at) return { error: 'already' };
  if (user.pap_suspended_at) return { error: 'suspended' };
  const blocked = deletionBlocked(userId);
  if (blocked) return { error: blocked };
  const deleteAt = new Date(now + CLOSING_DAYS * DAY_MS).toISOString();
  db.prepare('UPDATE users SET pap_closing_at = ?, pap_delete_at = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
    .run(new Date(now).toISOString(), deleteAt, userId);
  endSessionsOf(userId, { keepSid });
  db.prepare('DELETE FROM push_subscriptions WHERE user_id = ?').run(userId);
  accountVisibilityChanged();
  recordPapAudit(userId, 'account.closing', userId, user.username);
  return { deleteAt };
});

/** Bedacht. Kan niet meer zodra het verwijderen begonnen is. */
export const cancelDeletion = db.transaction((userId, now = Date.now()) => {
  const user = db.prepare('SELECT username, pap_closing_at, pap_delete_at FROM users WHERE id = ?').get(userId);
  if (!user?.pap_closing_at || Date.parse(user.pap_delete_at) <= now) return false;
  db.prepare('UPDATE users SET pap_closing_at = NULL, pap_delete_at = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ?').run(userId);
  accountVisibilityChanged();
  recordPapAudit(userId, 'account.closing.cancelled', userId, user.username);
  return true;
});

// ── Het echte verwijderen ─────────────────────────────────────────

/**
 * Alles wat aan een account hangt, per sleutel. Met de hand en niet afgeleid uit
 * het schema: `slug` is bij posts iets anders dan bij ap_followers, en een te
 * gulle DELETE is niet terug te draaien. test/pap-departure.test.js loopt het
 * echte schema na en faalt op een tabel die hier niet staat.
 */
export const ACCOUNT_TABLES = {
  slug: [
    ['ap_attention_requests', 'ward_slug'], ['ap_blocks', 'slug'], ['ap_delivery', 'slug'],
    ['ap_door_follows', 'slug'], ['ap_door_subscribers', 'slug'], ['ap_follow_reviews', 'guardian_slug'],
    ['ap_followers', 'slug'], ['ap_following', 'slug'], ['ap_gate_requests', 'slug'],
    ['ap_gated_offers', 'slug'], ['ap_gated_reviews', 'guardian_slug'], ['ap_gated_sent', 'guardian_slug'],
    ['ap_gated_votes', 'slug'], ['ap_guardian_attention', 'ward_slug'], ['ap_guardian_events', 'slug'],
    ['ap_guardian_offer_accepts', 'slug'], ['ap_guardian_offers', 'slug'], ['ap_guardianships', 'slug'],
    ['ap_lapses', 'ward_slug'], ['ap_library_followers', 'slug'], ['ap_video_followers', 'slug'], ['ap_video_announced', 'slug'], ['ap_mentions', 'slug'],
    ['ap_migration', 'slug'], ['ap_moves', 'slug'], ['ap_my_reactions', 'site_slug'], ['ap_sent_reactions', 'site_slug'], ['ap_outbox', 'site_slug'],
    ['ap_pending_follows', 'ward_slug'], ['ap_pending_outgoing_follows', 'ward_slug'],
    ['ap_read_markers', 'slug'], ['ap_reports', 'slug'], ['ap_thread_read_markers', 'slug'], ['ap_timeline', 'slug'],
    ['identity_proof_clients', 'slug'], ['oauth_codes', 'site_slug'], ['oauth_tokens', 'site_slug'],
    ['pap_moderation_actions', 'slug'],
    // Als laatste: de triggers op de tabellen hierboven schrijven hier nog in.
    ['ap_feed_state', 'slug'],
  ],
  post: [
    ['ap_interactions', 'post_id'], ['ap_rejected_objects', 'post_id'], ['comments', 'post_id'],
    ['poll_votes', 'post_id'], ['posts_fts', 'post_id'],
  ],
  site: [
    ['audio_tracks', 'site_id'], ['conversations', 'site_id'], ['link_clicks', 'site_id'], ['media', 'site_id'],
    ['newsletters', 'site_id'], ['paid_entitlements', 'site_id'], ['paid_patreon', 'site_id'],
    ['playlists', 'site_id'], ['posts', 'site_id'], ['shows', 'site_id'], ['site_members', 'site_id'],
    ['stat_daily', 'site_id'], ['stat_referrer', 'site_id'], ['stat_visitor_day', 'site_id'], ['subscribers', 'site_id'],
    ['videos', 'site_id'],   // alleen uit de webeditor, en die heeft een PAP niet: geen bestanden
  ],
  user: [
    ['comments', 'author_id'], ['messages', 'author_id'], ['conversations', 'user_a_id'], ['conversations', 'user_b_id'],
    ['notifications', 'user_id'], ['oauth_codes', 'user_id'], ['oauth_tokens', 'user_id'],
    ['pap_media_owners', 'user_id'], ['posts', 'author_id'], ['push_subscriptions', 'user_id'], ['site_members', 'user_id'],
    ['account_app_use', 'user_id'], ['videos', 'user_id'],
  ],
};

/**
 * De bestanden van dit account, als paden onder MEDIA_ROOT of AUDIO_ROOT.
 *
 * Wat hij uploadde staat op zijn naam. Een oudere profielfoto niet; die telt
 * alleen als niemand anders hem gebruikt. Een plaatje waar hij alleen naar
 * verwees is van een ander en blijft dus staan, en wat hij iemand persoonlijk
 * stuurde gaat over op naam van die ander.
 */
function filesOf(userId, sites) {
  const media = new Set();
  for (const { path: file } of db.prepare('SELECT path FROM pap_media_owners WHERE user_id = ?').all(userId)) {
    // Wat hij iemand persoonlijk stuurde hoort bij dat gesprek, en dat blijft heel.
    // Het bestand gaat over op naam van de ander; heft die ook op, dan op de volgende.
    const holder = papMediaHeldBy(file, userId);
    if (holder) db.prepare('UPDATE pap_media_owners SET user_id = ? WHERE path = ?').run(holder, file);
    else media.add(file);
  }
  const photos = [db.prepare('SELECT avatar_url FROM users WHERE id = ?').get(userId)?.avatar_url, ...sites.map((s) => s.profile_photo)];
  for (const url of photos) {
    if (typeof url !== 'string' || !url.startsWith('/media/avatars/')) continue;
    const file = url.slice('/media/'.length);
    const shared = db.prepare(`SELECT 1 WHERE EXISTS (SELECT 1 FROM pap_media_owners WHERE path = @file AND user_id <> @userId)
      OR EXISTS (SELECT 1 FROM sites WHERE profile_photo = @url AND owner_id <> @userId)
      OR EXISTS (SELECT 1 FROM users WHERE avatar_url = @url AND id <> @userId)`).get({ file, url, userId });
    if (!shared) media.add(file);
  }
  const audio = sites.flatMap((s) => db.prepare('SELECT storage_path FROM media WHERE site_id = ?').all(s.id))
    .map((r) => resolveAudioPath(r.storage_path, fsSync))
    .filter((file) => file && file.startsWith(path.resolve(AUDIO_ROOT) + path.sep));
  return { media: [...media], audio };
}

/** Wat nog van schijf moet staat in pap_departed, zodat een herstart ertussen niets laat liggen. */
async function removeFiles(slug) {
  const row = db.prepare('SELECT files FROM pap_departed WHERE slug = ?').get(slug);
  const { media = [], audio = [] } = json(row?.files, {});
  const root = path.resolve(MEDIA_ROOT);
  const targets = [...audio];
  for (const rel of media) {
    const file = path.resolve(root, rel);
    if (!file.startsWith(root + path.sep)) continue;
    const posters = ['.poster.jpg', '.poster.png'];
    targets.push(file, ...posters.map((ext) => file + ext));
    for (const width of THUMB_SIZES) {
      for (const ext of ['', ...posters]) targets.push(`${path.join(root, '.thumbs', String(width), rel)}${ext}.webp`);
    }
  }
  let failed = 0;
  for (const file of targets) {
    try { await fs.unlink(file); } catch (error) {
      if (error.code === 'ENOENT') continue;
      failed += 1;
      console.error('[PAP] bestand van opgeheven account blijft staan:', file, error.code);
    }
  }
  if (!failed) db.prepare('UPDATE pap_departed SET files = NULL WHERE slug = ?').run(slug);
}

const hostOf = (url) => { try { return new URL(url).host; } catch { return null; } };

/**
 * Elke server die iets van dit account kan hebben: volgers, wie hij volgde, en
 * wie ooit een antwoord of bericht kreeg. Alleen voor een server waar nergens een
 * inbox van bekend is vragen we er een op.
 *
 * `held`: de servers waar iemand een privébericht van hem heeft.
 * @returns {Promise<{inboxes: string[], held: Set<string>}>}
 */
async function serversKnowing(site) {
  const own = `${baseUrl()}/`;
  const inboxes = new Set();
  for (const table of ['ap_followers', 'ap_library_followers']) {
    for (const r of db.prepare(`SELECT inbox, shared_inbox FROM ${table} WHERE slug = ?`).all(site.slug)) inboxes.add(r.shared_inbox || r.inbox);
  }
  for (const r of db.prepare('SELECT inbox FROM ap_following WHERE slug = ?').all(site.slug)) inboxes.add(r.inbox);
  const people = new Set(db.prepare('SELECT other_uri FROM ap_guardianships WHERE slug = ?').all(site.slug).map((r) => r.other_uri));
  const held = new Set();
  for (const r of db.prepare('SELECT reached, to_actor, to_actors, visibility FROM ap_outbox WHERE site_slug = ?').all(site.slug)) {
    const to = [r.to_actor, ...json(r.to_actors, [])].filter(Boolean);
    for (const inbox of json(r.reached, [])) inboxes.add(inbox);
    for (const uri of to) people.add(uri);
    if (r.visibility === 'direct') for (const uri of to) if (!uri.startsWith(own)) held.add(hostOf(uri));
  }
  held.delete(null);
  const elsewhere = [...inboxes].filter((inbox) => hostOf(inbox) && !String(inbox).startsWith(own));
  const covered = new Set(elsewhere.map(hostOf));
  for (const uri of people) {
    const host = hostOf(uri);
    if (!host || covered.has(host) || uri.startsWith(own)) continue;
    covered.add(host);
    const actor = await fetchActor(uri, { asSlug: site.slug }).catch(() => null);
    const inbox = actor && (actor.endpoints?.sharedInbox || actor.inbox);
    if (inbox) elsewhere.push(inbox);
  }
  return { inboxes: elsewhere, held };
}

/**
 * Het afscheid: wat elke server te horen krijgt, klaargezet in de wachtrij.
 *
 * Gewoonlijk één Delete van het account. Maar Mastodon gooit dan ALLES van hem
 * weg, ook zijn privéberichten bij een ander, en een gesprek is van iedereen die
 * erin zit (Barts besluit, 17-12). Een server waar zo'n gesprek ligt krijgt
 * daarom alles los: het profiel leeg, de volgrelaties en likes ingetrokken, en
 * een Delete per bericht dat voor meer mensen was. Wat er dan overblijft is dat
 * gesprek, en een leeg profiel met alleen zijn adres.
 *
 * Een boost van voor 17-12 kan niet los terug: Mastodon zoekt hem op zijn id, en
 * dat bewaarden we toen nog niet (shaer-ql9n).
 *
 * Roep dit aan VOOR het wissen; het geeft terug wat er daarna in de rij moet.
 */
function farewell(site, { inboxes, held }) {
  const me = actorId(baseUrl(), site.slug);
  const note = (id) => `${baseUrl()}/ap/notes/${encodeURIComponent(id)}`;
  const activity = (id, fields) => ({ '@context': AP_CONTEXT, id: `${me}#${id}`, actor: me, ...fields });
  const stamp = Date.now();
  const gone = activity('delete', { type: 'Delete', to: [PUBLIC], object: me });
  const keeps = inboxes.some((inbox) => held.has(hostOf(inbox)));
  if (!keeps) return { keeps, queue: inboxes.map((inbox) => [inbox, gone]) };

  const empty = activity(`update-${stamp}`, { type: 'Update', to: [PUBLIC], object: { ...buildActor(baseUrl(), site), name: '', summary: '' } });
  const objects = [
    ...db.prepare("SELECT id FROM posts WHERE site_id = ? AND COALESCE(ap_visibility, 'public') <> 'direct' AND status <> 'draft'").all(site.id),
    ...db.prepare("SELECT id FROM ap_outbox WHERE site_slug = ? AND COALESCE(visibility, 'public') <> 'direct'").all(site.slug),
  ].map(({ id }) => activity(`delete-${id}`, { type: 'Delete', to: [PUBLIC], object: { id: note(id), type: 'Tombstone' } }));
  const followers = db.prepare('SELECT actor_uri FROM ap_followers WHERE slug = ?').all(site.slug)
    .map(({ actor_uri: uri }, n) => [uri, activity(`reject-${stamp}-${n}`, { type: 'Reject', to: [uri], object: { type: 'Follow', actor: uri, object: me } })]);
  const following = db.prepare('SELECT actor_uri, follow_id FROM ap_following WHERE slug = ?').all(site.slug)
    .map(({ actor_uri: uri, follow_id: id }, n) => [uri, activity(`undo-follow-${stamp}-${n}`, { type: 'Undo', to: [uri], object: { id: id || undefined, type: 'Follow', actor: me, object: uri } })]);
  const reactions = db.prepare(`SELECT r.target_uri AS uri, r.kind, s.activity_id AS sentAs FROM ap_my_reactions r
    LEFT JOIN ap_sent_reactions s ON s.site_slug = r.site_slug AND s.target_uri = r.target_uri AND s.kind = r.kind
    WHERE r.site_slug = ?`).all(site.slug);
  const undo = (type, { uri, sentAs }, n) => activity(`undo-${type.toLowerCase()}-${stamp}-${n}`, {
    type: 'Undo', object: { id: sentAs || `${me}#${type.toLowerCase()}-${n}`, type, actor: me, object: uri } });
  const likes = reactions.filter((r) => r.kind === 'like').map((r, n) => [r.uri, undo('Like', r, n)]);
  // Een boost ging naar al zijn volgers, dus die kan op elke server liggen.
  const boosts = reactions.filter((r) => r.kind === 'boost' && r.sentAs).map((r, n) => undo('Announce', r, n));

  const queue = [];
  const told = new Set();
  for (const inbox of inboxes) {
    const host = hostOf(inbox);
    if (!held.has(host)) { queue.push([inbox, gone]); continue; }
    queue.push([inbox, empty], ...objects.map((a) => [inbox, a]));
    // Wat over één persoon gaat hoeft die server maar één keer te horen.
    if (told.has(host)) continue;
    told.add(host);
    for (const a of boosts) queue.push([inbox, a]);
    for (const [uri, a] of [...followers, ...following, ...likes]) if (hostOf(uri) === host) queue.push([inbox, a]);
  }
  return { keeps, queue };
}

/**
 * De rij doorlopen tot er niets meer lukt. De gewone ronde neemt één bezorging
 * per server per minuut, en een paar duizend losse Deletes duren dan dagen.
 */
async function sendFarewells(slug) {
  const waiting = db.prepare("SELECT COUNT(*) FROM ap_delivery WHERE slug = ? AND datetime(next_at) <= datetime('now')").pluck();
  let stuck = 0;
  for (let left = waiting.get(slug); left > 0 && stuck < 5;) {
    await processDeliveryQueue();
    const now = waiting.get(slug);
    stuck = now < left ? 0 : stuck + 1;
    left = now;
    await sleep(stuck ? 1000 : 100, undefined, { ref: false });
  }
}

/** Eén transactie: óf het account is weg en de Delete staat klaar, óf er is niets gebeurd. */
const erase = db.transaction((userId, servers) => {
  const user = db.prepare('SELECT username, pap_closing_at FROM users WHERE id = ?').get(userId);
  if (!user?.pap_closing_at) return false;
  db.pragma('defer_foreign_keys = ON');
  const sites = sitesOf(userId);
  const files = filesOf(userId, sites);
  recordPapAudit(userId, 'account.deleted', userId, user.username);
  // Eerst wat aan zijn berichten, reacties en gesprekken hangt.
  const posts = 'SELECT id FROM posts WHERE author_id = @userId OR site_id IN (SELECT id FROM sites WHERE owner_id = @userId)';
  for (const [table, column] of ACCOUNT_TABLES.post) {
    if (table === 'comments') db.prepare(`UPDATE comments SET parent_comment_id = NULL WHERE parent_comment_id IN (
      SELECT id FROM comments WHERE author_id = @userId OR post_id IN (${posts}))`).run({ userId });
    db.prepare(`DELETE FROM ${table} WHERE ${column} IN (${posts})`).run({ userId });
  }
  db.prepare(`DELETE FROM messages WHERE conversation_id IN (SELECT id FROM conversations WHERE user_a_id = @userId OR user_b_id = @userId
    OR site_id IN (SELECT id FROM sites WHERE owner_id = @userId))`).run({ userId });
  for (const site of sites) {
    const me = actorId(baseUrl(), site.slug);
    const { keeps, queue } = farewell(site, servers.get(site.slug));
    db.prepare(`DELETE FROM ap_pending_follow_approvals WHERE follow_id IN (SELECT id FROM ap_pending_follows WHERE ward_slug = ?)`).run(site.slug);
    db.prepare(`DELETE FROM ap_outgoing_follow_approvals WHERE follow_id IN (SELECT id FROM ap_pending_outgoing_follows WHERE ward_slug = ?)`).run(site.slug);
    // Wat zijn mede-gebruikers leuk vonden of deelden van hem, voor de berichten zelf weg zijn.
    db.prepare(`DELETE FROM ap_my_reactions WHERE target_uri IN (
      SELECT ? || '/ap/notes/' || id FROM posts WHERE site_id = ?
      UNION SELECT ? || '/ap/notes/' || id FROM ap_outbox WHERE site_slug = ?)`).run(baseUrl(), site.id, baseUrl(), site.slug);
    for (const [table, column] of ACCOUNT_TABLES.site) db.prepare(`DELETE FROM ${table} WHERE ${column} = ?`).run(site.id);
    for (const [table, column] of ACCOUNT_TABLES.slug) db.prepare(`DELETE FROM ${table} WHERE ${column} = ?`).run(site.slug);
    db.prepare("DELETE FROM app_settings WHERE key = 'fedi_notif_seen:' || ?").run(site.slug);
    db.prepare('UPDATE sites SET parent_site_id = NULL WHERE parent_site_id = ?').run(site.id);
    db.prepare('DELETE FROM sites WHERE id = ?').run(site.id);
    forgetActor(me);
    db.prepare(`INSERT INTO pap_departed (slug, files, held) VALUES (?, ?, ?)
      ON CONFLICT(slug) DO UPDATE SET deleted_at = CURRENT_TIMESTAMP, files = excluded.files, held = excluded.held`)
      .run(site.slug, JSON.stringify(site === sites[0] ? files : {}), Number(keeps));
    for (const [inbox, activity] of queue) enqueueDelivery(site.slug, inbox, activity, { tried: false });
  }
  for (const [table, column] of ACCOUNT_TABLES.user) db.prepare(`DELETE FROM ${table} WHERE ${column} = ?`).run(userId);
  endSessionsOf(userId);
  db.prepare('DELETE FROM users WHERE id = ?').run(userId);
  accountVisibilityChanged();
  // Als allerlaatste: elke DELETE hierboven telt zelf nog een wijziging bij.
  for (const key of [userId, ...sites.flatMap((s) => [s.id, s.slug])]) {
    db.prepare("DELETE FROM live_revisions WHERE substr(topic, -length(@key) - 1) = ':' || @key").run({ key });
  }
  // De korte gebeurtenissenlog (shaer-1lt4) noemt auteurs en object-ids, ook in
  // de Krant van anderen, en de DELETEs hierboven schreven er net nog bij. Het
  // zijn alleen hints: wie ze mist haalt zijn vak gewoon op. Dus alles weg.
  db.prepare('DELETE FROM live_events').run();
  return true;
});

const busy = new Set();

/**
 * Nu echt weg. Alleen voor een account dat al dicht is.
 * @returns {Promise<boolean>} of het verwijderd is
 */
export async function deleteAccount(userId) {
  const user = db.prepare('SELECT email, lang, pap_closing_at FROM users WHERE id = ?').get(userId);
  if (!user?.pap_closing_at || busy.has(userId)) return false;
  busy.add(userId);
  try {
    // Vanaf hier is annuleren voorbij (zie cancelDeletion): de guardians hieronder
    // horen dat hij gaat, en dat is niet terug te nemen.
    db.prepare('UPDATE users SET pap_delete_at = ? WHERE id = ?').run(new Date().toISOString(), userId);
    const sites = sitesOf(userId);
    const servers = new Map();
    for (const site of sites) {
      getOrCreateKeys(site.slug);
      servers.set(site.slug, await serversKnowing(site));
      for (const ward of Guardianship.listWards(site.slug)) {
        // Is hij de enige guardian, dan weigert dit (FEP-633c 3.3) en houdt het
        // kind zijn grenzen. Daar waarschuwt de pagina vooraf voor.
        await Guardianship.endGuardianship(site, ward.other_uri).catch((error) => console.error('[PAP] guardianship niet beëindigd:', error.message));
      }
    }
    if (!erase.immediate(userId, servers)) return false;
    for (const site of sites) await removeFiles(site.slug);
    console.log('[PAP] account opgeheven:', sites.map((s) => s.slug).join(', ') || userId);
    for (const site of sites) sendFarewells(site.slug).catch((error) => console.error('[PAP] afscheid:', error));
    await mail(user, 'deleted', { name: sites.map((s) => `@${s.slug}@${new URL(baseUrl()).host}`).join(', ') });
    return true;
  } finally { busy.delete(userId); }
}

async function mail(user, what, vars) {
  if (!user?.email || !mailerConfigured()) return;
  const lang = user.lang || 'en';
  try {
    await sendMail({ to: user.email, subject: t(lang, `del.mail_${what}_subject`, vars), text: t(lang, `del.mail_${what}_text`, vars) });
  } catch (error) { console.error('[PAP] mail over opheffen niet verstuurd:', error.message); }
}

/** Het bericht bij het verzoek. Ook een waarschuwing, als je het zelf niet was. */
export function mailClosing(userId, { name, date, url }) {
  return mail(db.prepare('SELECT email, lang FROM users WHERE id = ?').get(userId), 'closing', { name, date, url });
}

/** Wie aan de beurt is, en wat er van eerdere keren nog ligt. */
export async function processDepartures(now = Date.now()) {
  const due = db.prepare('SELECT id FROM users WHERE pap_closing_at IS NOT NULL AND pap_delete_at <= ?').all(new Date(now).toISOString());
  for (const { id } of due) await deleteAccount(id).catch((error) => console.error('[PAP] opheffen mislukt:', id, error));
  for (const { slug } of db.prepare('SELECT slug FROM pap_departed WHERE files IS NOT NULL').all()) await removeFiles(slug);
  // De sleutel blijft tot de Delete overal is, en nog twee dagen: sommige servers
  // controleren hem pas later. Daarna is ook het adres weg.
  db.prepare(`DELETE FROM ap_keys WHERE slug IN (SELECT slug FROM pap_departed WHERE datetime(deleted_at) < datetime(?, '-2 days'))
    AND NOT EXISTS (SELECT 1 FROM ap_delivery d WHERE d.slug = ap_keys.slug)`).run(new Date(now).toISOString());
}

export function startDepartures() {
  if (!papEnabled()) return;
  const run = () => processDepartures().catch((error) => console.error('[PAP] opheffen:', error));
  setTimeout(run, 10_000).unref();
  setInterval(run, 60 * 60 * 1000).unref();
}
