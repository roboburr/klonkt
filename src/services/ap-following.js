/**
 * ap-following.js — de volgwinkel (stap 7 van shaer-drc).
 *
 * Alles rond ap_following: WebFinger, de statements, de lijst en de
 * auto-boost-knop, en de drie federatiehandelingen (followActor,
 * resolveRemoteActor, unfollowActor).
 *
 * fwStmts exporteert mee: de Accept-tak van de inbox en de verhuizing
 * (FEP-7628) schrijven de winkel bij en blijven in de dienst wonen -- zelfde
 * verhouding als tlStmts bij ap-timeline. De poortwachter (gateOutgoingFollow)
 * en zijn goedkeuring (performApprovedFollow) blijven daar ook: de eerste komt
 * hier via injectie binnen, de tweede roept followActor gewoon via de dienst
 * aan, en zo is er geen kring.
 */
import db from '../config/database.js';
import * as Guardianship from './guardianship/index.js';
import { papActorVisible, papSiteMuted } from './PapAccounts.js';
import { safeUrl, actorId, AP_CONTEXT } from './ap-core.js';
import { safeFetch, signedGetJson, fetchActor, getOrCreateKeys, deliverWithRetry, deliverNowOrQueue } from './ap-transport.js';

// De werktuigen uit de dienstlaag; ActivityPubService vult ze onderaan.
let movedRefusal, gateOutgoingFollow, actorInfo, rid, backfillFromOutbox,
  deliverToActor;
export function wireFollowing(deps) {
  ({ movedRefusal, gateOutgoingFollow, actorInfo, rid, backfillFromOutbox,
    deliverToActor } = deps);
}

// ── Fediverse CLIENT: follow accounts + home timeline ─────────────
// Resolve an @user@domain handle to its actor URL via WebFinger.
export async function webfingerResolve(handle) {
  const h = String(handle || '').trim().replace(/^@/, '');
  const parts = h.split('@');
  if (parts.length !== 2 || !parts[0] || !parts[1]) return null;
  const acct = `${parts[0]}@${parts[1]}`;
  try {
    const r = await safeFetch(`https://${parts[1]}/.well-known/webfinger?resource=acct:${encodeURIComponent(acct)}`,
      { headers: { Accept: 'application/jrd+json, application/json' } });
    if (!r.ok) return null;
    const jrd = await r.json();
    const link = (jrd.links || []).find((l) => l.rel === 'self' && /activity\+json|ld\+json/.test(l.type || ''));
    return safeUrl(link ? link.href : '') || null;
  } catch { return null; }
}

let _insFw, _delFw, _listFw, _accFw, _accFwByActor, _oneFw, _setAB, _sentFw, _deleteSentFw, _accFwEarlier, _resendFw;
export function fwStmts() {
  if (!_insFw) {
    _insFw = db.prepare('INSERT OR REPLACE INTO ap_following (slug, actor_uri, handle, name, icon, url, inbox, follow_id, status, auto_boost, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,CURRENT_TIMESTAMP)');
    _delFw = db.prepare('DELETE FROM ap_following WHERE slug = ? AND actor_uri = ?');
    _listFw = db.prepare('SELECT * FROM ap_following WHERE slug = ? ORDER BY created_at DESC');
    _accFw = db.prepare("UPDATE ap_following SET status = 'accepted' WHERE follow_id = ?");
    // Terugval als de Accept ons follow-id niet teruggeeft (zie de Accept-tak
    // in handleInbox): dan is het paar dat we WEL zeker weten (deze site, deze
    // actor) genoeg, mits de rij nog op pending staat.
    _accFwByActor = db.prepare("UPDATE ap_following SET status = 'accepted' WHERE slug = ? AND actor_uri = ? AND status = 'pending'");
    _oneFw = db.prepare('SELECT * FROM ap_following WHERE slug = ? AND actor_uri = ?');
    _setAB = db.prepare('UPDATE ap_following SET auto_boost = ? WHERE slug = ? AND actor_uri = ?');
    // `waiting`: het verzoek staat nog in de bezorgrij, dus het is er nog niet.
    _sentFw = db.prepare(`SELECT f.*, EXISTS (SELECT 1 FROM ap_delivery d WHERE d.inbox = f.inbox AND d.slug = f.slug
        AND json_extract(d.body, '$.id') = f.follow_id) AS waiting FROM ap_following f WHERE slug = ? AND status = 'pending' AND follow_id IS NOT NULL
      AND ${papActorVisible('f.actor_uri')} ORDER BY created_at DESC`);
    _deleteSentFw = db.prepare("DELETE FROM ap_following WHERE slug = ? AND actor_uri = ? AND follow_id = ? AND status = 'pending'");
    // Na opnieuw versturen: een Accept op een eerder id van hetzelfde verzoek
    // telt ook, en dan is dat het id dat de ander kent (nodig voor een Undo).
    _accFwEarlier = db.prepare(`UPDATE ap_following SET status = 'accepted', follow_id = @fid
      WHERE actor_uri = @actor AND status = 'pending'
      AND EXISTS (SELECT 1 FROM json_each(earlier_follow_ids) WHERE value = @fid)`);
    _resendFw = db.prepare(`UPDATE ap_following SET follow_id = @next, earlier_follow_ids = @earlier, inbox = @inbox, follow_failed_at = NULL
      WHERE slug = @slug AND actor_uri = @actor AND follow_id = @old AND status = 'pending'`);
  }
  return { ins: _insFw, del: _delFw, list: _listFw, acc: _accFw, accByActor: _accFwByActor, accEarlier: _accFwEarlier, one: _oneFw, setAB: _setAB };
}
export function listFollowing(slug) { return fwStmts().list.all(slug); }
export function listSentFollowRequests(slug) {
  fwStmts();
  return _sentFw.all(slug).map((row) => ({ ...row, sent_at: followSentAt(row) || row.created_at }));
}

/** Hoe het met een verstuurd verzoek staat: aangekomen, nog onderweg, of na vijf dagen opgegeven. */
export function followDelivery(row) { return row.follow_failed_at ? 'failed' : row.waiting ? 'waiting' : 'sent'; }

// Wanneer dit verzoek voor het laatst de deur uit ging: dat staat in zijn id
// (#follow-<ms>-<staart>), ook na opnieuw versturen.
function followSentAt(row) { return Number(/#follow-(\d{13})-/.exec(row?.follow_id || '')?.[1]) || null; }

/** De eerdere follow-ids van dit verzoek; leeg als het nooit opnieuw is verstuurd. */
export function earlierFollowIds(row) {
  try { const ids = JSON.parse(row?.earlier_follow_ids || '[]'); return Array.isArray(ids) ? ids : []; } catch { return []; }
}

// Toggle auto-boost ("feature") on an account we already follow.
export function setAutoBoost(slug, actorUri, on) {
  try { fwStmts().setAB.run(on ? 1 : 0, slug, actorUri); } catch { /* ignore */ }
  // Featuring an account → AP-native catch-up so the Cirkel isn't empty until they next
  // post (push doesn't backfill history-before-follow). Fire-and-forget pull, sends nothing.
  if (on) backfillFromOutbox(slug, actorUri).catch(() => {});
  return { ok: true };
}

// Resolve a Klonkt/AP actor URL from a site root: a Klonkt site's root 302s to
// /ap/users/<slug> (content negotiation; Location may be relative). Used by
// followActor for bare-domain follows.
// NB: the old auto-migration of legacy Cirkels (circle_links -> AP follows) was
// REMOVED on 2026-06-26 — it auto-sent Follows on boot, which violates "the code
// never throws anything into the fediverse automatically" (would surprise-Follow
// for some operators at scale). The dead circle_links table stays as harmless dead
// data; an operator restores an old cirkel by re-following in /following (their click).
async function resolveApActor(siteUrl) {
  // Via safeFetch (shaer-yawk). Het domein typt een ingelogde gebruiker, en op
  // PAP is dat elke account: met de kale fetch() kon die de server een naam
  // laten opvragen die naar binnen wijst, en aan de status en de Location-
  // header aflezen wat daar draait. Nul redirects: we willen de Location van
  // de eerste hop zelf, niet waar hij heen leidt -- en dat adres gaat daarna
  // ook weer door safeFetch.
  try {
    const r = await safeFetch(siteUrl, { headers: { Accept: 'application/activity+json' } }, 0);
    if (r.status >= 300 && r.status < 400) { const loc = r.headers.get('location'); if (loc) return new URL(loc, siteUrl).href; }
    if (r.ok) return siteUrl;
  } catch { /* unreachable */ }
  return null;
}

export async function followActor(site, handle, autoBoost = false, { approved = false } = {}) {
  const _mv = movedRefusal(site, 'follow'); if (_mv) return _mv;
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  if (!base || !site || !site.slug) return { error: 'config' };
  // DE POORT STAAT HIER, en niet alleen in de C2S-outbox (shaer-p729, Barts
  // melding 8-8: de volgverzoeken van Esmee kwamen nooit bij haar guardians
  // aan). Hij stond in `case 'Follow'` van de outbox -- dus alleen als je via
  // Shaer volgt. Volgde het kind vanuit Klonkts eigen webinterface, dan werd er
  // geen verzoek aangemaakt, ging er niets naar de guardians, en was er dus ook
  // niets om te beantwoorden. Precies dezelfde deur-naast-de-poort als bij de
  // antwoordpoort vanmiddag (shaer-r4c).
  //
  // Merk op wat het NIET was: niet dat een guardian elders het niet kon
  // beantwoorden. Die weg werkt en levert een Offer af bij de externe guardian.
  // Er kwam alleen nooit iets aan om af te leveren.
  //
  // `approved` is de enige doorlaat, voor performApprovedFollow: zonder dat zou
  // een goedgekeurd verzoek opnieuw op de poort stuiten en voor eeuwig wachten.

  // Accept any of: a profile/actor URL, an @user@host handle (WebFinger), or a
  // bare site domain (site.com) — for a single-actor site (Klonkt etc.) the root
  // resolves to its AP actor, so you can follow a site by just its domain.
  const s = String(handle || '').trim();
  let actorUrl;
  if (/^https?:\/\//i.test(s)) actorUrl = safeUrl(s) || null;
  else if (s.includes('@')) actorUrl = await webfingerResolve(s);
  else if (/^[a-z0-9.-]+\.[a-z]{2,}/i.test(s)) actorUrl = await resolveApActor('https://' + s.replace(/^\/+|\/+$/g, ''));
  else actorUrl = null;
  if (!actorUrl) return { error: 'not_found' };
  // NA het oplossen, want een kind volgt net zo goed met @naam@server of een
  // kaal domein. Zou de poort alleen naar de ruwe invoer kijken, dan is elke
  // handle een sluiproute -- en dat is precies de fout die we hier repareren,
  // een maat kleiner.
  if (!approved) {
    const held = await gateOutgoingFollow(site, actorUrl);
    if (held) return { held: true, id: held.id, status: held.status || 'pending' };
  }
  // SIGNED, as this actor: an authorized-fetch instance refuses an anonymous
  // GET of the actor doc, which made following from a boost silently fail
  // (Robins melding, 31-7). Signed, the other side sees who asks.
  const actor = await signedGetJson(site.slug, actorUrl);
  if (!actor || !actor.id || !actor.inbox) return { error: 'unreachable' };
  const ai = actorInfo(actor, actor.id);
  const existing = fwStmts().one.get(site.slug, actor.id);
  if (existing?.follow_id) {
    if (autoBoost && !existing.auto_boost) setAutoBoost(site.slug, actor.id, true);
    return { ok: true, name: ai.name, handle: ai.handle, actor: actor.id, followId: existing.follow_id, pending: existing.status === 'pending' };
  }
  const me = actorId(base, site.slug);
  const keys = getOrCreateKeys(site.slug);
  const followId = `${me}#follow-${Date.now()}-${rid()}`;
  fwStmts().ins.run(site.slug, actor.id, ai.handle, ai.name, ai.icon, ai.url, actor.inbox, followId, 'pending', autoBoost ? 1 : 0);
  const follow = { '@context': AP_CONTEXT, id: followId, type: 'Follow', actor: me, object: actor.id };
  // Deliver via the retry queue: a Follow that fails the first attempt (peer down,
  // timeout, transient 5xx) is retried with backoff instead of staying stuck on
  // 'pending' forever — the Accept can only come back once the Follow lands.
  await deliverWithRetry(site.slug, actor.inbox, follow, `${me}#main-key`, keys.private_pem);
  console.log('[AP] follow', site.slug, '→', actor.id);
  // Follow + feature in one step → backfill their recent posts into the Cirkel right away.
  if (autoBoost) backfillFromOutbox(site.slug, actor.id).catch(() => {});
  // A ward's guardians are TOLD about a new follow (Robins verzoek, 31-7):
  // a follow brings new content into the child's feed, and the village
  // should know the door opened. A direct note per guardian, best-effort;
  // FEP-633c 5.3 gates inbound follows, the outbound notice is Shaer policy
  // for now (bead: spec-vraag).
  try {
    const guardians = Guardianship.listGuardians(site.slug);
    if (guardians.length) {
      const meRef = actorId(base, site.slug);
      const esc = (t) => String(t).replace(/[<>&]/g, (c) => ({ '<': '&lt;', '>': '&gt;', '&': '&amp;' }[c]));
      const label = esc(ai.name || ai.handle || actor.id);
      for (const g of guardians) {
        const note = {
          id: `${meRef}/follow-notice/${Date.now().toString(36)}${rid()}`,
          type: 'Note', attributedTo: meRef, to: [g.other_uri],
          tag: [{ type: 'Mention', href: g.other_uri }],
          content: `<p>👀 ${esc(site.title || site.slug)} is now following ${label}.</p>`,
        };
        deliverToActor(site, g.other_uri, { id: `${note.id}#create`, type: 'Create', actor: meRef, to: [g.other_uri], object: note })
          .catch(() => { /* retried by the queue */ });
      }
      console.log('[AP] follow notice →', guardians.length, 'guardian(s) of', site.slug);
    }
  } catch { /* geen guardians is geen fout */ }
  const pending = fwStmts().one.get(site.slug, actor.id)?.status === 'pending';
  return { ok: true, name: ai.name, handle: ai.handle, actor: actor.id, followId, pending };
}

// Resolve a profile URL or @handle to a followable remote actor (for the
// authorize_interaction "Follow" flow). Returns display fields + inbox, or null
// when it isn't a reachable actor (e.g. the input was a post, not a profile).
//
// ONDERTEKEND ALLEEN ALS DE AANROEPER DE SITE NOEMT (opts.asSlug). Een instance
// met authorized fetch (mastodon.social) geeft een onbetekende GET een 401, en
// dan leek een bestaand profiel te ontbreken -- terwijl een ander Mastodon
// zonder die instelling het wel toonde. fetchActor probeert eerst onbetekend en
// tekent pas als dat niet lukt.
//
// Tekenen is deze site die voor het verzoek instaat, met haar eigen sleutel.
// Dat mag alleen namens een ingelogde beheerder van die site: de zoekbalk
// (achter mayLookUp) en /authorize_interaction (requireSiteManager) zijn de
// enige die asSlug meegeven. Zonder opts blijft dit onbetekend.
export async function resolveRemoteActor(input, opts = {}) {
  const s = String(input || '').trim();
  const actorUrl = /^https?:\/\//i.test(s) ? (safeUrl(s) || null) : await webfingerResolve(s);
  if (!actorUrl) return null;
  const actor = await fetchActor(actorUrl, opts.asSlug ? { asSlug: opts.asSlug } : {}).catch(() => null);
  if (!actor || !actor.id || !actor.inbox) return null;
  const ai = actorInfo(actor, actor.id);
  return { actor_uri: actor.id, actor_name: ai.name, actor_handle: ai.handle, actor_url: ai.url, actor_icon: ai.icon, inbox: actor.inbox };
}

function deliverFollowUndo(site, row) {
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  const me = actorId(base, site.slug);
  const keys = getOrCreateKeys(site.slug);
  const undo = { '@context': AP_CONTEXT, id: `${me}/undo/${Date.now()}-${rid()}`, type: 'Undo', actor: me,
    object: { id: row.follow_id, type: 'Follow', actor: me, object: row.actor_uri } };
  return deliverWithRetry(site.slug, row.inbox, undo, `${me}#main-key`, keys.private_pem);
}

export async function retractFollowRequest(site, actorUri, followId) {
  if (typeof actorUri !== 'string' || !actorUri || typeof followId !== 'string' || !followId) {
    return { status: 400, error: 'invalid_follow_retraction' };
  }
  const row = fwStmts().one.get(site.slug, actorUri);
  // Alleen dit openstaande verzoek mag weg, ook als de ontvanger het intussen heeft geaccepteerd.
  if (row?.follow_id !== followId || !_deleteSentFw.run(site.slug, actorUri, followId).changes) {
    return { status: 404, error: 'sent_follow_request_not_found' };
  }
  if (row.inbox) await deliverFollowUndo(site, row);
  return { status: 202, url: actorUri };
}

const RESEND_WAIT_MS = 60 * 1000;
const EARLIER_IDS_MAX = 20;

/**
 * Hetzelfde verzoek nog eens, met behoud van de rij en dus van Uitgelicht
 * (shaer-jyon). Voor een verzoek dat nooit aankwam, en voor een Accept die wij
 * misten: wie ons al als volger heeft, antwoordt op een herhaalde Follow opnieuw.
 *
 * Met een NIEUW id, want sommige servers slaan een activiteit die ze al zagen
 * over. Andere antwoorden juist met het eerste id dat ze kenden; daarom blijven
 * de oude ids bij de rij staan.
 *
 * Geeft { status: 202, id, delivery: 'sent' | 'queued' }, of { held } bij een ward.
 */
export async function resendFollowRequest(site, actorUri) {
  const moved = movedRefusal(site, 'follow'); if (moved) return { status: 409, ...moved };
  if (typeof actorUri !== 'string' || !actorUri) return { status: 400, error: 'invalid_follow_resend' };
  if (papSiteMuted(site.slug)) return { status: 403, error: 'not_federating' };
  const row = fwStmts().one.get(site.slug, actorUri);
  if (!row?.follow_id || row.status !== 'pending') return { status: 404, error: 'sent_follow_request_not_found' };
  // Een dubbele klik is geen tweede verzoek.
  if (!row.follow_failed_at && Date.now() - (followSentAt(row) || 0) < RESEND_WAIT_MS) return { status: 202, id: row.follow_id, delivery: 'sent' };
  // Dezelfde poort als bij volgen: is dit intussen een ward, dan beslissen de guardians.
  const held = await gateOutgoingFollow(site, actorUri);
  if (held) return { status: 202, id: held.id, held: true, decision: held.status || 'pending' };

  // Hun inbox kan verhuisd zijn sinds de eerste keer; onbereikbaar is geen
  // bezwaar, dan zorgt de wachtrij voor de rest.
  const actor = await signedGetJson(site.slug, actorUri).catch(() => null);
  const inbox = (actor?.id === actorUri && safeUrl(actor.inbox)) || row.inbox;
  if (!inbox) return { status: 502, error: 'unreachable' };

  const me = actorId((process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, ''), site.slug);
  const next = `${me}#follow-${Date.now()}-${rid()}`;
  const earlier = JSON.stringify([...earlierFollowIds(row), row.follow_id].slice(-EARLIER_IDS_MAX));
  // Tijdens het ophalen kan het verzoek zijn beantwoord of ingetrokken.
  if (!_resendFw.run({ slug: site.slug, actor: actorUri, old: row.follow_id, next, earlier, inbox }).changes) {
    return { status: 404, error: 'sent_follow_request_not_found' };
  }
  // Wacht het vorige nog in de rij, dan neemt dit zijn plaats in.
  db.prepare("DELETE FROM ap_delivery WHERE slug = ? AND inbox = ? AND json_extract(body, '$.id') = ?").run(site.slug, row.inbox, row.follow_id);
  const follow = { '@context': AP_CONTEXT, id: next, type: 'Follow', actor: me, object: actorUri };
  const delivery = await deliverNowOrQueue(site.slug, inbox, follow, `${me}#main-key`, getOrCreateKeys(site.slug).private_pem);
  console.log('[AP] follow again', site.slug, '→', actorUri, `(${delivery})`);
  return { status: 202, id: next, delivery };
}

/**
 * Een bezorgde post zegt meer dan een gemiste Accept (shaer-jyon): wie zijn
 * berichten naar zijn volgers stuurt en ze bij ons aflevert, heeft het verzoek
 * aangenomen. De aanroeper zorgt dat de post echt als volger bezorgd is.
 */
export function acceptByDelivery(slug, actorUri) {
  if (!fwStmts().accByActor.run(slug, actorUri).changes) return false;
  console.log('[AP] follow accepted by delivery', actorUri, '→', slug);
  backfillFromOutbox(slug, actorUri).catch(() => { /* best-effort, als bij een Accept */ });
  return true;
}

export async function unfollowActor(site, actorUri) {
  const row = fwStmts().one.get(site.slug, actorUri);
  // Undo(Follow) MUST reference the original Follow's real id so the remote can correlate it
  // and drop the follow. The old `${me}#follow` fallback never matched anything → the unfollow
  // silently failed on the remote. With no stored follow id (legacy row), skip the network Undo
  // rather than send an unmatchable one. Deliver durably via the retry queue.
  if (row && row.inbox && row.follow_id) {
    deliverFollowUndo(site, row).catch(() => {});
  } else if (row && row.inbox) {
    console.warn('[AP] unfollow', site.slug, '→', actorUri, '— no stored follow id; removed locally only (legacy follow, remote may keep it)');
  }
  fwStmts().del.run(site.slug, actorUri);
  return { ok: true };
}
