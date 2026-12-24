/**
 * ap-transport.js — het transport onder de federatie (stap 3 van shaer-drc).
 *
 * Alles wat hier woont raakt het netwerk of de sleutels, en niets erin weet
 * iets van Notes, feeds of guardianship:
 *   - de SSRF-poort (safeFetch en zijn wachters) voor ELKE uitgaande fetch
 *   - de RSA-sleutels per actor
 *   - HTTP Signatures: tekenen (deliver, signedGetHeaders) en controleren
 *     (verifyRequest)
 *   - de bezorging met wachtrij en backoff (deliverWithRetry en de worker)
 *   - de ondertekende GET (signedGetJson) en zijn onbetekende broer (apGetJson)
 *
 * Verhuisd uit ActivityPubService.js, dat alles her-exporteert: bestaande
 * importeurs merken niets. De afhankelijkheden wijzen alleen omlaag (db,
 * ap-core, Node zelf) -- er mag hier nooit iets uit de dienstlaag bij.
 */
import crypto from 'crypto';
import fs from 'fs';
import dns from 'dns';
import net from 'net';
import db from '../config/database.js';
import { papEnabled } from '../config/features.js';
import { papActorDeparted, papActorMuted, papActorSuspended, papSiteMaySend, papSiteMuted, papSiteSuspended, papSiteVisible } from './PapAccounts.js';
import { getCachedActorKey, rememberActorKey, mayRefetchActorKey } from './ap-key-cache.js';
import { actorId, canonicalLocalNoteId, videoChannelId } from './ap-core.js';
import { keyFetchSigners, MAX_SIGNERS } from './ap-signers.js';
import { actingAs, mayActAs } from './acting-user.js';
import { hostOf } from './SiteHost.js';

let actorOnInstance, deliverOnInstance;
export function wireLocalTransport(actor, deliver) {
  actorOnInstance = actor;
  deliverOnInstance = deliver;
}

// ── SSRF guard for outbound fetches ───────────────────────────────
// Remote URLs (actor/keyId/webfinger/inbox/inReplyTo) are attacker-controlled, so
// every outbound fetch must refuse hosts that resolve to private/loopback ranges
// (cloud metadata, internal services) — on the initial host AND each redirect hop.
function isBlockedIp(ip) {
  if (!ip) return true;
  const v = net.isIP(ip);
  if (v === 4) {
    const o = ip.split('.').map(Number);
    return o[0] === 127 || o[0] === 10 || o[0] === 0
      || (o[0] === 172 && o[1] >= 16 && o[1] <= 31)
      || (o[0] === 192 && o[1] === 168)
      || (o[0] === 169 && o[1] === 254)
      || (o[0] === 100 && o[1] >= 64 && o[1] <= 127); // CGNAT
  }
  if (v === 6) {
    const s = ip.toLowerCase().replace(/^\[|\]$/g, '');
    return s === '::1' || s === '::' || s.startsWith('fc') || s.startsWith('fd') || s.startsWith('fe80')
      || s.startsWith('::ffff:127.') || s.startsWith('::ffff:10.') || s.startsWith('::ffff:192.168.')
      || s.startsWith('::ffff:169.254.') || s.startsWith('::ffff:172.');
  }
  return true; // not an IP literal we recognise → refuse
}
/**
 * Uitzonderingen op de SSRF-poort, voor een testkudde op de eigen machine
 * (shaer-6wt: honderd wards met een guardian, Barts opdracht 8-8).
 *
 * WAAROM DIT MAG BESTAAN. De bescherming hierboven is er omdat een actor-URI van
 * een VREEMDE komt: een aanvaller die "http://169.254.169.254/" doorgeeft laat
 * ons zijn werk doen. Deze lijst gaat niet over vreemden -- hij staat in de
 * omgeving van deze server, wordt door de beheerder gezet, en is leeg tenzij
 * iemand hem expliciet vult.
 *
 * WAAROM HIJ ZO SMAL IS. Geen vlag die "loopback is oke" zegt, maar een lijst
 * van precieze host:poort-paren. `[::1]:3060` opent niet 127.0.0.1, niet poort
 * 3061, en niets in het interne netwerk. Een brede vlag zou de bescherming in
 * een dev-omgeving uitzetten, en dev-omgevingen worden productie.
 *
 *   AP_ALLOW_HOSTS="[::1]:3060,[::1]:3061"
 */
const AP_ALLOW_HOSTS = new Set(
  String(process.env.AP_ALLOW_HOSTS || '').split(',').map((x) => x.trim().toLowerCase()).filter(Boolean),
);
function isAllowedTestHost(u) {
  if (!AP_ALLOW_HOSTS.size) return false;
  return AP_ALLOW_HOSTS.has(u.host.toLowerCase());
}
async function assertPublicHost(hostname) {
  // URL.hostname geeft een IPv6-literal MET blokhaken ("[::1]"), en net.isIP
  // herkent die vorm niet. Zonder strippen viel elk IPv6-adres door naar de
  // DNS-tak, waar het strandde op ENOTFOUND: geweigerd, maar per ongeluk en met
  // de verkeerde reden. isBlockedIp strippde ze al -- die verwachtte dus input
  // die hier nooit aankwam.
  const naakt = String(hostname || '').replace(/^\[|\]$/g, '');
  if (net.isIP(naakt)) { if (isBlockedIp(naakt)) throw new Error('ssrf-blocked-ip'); return; }
  const addrs = await dns.promises.lookup(naakt, { all: true });
  if (!addrs.length || addrs.some((a) => isBlockedIp(a.address))) throw new Error('ssrf-blocked-host');
}
// One honest name on ALL outbound federation traffic (Robins vraag, 31-7):
// safeFetch went out with the bare Node default before, and polite fediverse
// citizens say who they are (some instances even refuse anonymous UAs). A
// caller-provided User-Agent (the EmbedResolver) still wins.
let _uaVer = '1.0';
try { _uaVer = JSON.parse(fs.readFileSync(new URL('../../package.json', import.meta.url))).version || _uaVer; } catch { /* keep default */ }
const KLONKT_UA = `Klonkt/${_uaVer} (+https://klonkt.com)`;

export async function safeFetch(url, opts = {}, maxRedirects = 3) {
  let target = url;
  for (let hop = 0; ; hop++) {
    const u = new URL(target); // throws on malformed → caller's catch
    if (u.protocol !== 'https:' && u.protocol !== 'http:') throw new Error('ssrf-bad-scheme');
    // Alleen op de precieze host:poort uit AP_ALLOW_HOSTS, en per hop opnieuw:
    // een omleiding naar een ANDER intern adres blijft geweigerd.
    if (!isAllowedTestHost(u)) await assertPublicHost(u.hostname);
    const r = await fetch(target, {
      ...opts,
      headers: { 'User-Agent': KLONKT_UA, ...(opts.headers || {}) },
      redirect: 'manual',
      signal: opts.signal || AbortSignal.timeout(8000),
    });
    const loc = (r.status >= 300 && r.status < 400) ? r.headers.get('location') : null;
    if (loc && hop < maxRedirects) {
      const next = new URL(loc, target);
      // Naar een andere host gaat onze handtekening niet mee (shaer-hdyx). Hij
      // is gebonden aan host en pad, dus daar verifieert hij niet -- maar hij
      // levert wel onze naam af bij een partij die we niet kozen. Browsers
      // laten om dezelfde reden credentials vallen bij een cross-origin
      // redirect. Verder dus onbetekend; wie daar een handtekening eist,
      // antwoordt met 401 en dan is het mislukt, niet stilletjes gelukt.
      if (next.origin !== new URL(target).origin) opts = { ...opts, headers: zonderHandtekening(opts.headers) };
      target = next.toString();
      continue;
    }
    return r;
  }
}

const HANDTEKENING_HEADERS = new Set(['signature', 'date', 'digest', 'authorization']);
function zonderHandtekening(headers) {
  if (!headers) return headers;
  return Object.fromEntries(Object.entries(headers).filter(([k]) => !HANDTEKENING_HEADERS.has(k.toLowerCase())));
}

/**
 * Vraagt dit antwoord om een handtekening? Alleen dan tekenen we een tweede
 * poging (shaer-hdyx). Authorized fetch weigert een onbetekend verzoek met 401
 * (Mastodon, GoToSocial) of 403; een 404, een storing of een document met een
 * ander id wordt door tekenen niet beter. Tekenden we toch, dan kon wie de URL
 * koos ons met onze naam eronder naar elke host laten kloppen.
 */
export function asksForSignature(status) {
  return status === 401 || status === 403;
}

// ── RSA keys per actor (lazy, cached in DB) ───────────────────────
// Prepared lazily (NOT at module load) — the ap_keys table is created in
// initializeDatabase(), which runs after this module is imported.
let _sel, _ins;
function keyStmts() {
  if (!_sel) {
    _sel = db.prepare('SELECT public_pem, private_pem FROM ap_keys WHERE slug = ?');
    _ins = db.prepare('INSERT OR IGNORE INTO ap_keys (slug, public_pem, private_pem, created_at) VALUES (?,?,?,CURRENT_TIMESTAMP)');
  }
  return { sel: _sel, ins: _ins };
}

export function getOrCreateKeys(slug) {
  const { sel, ins } = keyStmts();
  const row = sel.get(slug);
  if (row) return row;
  const { publicKey, privateKey } = crypto.generateKeyPairSync('rsa', {
    modulusLength: 2048,
    publicKeyEncoding: { type: 'spki', format: 'pem' },
    privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
  });
  ins.run(slug, publicKey, privateKey);
  return sel.get(slug) || { public_pem: publicKey, private_pem: privateKey };
}

// ── HTTP Signatures + delivery ────────────────────────────────────
// Sign + POST an activity to a remote inbox (draft-cavage HTTP Signatures, RSA-SHA256).
export async function deliver(inboxUrl, bodyObj, keyId, privatePem) {
  if (papActorMuted(keyId?.split('#')[0])) return 403;
  const body = JSON.stringify(bodyObj);
  const u = new URL(inboxUrl);
  const date = new Date().toUTCString();
  const digest = 'SHA-256=' + crypto.createHash('sha256').update(body).digest('base64');
  const signingString = `(request-target): post ${u.pathname}\nhost: ${u.host}\ndate: ${date}\ndigest: ${digest}`;
  const signature = crypto.sign('sha256', Buffer.from(signingString), privatePem).toString('base64');
  const sig = `keyId="${keyId}",algorithm="rsa-sha256",headers="(request-target) host date digest",signature="${signature}"`;
  const headers = { 'Content-Type': 'application/activity+json', Accept: 'application/activity+json', Date: date, Digest: digest, Signature: sig };
  // Een inbox op DEZE machine krijgt precies wat er anders over het net ging,
  // handtekening en al (Barts besluit, 16-12, shaer-3pa): alleen het net valt
  // weg, de ontvanger controleert zoals altijd. Daarom pas hier, en niet vóór
  // het ondertekenen.
  const here = await deliverOnInstance?.(u, body, { ...headers, Host: u.host });
  if (here != null) return here;
  const r = await safeFetch(inboxUrl, { method: 'POST', headers, body });
  return r.status;
}

export async function fetchActor(url, opts = {}) {
  if (papActorMuted(url) || papActorDeparted(url)) return null;
  const local = actorOnInstance?.(url);
  if (local) return local;
  // Authorized fetch (Mastodons secure mode): zo'n instance serveert zijn
  // actor-document -- en dus zijn publieke sleutel -- alleen aan een ONDERTEKEND
  // verzoek en antwoordt anders met 401. Zonder sleutel kunnen we een correct
  // ondertekende Follow van die instance niet verifiëren en wijzen we hem af,
  // waarna Mastodon het dagenlang blijft proberen. Gemeten op boiert.eu: vier
  // accounts eindeloos geweigerd, en precies die vier geven 401 op een
  // onbetekende GET (shaer-afq).
  //
  // Geen kip-ei: om ONZE handtekening te controleren haalt de andere kant ons
  // actor-document op, en dat serveert Klonkt publiek.
  //
  // ONBETEKEND EERST, en dat is een veiligheidskeuze en geen optimalisatie.
  // verifyRequest haalt de keyId-URL op VOORDAT er iets geverifieerd is, en die
  // URL komt uit een header die iedereen mag sturen. Tekenden we dat verzoek
  // standaard, dan kan een volslagen onbekende ons een ONDERTEKEND verzoek laten
  // sturen naar een adres van zijn keuze -- met onze identiteit eronder. Dat is
  // precies hoe een instance op een blocklist belandt. Ondertekenen doen we dus
  // pas als het onbetekend niet lukt, en dan alleen voor deze ene URL.
  //
  // En dan nog alleen als de andere kant er OM VRAAGT (shaer-hdyx): een 401 of
  // 403, of een document zonder sleutel. Een 404 of een storing wordt door
  // tekenen niet beter; tekenden we dan toch, dan bepaalde de keyId-header nog
  // steeds waarheen ons ondertekende verzoek ging.
  let doc = null;
  let status = 0;
  try {
    const r = await safeFetch(url, { headers: { Accept: 'application/activity+json' } });
    status = r.status;
    if (r.ok) {
      const len = Number(r.headers.get('content-length') || 0);
      if (len > 2_000_000) return null; // refuse oversized actor docs
      doc = await r.json();
    }
  } catch { /* storing of geen JSON: tekenen helpt daar niet */ }
  // Genoeg? Dan klaar. Sommige instances serveren onbetekend wel een document
  // maar zonder sleutel; voor een verificatie hebben we daar niets aan, dus die
  // telt als een vraag om een handtekening.
  //
  // asSlug mag een lijstje zijn (shaer-94pb): de eerste tekent, en geeft die
  // een 401/403 -- de server van de afzender weigert juist deze gebruiker --
  // dan nog één. Meer niet: elke poging is een ondertekend verzoek.
  const signers = [].concat(opts.asSlug || []).filter(Boolean).slice(0, MAX_SIGNERS);
  if (doc && (!signers.length || (doc.publicKey && doc.publicKey.publicKeyPem))) return doc;
  if (!signers.length) return doc;
  if (!doc && !asksForSignature(status)) return null;
  for (const slug of signers) {
    let st = 0;
    logSigned(slug, opts.reason || 'actor', url);
    const signed = await signedGetJson(slug, url, (x) => { st = x; }).catch(() => null);
    if (signed && signed.id) return signed;
    if (!asksForSignature(st)) break;
  }
  return doc;
}

/**
 * Eén regel per ondertekend verzoek dat niet door een gebruiker zelf werd
 * gedaan (shaer-94pb): wie, waarom, naar welke host. Zo is te tellen wat er
 * namens wie de deur uitgaat, naast de telling van de afwijzingen. Alleen de
 * host: het pad kan iets zeggen over wie we volgen.
 */
export function logSigned(slug, reden, url) {
  let host = '?';
  try { host = new URL(url).host; } catch { /* laat staan */ }
  console.log(`[AP] ondertekend als ${slug} (${reden}) -> ${host}`);
}

// ── Delivery queue with retries ───────────────────────────────────
// Outbound deliveries are tried immediately; on failure (down server, timeout,
// non-2xx) they're queued and retried with backoff so a briefly-offline follower
// doesn't silently miss the post. The signing key is NOT stored — the worker
// re-derives it from the actor slug at send time.
//
// KLONKT DIE NIET ALTIJD AAN STAAT (shaer-xzab). Een Klonkt op een Mac thuis
// slaapt, gaat de trein in, staat een weekend uit. Daarom:
//
//  - Een bezorging VERLOOPT OP LEEFTIJD (5 dagen sinds created_at), niet na een
//    aantal pogingen (xzab.1). Zes pogingen waren ~4,5 uur, en de laatste trede
//    van 360 minuten werd nooit gebruikt: de telling was er eerder.
//  - OFFLINE ZIJN KOST GEEN POGINGEN (xzab.2). Mislukt een hele beurt op
//    netwerkniveau, naar meer dan één server en zonder één HTTP-antwoord, dan
//    ligt het aan ons: alles een paar minuten opschuiven, de telling ongemoeid,
//    en niets laten verlopen. Slapen kost al niets, want dan loopt de timer niet.
//  - BACKOFF PER SERVER, VOLGORDE PER INBOX (xzab.3). Eén mislukking naar een
//    server schuift al zijn rijen op. En per inbox oudste eerst, ook bij het
//    directe versturen: bij een venster van dagen mag een herhaalde Create niet
//    NA de Delete van dezelfde post aankomen.
const DELIVERY_MAX_AGE_MS = 5 * 24 * 60 * 60 * 1000;
// Minuten tot de volgende poging, op de poging die net mislukte; de laatste
// trede herhaalt tot de bezorging verloopt.
const DELIVERY_BACKOFF_MIN = [1, 5, 15, 60, 180, 360, 720, 1440];
// Hoe ver een beurt opschuift als WIJ offline blijken.
const OFFLINE_RETRY_MIN = 2;

export function deliveryBackoffMinutes(attemptsSoFar) {
  return DELIVERY_BACKOFF_MIN[Math.min(Math.max(0, attemptsSoFar), DELIVERY_BACKOFF_MIN.length - 1)];
}

/** De host (met poort) van een inbox, in kleine letters; null als het geen URL is. */
export function inboxHost(inbox) {
  try { return new URL(inbox).host.toLowerCase(); } catch { return null; }
}

/** Is een bezorging zo oud dat hij opgegeven wordt? created_at is SQLite-UTC
 *  ('YYYY-MM-DD HH:MM:SS', zonder zone). */
export function deliveryExpired(createdAt, now = Date.now()) {
  if (!createdAt) return false;
  const t = Date.parse(String(createdAt).replace(' ', 'T') + (/[zZ]|[+-]\d\d:?\d\d$/.test(createdAt) ? '' : 'Z'));
  return Number.isFinite(t) && now - t >= DELIVERY_MAX_AGE_MS;
}

/** Faalde dit op NETWERKNIVEAU (geen HTTP-antwoord)? Een SSRF-weigering is
 *  dat niet: die is een besluit, en blijft een besluit als we weer online zijn. */
function isNetworkError(e) {
  return !/^ssrf/.test(String((e && e.message) || ''));
}

let _insDeliv, _dueDeliv, _delDeliv, _bumpDeliv, _hostDeliv, _offDeliv, _pendInbox, _hostWaits;
function deliveryStmts() {
  if (!_insDeliv) {
    _insDeliv = db.prepare('INSERT INTO ap_delivery (slug, inbox, host, body, attempts, next_at, tried) VALUES (?,?,?,?,0,CURRENT_TIMESTAMP,?)');
    // Alleen de OUDSTE openstaande rij per inbox: een nieuwere wacht op hem, ook
    // als hij zelf al aan de beurt zou zijn. Op id, want dat is de volgorde
    // waarin ze ontstonden.
    _dueDeliv = db.prepare(`SELECT d.* FROM ap_delivery d
      WHERE datetime(d.next_at) <= datetime('now')
        AND ${papSiteMaySend('d.slug')}
        AND NOT EXISTS (SELECT 1 FROM ap_delivery o WHERE o.inbox = d.inbox AND o.id < d.id AND ${papSiteMaySend('o.slug')})
      ORDER BY d.id LIMIT 30`);
    _delDeliv = db.prepare('DELETE FROM ap_delivery WHERE id = ?');
    _bumpDeliv = db.prepare('UPDATE ap_delivery SET attempts = ?, next_at = ? WHERE id = ?');
    // Een server die faalde: al zijn rijen niet eerder dan de nieuwe poging.
    _hostDeliv = db.prepare('UPDATE ap_delivery SET next_at = ? WHERE host = ? AND datetime(next_at) < datetime(?)');
    // Wij offline: opschuiven, de telling ongemoeid.
    _offDeliv = db.prepare('UPDATE ap_delivery SET next_at = ? WHERE id = ?');
    _pendInbox = db.prepare(`SELECT 1 FROM ap_delivery d WHERE inbox = ? AND ${papSiteMaySend('d.slug')} LIMIT 1`);
    _hostWaits = db.prepare("SELECT 1 FROM ap_delivery WHERE host = ? AND datetime(next_at) > datetime('now') LIMIT 1");
  }
  return { ins: _insDeliv, due: _dueDeliv, del: _delDeliv, bump: _bumpDeliv, host: _hostDeliv, off: _offDeliv, pendInbox: _pendInbox, hostWaits: _hostWaits };
}
// `tried`: ging er al een poging aan vooraf? Standaard ja, want zo riep iedereen
// dit aan: na een mislukte deliver(). Alleen wie in de rij zet zonder te
// proberen (deliverNowOrQueue bij een wachtende inbox of server) zegt nee.
export function enqueueDelivery(slug, inbox, activity, { tried = true } = {}) {
  if (!slug || !inbox || !activity || papSiteMuted(slug)) return;
  try {
    if (withdrawnPost(slug, activity)) return;
    deliveryStmts().ins.run(slug, inbox, inboxHost(inbox), JSON.stringify(activity), tried ? 1 : 0);
  } catch { /* ignore */ }
}

function objectIdOf(activity) {
  const o = activity && activity.object;
  return typeof o === 'string' ? o : (o && typeof o.id === 'string' ? o.id : null);
}

// Een vertraagde Create of Update mag een door PAP ingetrokken post niet opnieuw bezorgen.
function withdrawnPost(slug, activity) {
  if (!papEnabled() || (activity?.type !== 'Create' && activity?.type !== 'Update')) return false;
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  const id = canonicalLocalNoteId(base, objectIdOf(activity));
  return id && !!db.prepare("SELECT 1 FROM pap_moderation_actions WHERE slug = ? AND post_id = ? AND action IN ('hide', 'delete') LIMIT 1").get(slug, id);
}

/**
 * Een Delete van iets dat voor deze inbox nog in de rij staat (Robins vraag,
 * 26-10: "shouldn't a Delete on an undelivered Create resolve internally?").
 *
 * Ja: haal de wachtende Create en Update van dat object uit de rij. Dan komt
 * wat gewist is nooit meer aan bij een server die het nog niet had -- de
 * volgorde per inbox alleen zorgde er wel voor dat de Delete NA de Create
 * kwam, maar de Create kwam dan nog steeds.
 *
 * Of de Delete daarna nog hoeft, hangt af van of er iets aangekomen KAN zijn:
 * een rij die al eens geprobeerd is, kan dat (een time-out nadat de ander hem
 * verwerkte). Dan gaat de Delete toch; die is onschuldig als ze hem niet
 * kenden, en zonder hem blijft de post daar misschien staan.
 */
export function cancelUndelivered(inbox, objectId) {
  if (!inbox || !objectId) return { cancelled: 0, mayHaveArrived: false };
  let cancelled = 0, mayHaveArrived = false;
  try {
    for (const r of db.prepare('SELECT id, body, attempts, tried FROM ap_delivery WHERE inbox = ?').all(inbox)) {
      let a; try { a = JSON.parse(r.body); } catch { continue; }
      if (!a || (a.type !== 'Create' && a.type !== 'Update') || objectIdOf(a) !== objectId) continue;
      if (r.tried || r.attempts > 0) mayHaveArrived = true;
      deliveryStmts().del.run(r.id);
      cancelled++;
    }
  } catch { /* geen wachtrij te lezen: dan gewoon de Delete */ }
  return { cancelled, mayHaveArrived };
}
// Record delivery health per follower so the followers list can flag dead accounts.
// Keyed by inbox: a shared-inbox POST reaches every follower behind it, so all of them
// are marked. A non-follower inbox (inline @mention) simply matches 0 rows.
let _fDelivOk, _fDelivErr;
function markFollowerDelivery(slug, inbox, ok) {
  if (!slug || !inbox) return;
  try {
    if (!_fDelivOk) {
      _fDelivOk = db.prepare('UPDATE ap_followers SET last_delivery_at = CURRENT_TIMESTAMP WHERE slug = ? AND (inbox = ? OR shared_inbox = ?)');
      _fDelivErr = db.prepare('UPDATE ap_followers SET last_error_at = CURRENT_TIMESTAMP WHERE slug = ? AND (inbox = ? OR shared_inbox = ?)');
    }
    (ok ? _fDelivOk : _fDelivErr).run(slug, inbox, inbox);
  } catch { /* health tracking is non-fatal */ }
}
// Deliver now, or queue: zegt welke van de twee het werd ('sent' | 'queued'),
// voor de aanroepers die tellen wat er meteen aankwam.
//
// Niet meteen als er voor deze inbox al iets in de wachtrij staat (dan zou dit
// er voorbij gaan: een Delete vóór de Create die nog wacht), en niet als deze
// server net faalde en in zijn backoff zit (dan kost het alleen acht seconden
// time-out om hetzelfde te horen). Dan achteraan in de rij.
//
// DE ENIGE WEG om iets direct te versturen dat bij een mislukking in de rij
// hoort (shaer-xzab.3). Drie plekken deden eerst zelf deliver() en pas bij een
// mislukking enqueueDelivery(), en gingen zo langs de volgorde per inbox.
//
// 'cancelled': een Delete van iets dat deze inbox nooit kreeg; er gaat niets
// heen (zie cancelUndelivered).
export async function deliverNowOrQueue(slug, inbox, activity, keyId, privPem) {
  if (papSiteMuted(slug)) return 'cancelled';
  if (!inbox) return 'queued';
  if (withdrawnPost(slug, activity)) return 'cancelled';
  if (activity && activity.type === 'Delete') {
    const r = cancelUndelivered(inbox, objectIdOf(activity));
    if (r.cancelled && !r.mayHaveArrived) return 'cancelled';
  }
  try {
    const st = deliveryStmts();
    if (st.pendInbox.get(inbox) || st.hostWaits.get(inboxHost(inbox))) { enqueueDelivery(slug, inbox, activity, { tried: false }); return 'queued'; }
  } catch { /* geen wachtrij te lezen: gewoon proberen */ }
  try { const st = await deliver(inbox, activity, keyId, privPem); if (st >= 200 && st < 300) { markFollowerDelivery(slug, inbox, true); return 'sent'; } } catch { /* queue below */ }
  enqueueDelivery(slug, inbox, activity);
  return 'queued';
}
// Deliver now; queue for retry if it fails.
// Een volgverzoek dat we opgeven (shaer-jyon). Zonder dit bleef de rij op
// 'pending' staan alsof er nog iemand over nadacht.
function markFollowUndelivered(slug, body) {
  try {
    const activity = JSON.parse(body);
    if (activity?.type !== 'Follow' || !activity.id) return;
    db.prepare("UPDATE ap_following SET follow_failed_at = CURRENT_TIMESTAMP WHERE slug = ? AND follow_id = ? AND status = 'pending'").run(slug, activity.id);
  } catch { /* de melding is niet dragend voor de wachtrij */ }
}
export async function deliverWithRetry(slug, inbox, activity, keyId, privPem) {
  await deliverNowOrQueue(slug, inbox, activity, keyId, privPem);
}
let _processingDeliv = false;
export async function processDeliveryQueue() {
  if (_processingDeliv) return; // re-entrancy guard: 30 rows × 8s can exceed the 60s tick → no double-delivery
  _processingDeliv = true;
  try {
    let rows;
    try { rows = deliveryStmts().due.all(); } catch { return; }
    if (!rows || !rows.length) return;
    const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
    // Eerst alles proberen, pas daarna beslissen: of het aan ons lag, zie je
    // pas aan de hele beurt.
    const failed = [];          // { row, network }
    const down = new Set();     // servers die in deze beurt al faalden
    const skipped = [];         // rijen van zo'n server, niet meer geprobeerd
    let answered = false;       // kwam er ergens een HTTP-antwoord?
    for (const row of rows) {
      if (papSiteMuted(row.slug)) continue;
      const host = row.host || inboxHost(row.inbox);
      if (host && down.has(host)) { skipped.push(row); continue; }
      let ok = false, network = false;
      try {
        const activity = JSON.parse(row.body);
        if (withdrawnPost(row.slug, activity)) { deliveryStmts().del.run(row.id); continue; }
        const keys = getOrCreateKeys(row.slug);
        // Wat het videokanaal zegt, tekent het kanaal; al het andere de site zelf.
        const signer = activity.actor === videoChannelId(base, row.slug) ? activity.actor : actorId(base, row.slug);
        const st = await deliver(row.inbox, activity, `${signer}#main-key`, keys.private_pem);
        answered = true;
        ok = st >= 200 && st < 300;
      } catch (e) { network = isNetworkError(e); }
      if (ok) { markFollowerDelivery(row.slug, row.inbox, true); deliveryStmts().del.run(row.id); continue; }
      failed.push({ row, network, host });
      if (host) down.add(host);
    }
    if (!failed.length) return;

    // Lag het aan ons? Niets beantwoord, alles op netwerkniveau, en naar meer
    // dan één server -- bij één server is "hij ligt eruit" net zo waarschijnlijk.
    const hosts = new Set(failed.map((f) => f.host));
    const offline = !answered && failed.every((f) => f.network) && hosts.size > 1;
    if (offline) {
      const later = new Date(Date.now() + OFFLINE_RETRY_MIN * 60000).toISOString();
      for (const r of [...failed.map((f) => f.row), ...skipped]) deliveryStmts().off.run(later, r.id);
      console.warn('[AP] delivery: no network for', failed.length, 'deliveries to', hosts.size, 'servers; retrying in', OFFLINE_RETRY_MIN, 'min, attempts untouched');
      return;
    }

    for (const { row, host } of failed) {
      if (deliveryExpired(row.created_at)) {
        markFollowerDelivery(row.slug, row.inbox, false);
        markFollowUndelivered(row.slug, row.body);
        deliveryStmts().del.run(row.id);
        console.warn('[AP] delivery gave up after', row.attempts + 1, 'tries over 5 days →', row.inbox);
        continue;
      }
      const next = new Date(Date.now() + deliveryBackoffMinutes(row.attempts) * 60000).toISOString();
      deliveryStmts().bump.run(row.attempts + 1, next, row.id);
      // De hele server wacht mee: zijn andere rijen niet eerder dan deze.
      if (host) deliveryStmts().host.run(next, host, next);
    }
  } finally { _processingDeliv = false; }
}
let _delivTimer = null;
export function startDeliveryWorker() {
  if (_delivTimer) return;
  _delivTimer = setInterval(() => { processDeliveryQueue().catch(() => {}); }, 60 * 1000);
  if (_delivTimer.unref) _delivTimer.unref();
}

/** Een lokale site om GETs mee te ondertekenen wanneer er geen specifieke is
 *  (de gedeelde inbox). Gecached: dit draait per binnenkomend verzoek. */
let _signSlug;
export function anySigningSlug() {
  if (_signSlug !== undefined && !papSiteSuspended(_signSlug)) return _signSlug;
  try { const r = db.prepare(`SELECT slug FROM sites s WHERE ${papSiteVisible('s.slug')} ORDER BY rowid LIMIT 1`).get(); _signSlug = (r && r.slug) || null; }
  catch { _signSlug = null; }
  return _signSlug;
}

// Best-effort verification of an incoming signed request. Returns the sender's
// actor doc if the signature checks out, else null. (Not gating yet — MVP.)
// Max clock skew for the signed Date header (replay window). Generous default to tolerate
// federating servers with drifting clocks; an operator can widen it via env.
const SIG_MAX_SKEW_MS = (Number(process.env.AP_SIG_MAX_SKEW_MIN) || 60) * 60 * 1000;
export async function verifyRequest(req, asSlug = null) {
  const sigH = req.headers['signature'];
  if (!sigH) return null;
  const p = Object.fromEntries([...sigH.matchAll(/([a-zA-Z]+)="([^"]*)"/g)].map((m) => [m[1], m[2]]));
  if (!p.keyId || !p.signature) return null;
  // Onderteken de sleutel-ophaal, anders faalt elke instance met authorized
  // fetch (shaer-afq). Maar namens WIE (shaer-94pb): de gebruiker om wie het
  // gaat -- de eigen inbox, de eigenaar van wat er gevraagd wordt, een lokale
  // volger van de afzender, of de gebruiker die de activiteit noemt. Is er
  // niemand, dan tekent op PAP niemand; op een gewone Klonkt nog de eerste
  // site, want daar is dat de eigenaar (Barts besluit, 14-12).
  const keyActor = p.keyId.split('#')[0];
  // Een geschorste (lokale) actor spreekt niet, ook niet via de cache: dezelfde
  // weigering als vooraan fetchActor.
  if (papActorMuted(keyActor)) return null;
  const haal = async () => {
    let signers = keyFetchSigners(req, asSlug, keyActor);
    if (!signers.length && !papEnabled()) signers = [anySigningSlug()].filter(Boolean);
    const doc = await actingAs(signers, 'sleutel van afzender', () => fetchActor(keyActor, { asSlug: signers, reason: 'sleutel' }));
    // Een lokale actor niet: die kost niets om op te halen en verandert hier.
    if (doc && keyBinds(doc, p.keyId) && !actorOnInstance?.(keyActor)) rememberActorKey(keyActor, doc);
    return doc;
  };
  const hs = (p.headers || '(request-target) host date').split(/\s+/);
  // De sleutelcache (shaer-94pb): eerst wat we al hebben. Klopt de handtekening
  // daar niet mee, dan kan de afzender een nieuwe sleutel hebben -- één keer
  // opnieuw ophalen, en dat hooguit eens per minuut per actor (ap-key-cache.js).
  let actor = getCachedActorKey(keyActor);
  let ok = !!actor && keyBinds(actor, p.keyId) && signatureMatches(req, p, hs, actor.publicKey.publicKeyPem);
  if (!ok && (!actor || mayRefetchActorKey(keyActor))) {
    actor = await haal();
    ok = !!actor && keyBinds(actor, p.keyId) && signatureMatches(req, p, hs, actor.publicKey.publicKeyPem);
  }
  if (!ok) return null;
  // Replay defence: the Date header must be signed and recent. A captured signed request
  // replayed later (or with a swapped body) is rejected.
  if (ok) {
    if (!hs.includes('date')) ok = false;
    else {
      const t = Date.parse(req.headers['date'] || '');
      if (isNaN(t) || Math.abs(Date.now() - t) > SIG_MAX_SKEW_MS) ok = false;
    }
  }
  // Digest is MANDATORY when the request carries a body: without a signed digest the body
  // isn't covered by the signature and could be swapped on a replay.
  if (ok && req.rawBody && req.rawBody.length) {
    if (!hs.includes('digest')) ok = false;
    else {
      const exp = 'SHA-256=' + crypto.createHash('sha256').update(req.rawBody).digest('base64');
      if (req.headers['digest'] !== exp) ok = false;
    }
  }
  return ok ? actor : null;
}

/**
 * Hoort deze sleutel bij deze actor? Zonder dit geven we terug wat het
 * opgehaalde document over zijn eigen `id` beweert, en kan iedereen een
 * document hosten met het id van een SLACHTOFFER naast zijn EIGEN sleutel,
 * ondertekenen met zijn eigen privésleutel, en geloofd worden: de server van
 * het slachtoffer wordt nooit gevraagd. De aanroeper beslist op `verified.id`,
 * dus de identiteit moet komen van waar de sleutel werd OPGEHAALD, nooit van wat
 * het document over zichzelf zegt.
 * Alleen extra voorwaarden, en met opzet geen uitzonderingslijst: een "tenzij
 * het een bekende peer is" is precies de deur die dit dichtdoet. Een array of
 * een kale URI als publicKey werkte hier nooit, dus dat vernauwt niets.
 */
function keyBinds(actor, keyId) {
  const key = actor && actor.publicKey;
  if (!key || !key.publicKeyPem) return false;
  try {
    if (new URL(keyId).host !== new URL(actor.id).host) return false;   // same origin as the key
    if (key.id && key.id !== keyId) return false;                       // this key, not a neighbour's
    if (key.owner && key.owner !== actor.id) return false;              // and it belongs to this actor
  } catch { return false; }                                             // unparseable id or keyId
  return true;
}

/**
 * Klopt de handtekening met deze sleutel? Achter een reverse proxy is de kale
 * Host-header de backend (localhost:3000, als de proxy hem niet doorgeeft), maar
 * de afzender tekende over de PUBLIEKE host. Probeer elke kandidaat (de
 * PUBLIC_BASE_URL-host, X-Forwarded-Host, de kale Host) en accepteer als er een
 * klopt. Vervalsen kan niet (geen privésleutel), dus dit redt alleen het
 * legitieme proxy-geval. Een dubbele slash vooraan het request-target wordt
 * genormaliseerd.
 */
function signatureMatches(req, p, hs, pem) {
  const pubHost = hostOf(process.env.PUBLIC_BASE_URL);
  const hosts = [...new Set([pubHost, req.headers['x-forwarded-host'], req.headers['host']].filter(Boolean))];
  const target = `${req.method.toLowerCase()} ${String(req.originalUrl || '').replace(/^\/{2,}/, '/')}`;
  const sig = Buffer.from(p.signature, 'base64');
  for (const h of hosts) {
    const line = hs.map((x) => x === '(request-target)'
      ? `(request-target): ${target}`
      : x === 'host' ? `host: ${h}`
      : `${x}: ${req.headers[x] || ''}`).join('\n');
    try { if (crypto.verify('sha256', Buffer.from(line), pem, sig)) return true; } catch { /* try next host */ }
  }
  return false;
}

// A generic SSRF-safe AP GET (collections / pages).
/**
 * A signed GET as one of our local actors (friends-history, 30-7): the remote
 * server can then recognise the caller and serve what THAT caller may see,
 * exactly like the guardian's authorized fetch. The signature covers
 * (request-target) host date, the set verifyRequest checks.
 */
/**
 * De handtekening-headers voor een GET als `slug`. Losgetrokken uit
 * signedGetJson omdat een verhuizing ook BYTES moet kunnen ophalen (FEP-1580:
 * gehoste audio zit achter dezelfde poort als de rest, en een ongetekende fetch
 * krijgt daar terecht een 403).
 */
export function signedGetHeaders(slug, url, accept = 'application/activity+json') {
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  if (!base || !slug || papSiteMuted(slug)) return null;
  // Alleen als de handelende gebruiker (shaer-94pb, deel B). In de stand
  // 'log' tekenen we nog wel en melden we de afwijking; in 'enforce' niet,
  // en dan gaat het verzoek onbetekend.
  if (!mayActAs(slug, url)) return null;
  const me = actorId(base, slug);
  const keys = getOrCreateKeys(slug);
  const u = new URL(url);
  const date = new Date().toUTCString();
  const target = `${u.pathname}${u.search || ''}`;
  const signingString = `(request-target): get ${target}\nhost: ${u.host}\ndate: ${date}`;
  const signature = crypto.sign('sha256', Buffer.from(signingString), keys.private_pem).toString('base64');
  return {
    Accept: accept,
    Date: date,
    Signature: `keyId="${me}#main-key",algorithm="rsa-sha256",headers="(request-target) host date",signature="${signature}"`,
  };
}

export async function signedGetJson(slug, url, onStatus) {
  if (papActorSuspended(url) || papSiteMuted(slug)) {
    onStatus?.(404);
    return null;
  }
  const local = actorOnInstance?.(url);
  if (local) {
    onStatus?.(200);
    return local;
  }
  try {
    const headers = signedGetHeaders(slug, url);
    if (!headers) return apGetJson(url, onStatus);
    const r = await safeFetch(url, { headers });
    // De status doorgeven aan wie erom vroeg: null alleen zegt "het lukte
    // niet", en dat is te weinig om een WEIGERING van een STORING te
    // onderscheiden. Wie geen callback meegeeft merkt hier niets van.
    if (typeof onStatus === 'function') onStatus(r.status);
    if (!r.ok) return null;
    const len = Number(r.headers.get('content-length') || 0);
    if (len > 3_000_000) return null;
    return await r.json();
  } catch { return null; }
}

export async function apGetJson(url, onStatus) {
  try {
    const r = await safeFetch(url, { headers: { Accept: 'application/activity+json' } });
    // Zoals bij signedGetJson: wie wil weten OF er om een handtekening werd
    // gevraagd, heeft de status nodig, niet alleen een null.
    if (typeof onStatus === 'function') onStatus(r.status);
    if (!r.ok) return null;
    const len = Number(r.headers.get('content-length') || 0);
    if (len > 3_000_000) return null;
    return await r.json();
  } catch { return null; }
}
