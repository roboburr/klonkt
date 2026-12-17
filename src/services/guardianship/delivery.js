/**
 * Guardianship (FEP-633c) — the direct-note delivery leg.
 *
 * A direct note (private mention, shaer-tqc) is the ward's call-for-help
 * carrier: addressed to specific actors only, no Public, no followers
 * fan-out. Moved here from ActivityPubService (guardianship refactor);
 * behavior is unchanged.
 *
 * This module has NO import back into ActivityPubService: the AP helpers it
 * needs (actor fetch, key material, delivery, note building) are provided
 * once via wireDelivery(deps) at ActivityPubService load time.
 */
import { deliverStored } from '../OutboxDelivery.js';
import crypto from 'crypto';
import db, { NU_ISO } from '../../config/database.js';
import { carriesGuardians } from './context.js';
import * as ConversationKey from '../conversation-key.js';
import { papActorSuspended } from '../PapAccounts.js';

const PUBLIC = 'https://www.w3.org/ns/activitystreams#Public';

let deps = null;
/** Called once by ActivityPubService with the shared AP helpers. */
export function wireDelivery(d) { deps = d; }

// AS2 `url` mag een string zijn, een Link, of een lijst daarvan -- Klonkt
// stuurt zelf een lijst. In een href hoort één adres: zonder dit stond er
// "[object Object],[object Object]" in de mentions van een groepsbericht
// (boiert.eu, 7-12).
function profileUrl(u, fallback) {
  for (const x of [].concat(u || [])) {
    const h = typeof x === 'string' ? x : (x && x.href);
    if (typeof h === 'string' && /^https?:\/\//i.test(h)) return h;
  }
  return fallback;
}

// Addressing → visibility. Arrays or bare strings; unknown shapes read as the
// safest bucket they match.
export function c2sVisibility(object) {
  const arr = (v) => (Array.isArray(v) ? v : (v ? [v] : [])).filter((x) => typeof x === 'string');
  const to = arr(object.to), cc = arr(object.cc);
  const isPublic = (x) => x === PUBLIC || x === 'as:Public' || x === 'Public';
  const isFollowers = (x) => /\/followers\/?$/.test(x);
  if (to.some(isPublic)) return 'public';
  if (cc.some(isPublic)) return 'quiet';
  if (to.some(isFollowers) || cc.some(isFollowers)) return 'friends';
  if (!to.length && !cc.length) return 'public';   // no addressing at all: legacy client, keep old behavior
  return 'direct';
}

/**
 * De context (FEP-7888) van het bericht waarop geantwoord wordt, als we die
 * kennen: uit wat binnenkwam of uit wat we zelf stuurden. Een antwoord hoort in
 * het gesprek van zijn ouder, en niet in een vers gesprek ernaast.
 */
function contextFor(slug, inReplyTo) {
  if (!inReplyTo) return null;
  try {
    const binnen = db.prepare('SELECT context FROM ap_mentions WHERE slug = ? AND object_uri = ? AND context IS NOT NULL')
      .get(slug, inReplyTo);
    if (binnen && binnen.context) return binnen.context;
    // Een eigen note heeft als uri .../ap/notes/<id>; de id is de outbox-sleutel.
    const eigen = /\/ap\/notes\/([^/?#]+)$/.exec(String(inReplyTo));
    if (eigen) {
      const rij = db.prepare('SELECT context FROM ap_outbox WHERE site_slug = ? AND id = ? AND context IS NOT NULL')
        .get(slug, eigen[1]);
      if (rij && rij.context) return rij.context;
    }
  } catch { /* geen context is ook een antwoord */ }
  return null;
}

/**
 * Heeft dit directe bericht iets te zeggen? Puur, zodat de regel te toetsen is
 * zonder database, netwerk of scherm.
 *
 * EEN FOTO KAN HET HELE BERICHT ZIJN. Hier stond alleen `!text.trim()`, en dat
 * betekende: een direct bericht zonder woorden gaf null terug, waar de inname
 * "502 direct_failed" van maakte. Precies wat je kreeg als je een foto op een
 * gesprek liet vallen en niets typte -- de inname liet een bijlage-only note
 * door, en deze laag eronder weigerde hem alsnog. Twee lagen die het niet eens
 * waren over wat een bericht is.
 *
 * Een leeg bericht blijft geweigerd: geen tekst, geen opmaak en geen bijlage is
 * niets, en dat hoort niet de deur uit te gaan.
 */
export function directNoteHasContent({ text, html, attachments } = {}) {
  if (String(text || '').trim()) return true;
  if (String(html || '').trim()) return true;
  return Array.isArray(attachments) && attachments.length > 0;
}

/**
 * Wie al in de TEKST genoemd staat ("vraag het @cas@host eens") wordt dáár een
 * link, en hoeft niet nog eens vooraan (shaer-asso). Alleen ontvangers: een
 * handle van iemand die dit bericht niet krijgt blijft gewone tekst, want een
 * link suggereert dat hij het leest. De grens om de handle is die van
 * resolveMentionsInText. Puur, dus los te toetsen.
 */
export function linkInlineRecipients(html, people, anchor) {
  let out = String(html || '');
  const genoemd = new Set();
  for (const p of people) {
    for (const h of new Set((p.handles || []).filter(Boolean).map((x) => String(x).replace(/^@/, '')))) {
      const re = new RegExp(`(^|[\\s>([{])@${h.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?![\\p{L}\\p{M}\\p{N}_-]|\\.[\\p{L}\\p{N}])`, 'giu');
      const nieuw = out.replace(re, (_, voor) => `${voor}${anchor(p)}`);
      if (nieuw !== out) { out = nieuw; genoemd.add(p.uri); break; }
    }
  }
  return { html: out, genoemd };
}

// A direct note: a NEW conversation (or a direct reply) addressed to specific
// actors only. Stored in ap_outbox with visibility 'direct' + the recipient
// list, delivered to exactly those inboxes: no followers fan-out, no Public,
// so no boosts and no timelines. The same S2S leg a Mastodon DM takes, so a
// guardian on any instance receives it as a private mention (the ward
// call-for-help path).
export async function deliverDirectNote(site, { recipients, text, html, language, inReplyTo, attachments, helpRequest, wave, awayUntil, helpMark, gateRequest, post, toHandle, onStored }) {
  // EEN MARKERING IS EEN ANTWOORD op de hulpvraag waar hij over gaat (Barts
  // vraag, 26-8: "welke context heeft 'Ik kijk hiernaar' als ik erop klik?" --
  // geen). De verwijzing reisde al mee als shaer:-veld, maar dat veld haalt de
  // berichtenlezing niet, en de tik-route van de clients volgt inReplyTo.
  // Dus zeggen we het ook in gewoon AS2: dan opent een tik de draad met de
  // schermafdruk erbij, en threaden andere fediverse-servers hem net zo goed.
  if (!inReplyTo && helpMark && helpMark.noteUri) inReplyTo = helpMark.noteUri;
  const { actorId, fetchActor, localActor, deliverTo, deriveHandle, escHtml, linkUrls, linkHashtags,
          getOutboxRow, buildReplyNote, AP_CONTEXT, getOrCreateKeys, deliverNowOrQueue } = deps;
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  const list = [...new Set((recipients || []).filter((u) => /^https?:\/\//i.test(String(u || ''))))].slice(0, 8);
  if (!base || !site || !site.slug || !list.length) return null;
  if (!directNoteHasContent({ text, html, attachments })) return null;
  const me = actorId(base, site.slug);
  // Resolve every recipient for a mention anchor + a delivery inbox.
  const resolved = [];
  const teapots = [];
  for (const uri of list) {
    // Wie aan het vertrekken is ontvangt niets meer (shaer-5k8g). Zijn adres is
    // nog wel te vinden, dus zonder deze regel heette het bericht verstuurd.
    if (papActorSuspended(uri)) continue;
    // An actor we host is read from our own database, not fetched from our own
    // hostname: that request has to leave the machine and come back, and when
    // it does not, the recipient is silently dropped from the note. Everything
    // that decides anything still runs below, for local and remote alike.
    // ONDERTEKEND ophalen als het onbetekend niet lukt (asSlug). Een instance
    // met Mastodons secure mode -- infosec.exchange bijvoorbeeld -- antwoordt
    // 401 op een anonieme GET van het actor-document. Zonder document geen
    // inbox, dus viel de ontvanger hier stil weg, en met de laatste ontvanger
    // gaf deliverDirectNote null terug: "502 direct_failed", zonder te zeggen
    // wie er niet bereikbaar was.
    //
    // Dezelfde les als bij het volgen vanaf een boost (Robins melding, 31-7):
    // die weg kreeg toen signedGetJson, deze niet. fetchActor probeert nog
    // steeds ONBETEKEND eerst -- dat blijft de veiligheidskeuze -- en tekent
    // alleen deze ene URL als dat mislukt.
    const a = (localActor && localActor(uri))
      || await fetchActor(uri, { asSlug: site.slug }).catch(() => null);
    if (!a || !(a.inbox || (a.endpoints && a.endpoints.sharedInbox))) continue;
    // FEP-633c §4.1: an escalation addressed to a "guardian" that carries
    // guardians of its own goes nowhere. There is no grand-guardian, so we
    // MUST NOT recurse to that actor's guardians — and we fail SOFTLY: drop
    // this one target and keep delivering to the rest, because a malformed
    // guardian must never cost a child the guardians who are fine.
    //
    // Only for a call for help. An ordinary direct note is not an escalation,
    // and a ward is perfectly entitled to message another ward.
    if (helpRequest && carriesGuardians(a)) { teapots.push(uri); continue; }
    // Een Mastodon-actor kan `/ap/users/1157` heten; de naam die hij zelf voert
    // is wat een mens in de tekst typt, en dus wat we ook schrijven.
    let host = ''; try { host = new URL(uri).host; } catch { /* leeg */ }
    const eigen = a.preferredUsername && host ? `@${a.preferredUsername}@${host}` : null;
    resolved.push({ uri, inbox: (a.endpoints && a.endpoints.sharedInbox) || a.inbox, local: !!a.local, handle: eigen || deriveHandle(uri), handles: [eigen, deriveHandle(uri)], url: profileUrl(a.url, uri) });
  }
  if (teapots.length) console.warn('[AP] not a teapot: escalation dropped for malformed guardian(s)', teapots.join(', '));
  if (!resolved.length) {
    // Every guardian was malformed. §4 does not say what to do here because
    // §4.1 assumes there are others to continue to — but a ward whose whole
    // safety net is broken has just called for help into nothing, which is the
    // one outcome this FEP exists to prevent. Say so loudly; the caller can
    // tell "nobody was reachable" from "nobody was valid".
    if (teapots.length) console.error('[AP] EVERY guardian of', site.slug, 'is malformed: the call for help reached no one');
    return null;
  }
  const anker = (r) => {
    const disp = r.handle && r.handle[0] === '@' ? r.handle : '@' + (r.handle || '');
    return `<a href="${escHtml(r.url)}" class="u-url mention" data-actor="${escHtml(r.uri)}">${escHtml(disp)}</a>`;
  };
  // Rijk antwoord: `html` is de HTML uit de reply-editor, hier gesaneerd; `text`
  // blijft de platte versie (het `source`-veld en de no-JS-fallback). Levert de
  // sanitizer niets bruikbaars op, dan valt hij terug op de escaped tekst --
  // een leeggepoetste editor mag geen leeg bericht versturen.
  const richClean = html ? deps.sanitizeHtml(String(html)) : '';
  const rich = richClean && deps.htmlToPlainText(richClean).trim() ? richClean : '';
  const body = escHtml(String(text || '').trim()).replace(/\r?\n/g, '<br>');
  const { html: tekst, genoemd } = linkInlineRecipients(rich || body, resolved, anker);
  const mention = resolved.filter((r) => !genoemd.has(r.uri)).map((r) => `${anker(r)} `).join('');
  // De mention-anker blijft een eigen alinea vooraan: de ontvanger moet in het
  // bericht genoemd staan, ook als de rijke inhoud met een kop of lijst begint.
  const content = rich
    ? `${mention ? `<p>${mention}</p>` : ''}${linkUrls(linkHashtags(base, tekst))}`
    : `<p>${mention}${linkUrls(linkHashtags(base, tekst))}</p>`;
  const lang = /^[a-z]{2,3}(-[A-Za-z0-9-]+)?$/.test(String(language || '')) ? language : null;
  // Attachments: same rules as deliverReply (own /media/ uploads only,
  // image/audio/video, max 4) — the help-buoy capture rides this.
  const media = (Array.isArray(attachments) ? attachments : [])
    .filter((a) => a && typeof a.url === 'string' && /^\/media\/[\w./-]+$/.test(a.url)
      && /^(image|audio|video)\//.test(String(a.mediaType || '')))
    .slice(0, 4)
    .map((a) => ({ url: a.url, mediaType: String(a.mediaType), name: String(a.name || '').slice(0, 120) }));
  const id = crypto.randomUUID();
  // Het gesprek waar dit bij hoort (shaer-mbji): de set ontvangers. Aan Anna en
  // Ben samen is één gesprek, en niet twee die elk de helft dragen.
  const conv = ConversationKey.conversationKey(resolved.map((r) => r.uri));
  // FEP-7888: het gesprek een naam geven die andere servers ook lezen. Is dit
  // een antwoord op iets met een context, dan hoort het in diezelfde; anders
  // begint hier een nieuwe.
  const context = contextFor(site.slug, inReplyTo) || `${base}/ap/contexts/${crypto.randomUUID()}`;
  // Een privéantwoord bij een lokale post blijft onder die post in Berichten.
  // Gebruik de handle van de ouder als het pad van de actor een andere naam draagt.
  const handle = (resolved[0].uri === list[0] && toHandle) || resolved[0].handle;
  db.prepare(`INSERT INTO ap_outbox (id, site_slug, post_id, post_slug, in_reply_to, to_actor, to_handle, content, language, attachments, visibility, to_actors, help_request, wave, away_until, conv, context, created_at)
              VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,${NU_ISO})`)
    .run(id, site.slug, post?.id || '', post?.slug || null, inReplyTo || null, resolved[0].uri, handle, content, lang, media.length ? JSON.stringify(media) : null, 'direct', JSON.stringify(resolved.map((r) => r.uri)), helpRequest ? 1 : 0, wave ? 1 : 0, awayUntil || null, conv, context);
  // Voor een latere bewerking of verwijdering (shaer-gr8l): de inboxen buiten
  // deze machine. Wie hier woont staat in to_actors en gaat over de lus.
  db.prepare('UPDATE ap_outbox SET reached = ? WHERE id = ?')
    .run(JSON.stringify([...new Set(resolved.filter((r) => !r.local).map((r) => r.inbox))]), id);
  const row = getOutboxRow(id);
  const note = buildReplyNote(base, site, row);
  // Markering op een hulpvraag (shaer-lgo): een gewone directe note die er een
  // shaer:-eigenschap bij draagt, net als de zwaai. Zo reist het over dezelfde
  // bezorging, ziet de ward het als bericht ("er komt iemand"), en houden de
  // mede-guardians er staat aan over.
  if (helpMark && helpMark.noteUri) {
    note[helpMark.kind === 'handled' ? 'shaer:helpHandled' : 'shaer:helpPickup'] = helpMark.noteUri;
  }
  // Een kind dat zelf om een poort vraagt (shaer-8ru). Alleen de naam van de
  // feature reist mee -- geen vrije tekst, zie gatereq.js.
  if (gateRequest) note['shaer:gateRequest'] = String(gateRequest);
  const create = {
    '@context': AP_CONTEXT,
    id: note.id + '#create', type: 'Create', actor: me,
    published: note.published, to: note.to, cc: note.cc, object: note,
  };
  const keys = getOrCreateKeys(site.slug);
  const keyId = `${me}#main-key`;
  return deliverStored(id, onStored, async () => {
    let delivered = 0;
    // A recipient on this machine takes the loopback (deliverToActor), which
    // hands the Create to the same inbox handler an HTTP POST would reach: the
    // note is stored, the mention is stored, and a shaer:away on it is applied,
    // all by the code that does it for everyone else. A hairpin POST to our own
    // hostname is not that code path, it is a second one that only appears to be.
    for (const r of resolved.filter((x) => x.local)) {
      const res = await deliverTo(site, r.uri, create).catch(() => null);
      if (res && res.delivered) delivered++;
    }
    // Remote: one POST per inbox, so two guardians on the same server share it.
    // Langs de volgorde per inbox (shaer-xzab.3), zoals elke bezorging.
    for (const inbox of [...new Set(resolved.filter((x) => !x.local).map((r) => r.inbox))]) {
      if ((await deliverNowOrQueue(site.slug, inbox, create, keyId, keys.private_pem)) === 'sent') delivered++;
    }
    console.log('[AP] direct note', site.slug, '→', resolved.length, 'recipient(s), delivered', delivered);
    return { id, content, delivered, teapots };
  });
}

export default { wireDelivery, c2sVisibility, deliverDirectNote };
