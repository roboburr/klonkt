/**
 * ActivityPub — public endpoints (Phase 1: discover + fetch).
 *
 *   GET /.well-known/webfinger?resource=acct:<slug>@<host>
 *   GET /ap/users/:slug            actor (content-negotiated: AP-JSON vs redirect to HTML profile)
 *   GET /ap/users/:slug/outbox     OrderedCollection of Create(Note)
 *   GET /ap/users/:slug/followers  count-only OrderedCollection
 *   GET /ap/users/:slug/featured   pinned posts (Mastodon "Featured" tab)
 *   GET /ap/notes/:id              a single Note
 *   POST /ap/users/:slug/inbox, /ap/inbox  → 202 (Follow/Accept + signature verify: next step)
 *
 * Mounted before resolveSite; resolves the site by slug itself.
 */
import express from 'express';
import { readFileSync } from 'fs';
import db, { isoSql } from '../config/database.js';
import AP, { followDelivery, listOwnerFollowRequests, listSentFollowRequests } from '../services/ActivityPubService.js';
import { apReadLimiter, apInboxLimiter } from '../middleware/rate-limit.js';
import { apEnabled } from '../services/SettingsService.js';
import OAuth from '../services/OAuthService.js';
import * as Guardianship from '../services/guardianship/index.js';
import * as ConversationKey from '../services/conversation-key.js';
import * as IdentityProof from '../services/IdentityProof.js';
import Door from '../services/door.js';
import DoorWatch from '../services/door-watch.js';
import * as Migration from '../services/MigrationService.js';
import { getPrimarySite } from '../middleware/site.js';
import multer from 'multer';
import path from 'path';
import fs from 'fs';
import { randomUUID } from 'crypto';
import { mediaDir } from '../config/paths.js';
import { papEnabled } from '../config/features.js';
import { enrollmentEnabled, papActorMuted, papActorVisible, papDeparted, papDepartedStatus, papFeedVisibilityChanged, papNoteSuspended, papSiteMaySend, papSiteMuted, papSiteSuspended, papSiteVisible } from '../services/PapAccounts.js';
import { starterFeed, starterCursor } from '../services/PapStarterFeed.js';
import { recordPapMediaOwner } from '../services/PapStorage.js';
import { stripUpload, STRIP_FAILED } from '../services/MediaPrivacy.js';
import { hostOf as siteHost } from '../services/SiteHost.js';
import { videoChannelId } from '../services/ap-core.js';
import * as VideoChannel from '../services/VideoChannel.js';

const router = express.Router();

/**
 * Welke pagina vraagt de lezer? (shaer-sk4)
 *
 * Hier stond `!!req.query.page` -- of de parameter er STAAT, niet welke. Daardoor
 * gaf ?page=2 en ?page=99 allemaal pagina 1, en noemde het antwoord zichzelf ook
 * nog pagina 1. Onleesbaar getal of geen parameter: dan de wortel.
 */
function paginaNr(req) {
  if (req.query.page === undefined) return false;
  const n = Math.floor(Number(req.query.page));
  return Number.isFinite(n) && n > 0 ? n : 1;
}
// The whole fediverse layer can be turned off (solo "no federation" mode):
// then /ap/*, WebFinger and NodeInfo are simply gone — the site is undiscoverable
// and unfederatable. CRITICAL: this router is mounted at root (app.use(apRoutes)), so a
// blanket res.status(404) here ran for EVERY request and 404'd the whole site when AP was
// off. Use next('router') to SKIP this router entirely and let the normal routes handle it
// (the /ap/* paths then fall through to the app's normal 404, which is correct).
router.use((req, res, next) => { if (!apEnabled()) return next('router'); next(); });
// Generous per-IP baseline over the AP-READ paths. The inbox POST gets an
// additional, tighter cap inline (it triggers outbound fetches).
//
// PADGEBONDEN, niet router.use kaal (Barts 429-jacht, 9-8): deze router is op
// de ROOT gemonteerd, dus een kale use() draait voor ELKE request van de hele
// site -- pagina's, media, avatars, de PWA. De guardian-PWA met honderd
// ward-avatars leegde zo in seconden een emmer die "voor /ap-reads" heette,
// en hield hem leeg: vandaar een Too many requests die niet overging. De
// kijkbuis die dit vond: een lege /ap-teller naast remaining: 0.
router.use(['/ap', '/.well-known', '/nodeinfo'], apReadLimiter);

// De scopepoort (shaer-4jb1). Een token dat we kennen maar dat dit verzoek niet
// dekt, krijgt hier al een FEP-c180-antwoord, zodat een app hoort WAAROM, in
// plaats van een kale 403 die op een dood token lijkt.
function invalidBearer(res) {
  return res.set('Cache-Control', 'no-store')
    .set('WWW-Authenticate', 'Bearer error="invalid_token"')
    .status(401).json({ error: 'invalid_token' });
}

router.use('/ap/users/:slug', (req, res, next) => {
  const authorization = req.headers.authorization;
  const t = OAuth.inspectBearer(authorization);
  if (t?.pap_suspended_at) return res.set('Cache-Control', 'no-store').status(403).json({ error: 'account_suspended' });
  // Een token dat we niet (meer) kennen krijgt dat te horen, ook als het account
  // zelf al dicht of weg is (shaer-5k8g): een app moet weten dat hij eruit ligt,
  // en niet dat de server het adres niet kan vinden.
  if (!t && /^Bearer(?:\s|$)/i.test(authorization || '')) return invalidBearer(res);
  const reading = req.method === 'GET' || req.method === 'HEAD';
  // Een opgeheven account (shaer-5k8g) is weg en komt niet terug.
  if (papDeparted(req.params.slug)) {
    const last = reading && req.path === '/' ? AP.buildDepartedActor(baseUrl(req), req.params.slug) : null;
    return last ? AP.sendAP(res, last, 'no-store') : res.set('Cache-Control', 'no-store').sendStatus(papDepartedStatus(req.params.slug));
  }
  // Wie vertrekt houdt alleen zijn adres over; al het andere is weg van het net.
  const address = reading && req.path === '/' && !papSiteMuted(req.params.slug);
  if (!address && papSiteSuspended(req.params.slug)) return res.set('Cache-Control', 'no-store').sendStatus(404);
  if (!t) return next();
  const need = OAuth.needFor(req);
  const pendingOutbox = req.method === 'POST' && /^\/outbox\/?$/i.test(req.path);
  if (papEnabled() && (t.pap_status === 'rejected' || (!pendingOutbox && need?.startsWith('write') && t.pap_status !== 'approved'))) {
    return res.status(403).json({ error: t.pap_status === 'rejected' ? 'account_rejected' : 'account_pending' });
  }
  if (!need || OAuth.scopeAllows(t.scope, need)) return next();
  return OAuth.clientNotAuthorized(res, { clientId: t.client_id, need });
});
let _ver = '1.0.0';
try { _ver = JSON.parse(readFileSync(new URL('../../package.json', import.meta.url))).version || _ver; } catch { /* keep default */ }

const baseUrl = (req) => (process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, '');
const hostOf = (req) => siteHost(baseUrl(req)) || req.get('host');
const publicSite = (slug) => db.prepare(`SELECT * FROM sites s WHERE slug = ? AND (is_public IS NULL OR is_public = 1) AND ${papSiteVisible('s.slug')}`).get(slug);
// Ook wie aan het vertrekken is (shaer-5k8g): zijn nieuwe account moet dit adres
// nog kunnen opzoeken om te zeggen "dat was ik". Alleen voor WebFinger en de
// actor zelf, die dan kaal is (buildActor).
const addressOf = (slug) => db.prepare(`SELECT * FROM sites s WHERE slug = ? AND (is_public IS NULL OR is_public = 1) AND ${papSiteMaySend('s.slug')}`).get(slug);
// The primary site, via the one source of truth in middleware/site.js — which
// falls back to the oldest site when nothing carries the is_primary flag. This
// route used to keep its own is_primary-only copy, so a fresh instance whose
// site was never flagged served its HTML at / (that resolver falls back) while
// WebFinger and the actor route insisted it had no primary at all.
const primarySlug = () => { const s = getPrimarySite(); return s && s.slug; };
// A hostname as a human types it and as DNS stores it are the same host:
// `🩵.is.wildenvrij.nl` IS `xn--zz9h.is.wildenvrij.nl`. WHATWG URL does the IDNA,
// so compare the ASCII form and never the bytes the client happened to send.
const asciiHost = (h) => {
  try { return new URL(`https://${h}`).host.toLowerCase(); } catch { return String(h).trim().toLowerCase(); }
};

// ── host-meta ─────────────────────────────────────────────────────
// De klassieke eerste stap van WebFinger (RFC 6415): een client die het
// webfinger-pad niet wil raden, vraagt hier de sjabloon op. Mastodon serveert
// dit ook, en een client die ermee begint kreeg bij ons een 404 en gaf het dan
// op -- terwijl de webfinger eronder gewoon werkte.
//
// Twee vormen, want beide worden in het wild gevraagd: XRD (het origineel) en
// JRD (de JSON-variant, RFC 6415 §3).
const lrddSjabloon = (req) => `${baseUrl(req)}/.well-known/webfinger?resource={uri}`;

router.get('/.well-known/host-meta', (req, res) => {
  res.type('application/xrd+xml; charset=utf-8');
  res.set('Cache-Control', 'public, max-age=86400');
  res.send(`<?xml version="1.0" encoding="UTF-8"?>
<XRD xmlns="http://docs.oasis-open.org/ns/xri/xrd-1.0">
  <Link rel="lrdd" template="${lrddSjabloon(req)}"/>
</XRD>`);
});

router.get('/.well-known/host-meta.json', (req, res) => {
  res.type('application/jrd+json; charset=utf-8');
  res.set('Cache-Control', 'public, max-age=86400');
  res.send(JSON.stringify({ links: [{ rel: 'lrdd', template: lrddSjabloon(req) }] }));
});

// ── WebFinger ─────────────────────────────────────────────────────
/**
 * De `resource` uitpakken tot de gebruiker die bedoeld wordt.
 *
 * RFC 7033 schrijft een URI voor, en `acct:` is de nette vorm -- maar in het
 * wild komen er vier spellingen langs, en drie daarvan wezen we af met een 400
 * terwijl we prima wisten wie er bedoeld werd:
 *
 *   acct:naam@host      de nette vorm (Mastodon stuurt altijd deze)
 *   naam@host           zonder schema
 *   @naam@host          met het apenstaartje dat mensen intypen
 *
 * Coulant zijn kost hier niets: het antwoord noemt altijd de canonieke
 * `acct:`-vorm terug, dus een slordige vraag levert geen slordig antwoord.
 *
 * De ACTOR-URI als resource (die Mastodon ook accepteert) hoort hier NIET bij,
 * bewust: test/webfinger-bare-host.test.js legt vast dat die een 400 geeft.
 * Dat is een uitgesproken keuze van eerder en geen vergetelheid, dus die draai
 * ik niet om als bijvangst van een coulance-fix.
 */
function webfingerGebruiker(resource) {
  const r = String(resource || '').trim();
  if (!r) return null;
  const acct = r.match(/^(?:acct:)?@?([^@/]+)@(.+)$/i);
  return acct ? acct[1] : null;
}

/**
 * Is dit een vraag naar de WORTEL van deze server?
 *
 * FEP-61cf laat de home instance webfingeren op "the root URL of the destination
 * site" om ons token-endpoint te vinden. Dat is een URL en geen `acct:`, dus hij
 * strandde hierboven op de 400 -- terwijl een ACTOR-URI met een pad wel degelijk
 * een 400 hoort te blijven (dat legt test/webfinger-bare-host.test.js vast, en
 * dat is een uitgesproken keuze van eerder). Vandaar: alleen origin + '/' telt,
 * alles met een pad niet.
 */
function isEigenWortel(resource, req) {
  const r = String(resource || '').trim();
  if (!/^https?:\/\//i.test(r)) return false;
  try {
    const u = new URL(r);
    if (u.pathname && u.pathname !== '/') return false;
    if (u.search || u.hash) return false;
    return asciiHost(u.host) === asciiHost(hostOf(req));
  } catch { return false; }
}

router.get('/.well-known/webfinger', (req, res) => {
  if (papEnabled()) res.set('Cache-Control', 'no-store');
  if (isEigenWortel(req.query.resource, req)) {
    res.type('application/jrd+json; charset=utf-8');
    res.set('Cache-Control', 'public, max-age=300');
    return res.send(JSON.stringify({
      subject: baseUrl(req) + '/',
      links: [
        // Waar een home instance ondertekend een token mag ophalen (FEP-61cf
        // stap 2/3). Host-niveau en niet per site: het token zegt WIE er binnen
        // is, niet waar hij binnen mag -- dat besluit valt bij de poort.
        { rel: 'http://purl.org/openwebauth/v1', href: baseUrl(req) + '/owa/token' },
      ],
    }));
  }
  // ── Een did:key: welk account zegt dat het deze sleutel is? ──────
  //
  // FEP-c390 zet het bewijs op de actor en zegt niets over vinden. Wie een
  // papieren sleutel vasthoudt (shaer-jpxj) en wil weten bij welk account hij
  // hoort -- bij een verhuizing, of om iemand na te lopen -- vraagt het hier:
  // RFC 7033 laat elke URI als resource toe, dus dit is gewoon WebFinger.
  //
  // Alleen wat NU klopt: elke verklaring wordt opnieuw nagelopen tegen de
  // actor waar ze op staat, en alleen openbare sites tellen, net als bij acct:.
  // Twee accounts met dezelfde sleutel zijn mogelijk en horen er dan allebei
  // te staan: dat is precies het oude en het nieuwe account na een verhuizing.
  // De vrager leert niets dat niet al op die actors staat.
  const did = String(req.query.resource || '').trim();
  if (IdentityProof.publicKeyFromDidKey(did)) {
    const base = baseUrl(req);
    // De LIKE voorselecteert alleen; base58 bevat geen % of _.
    const actors = db.prepare(`SELECT * FROM sites s WHERE identity_proofs LIKE ? AND (is_public IS NULL OR is_public = 1)
      AND ${papSiteVisible('s.slug')} ORDER BY slug`)
      .all(`%${did}%`)
      .filter((site) => {
        const me = AP.actorId(base, site.slug);
        return readProofs(site).some((b) => b && b.subject === did && IdentityProof.checkStatement(b, me).ok);
      })
      .map((site) => AP.actorId(base, site.slug));
    if (!actors.length) return res.status(404).end();
    res.type('application/jrd+json; charset=utf-8');
    // Korter dan bij acct:: wie een sleutel net weghaalde, hoort dat snel terug te zien.
    res.set('Cache-Control', papEnabled() ? 'public, no-cache' : 'public, max-age=60');
    return res.send(JSON.stringify({
      subject: did,
      aliases: actors,
      links: actors.map((href) => ({ rel: 'self', type: 'application/activity+json', href })),
    }));
  }
  const user = webfingerGebruiker(req.query.resource);
  if (!user) return res.status(400).type('text/plain').send('bad resource');
  // Het videokanaal van een site: <slug>.video (VideoChannel.js). Zo zoekt PeerTube.
  const videoSite = VideoChannel.siteOfHandle(user);
  if (videoSite) {
    const channel = videoChannelId(baseUrl(req), videoSite.slug);
    res.type('application/jrd+json; charset=utf-8');
    res.set('Cache-Control', 'public, max-age=300');
    return res.send(JSON.stringify({
      subject: `acct:${videoSite.slug}.video@${hostOf(req)}`,
      aliases: [channel],
      links: [{ rel: 'self', type: 'application/activity+json', href: channel }],
    }));
  }
  let site = addressOf(user);
  // `acct:<host>@<host>` asks for this server's primary actor — the convention
  // Shaer's Handle relies on so a Ward is reachable without knowing anyone's
  // slug. Typing `🩵.is.wildenvrij.nl`, pasting `https://🩵.is.wildenvrij.nl`
  // (which the client's URL parser silently punycodes) and sending the xn--
  // form by hand are three spellings of one address; all arrive here with the
  // host sitting in the user position, and all must find the same actor.
  if (!site && asciiHost(user) === asciiHost(hostOf(req))) {
    const slug = primarySlug();
    if (slug) site = publicSite(slug);
  }
  if (!site) return res.status(papDeparted(user) ? papDepartedStatus(user) : 404).end();
  res.type('application/jrd+json; charset=utf-8');
  res.set('Cache-Control', papEnabled() ? 'public, no-cache' : 'public, max-age=300');
  const actorUri = AP.actorId(baseUrl(req), site.slug);
  const profileUrl = baseUrl(req) + (site.slug === primarySlug() ? '/' : `/user/${encodeURIComponent(site.slug)}`);
  res.send(JSON.stringify({
    subject: `acct:${site.slug}@${hostOf(req)}`,
    aliases: papEnabled() ? [actorUri] : [actorUri, profileUrl],
    links: [
      { rel: 'self', type: 'application/activity+json', href: actorUri },
      ...(papEnabled() ? [] : [{ rel: 'http://webfinger.net/rel/profile-page', type: 'text/html', href: profileUrl }]),
      // FEP-61cf: hier stuurt een doelsite deze gebruiker heen om zich te
      // bewijzen. Zonder deze regel valt zo'n site terug op /magic geraden --
      // wat toevallig klopt, maar raden is geen afspraak.
      { rel: 'http://purl.org/openwebauth/v1#redirect', href: baseUrl(req) + '/magic' },
    ],
  }));
});

// ── Actor ─────────────────────────────────────────────────────────
router.get('/ap/users/:slug', (req, res) => {
  const site = addressOf(req.params.slug);
  if (!site) return res.status(404).end();
  if (!papEnabled() && !AP.apWants(req)) {
    // A browser hit the AP actor URL → send them to the human profile.
    const human = site.slug === primarySlug() ? '/' : `/user/${encodeURIComponent(site.slug)}`;
    return res.redirect(302, baseUrl(req) + human);
  }
  site.primary_slug = primarySlug();
  AP.sendAP(res, AP.buildActor(baseUrl(req), site));
});

// ── Outbox ────────────────────────────────────────────────────────
router.get('/ap/users/:slug/outbox', async (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  // Authorized fetch (30-7): who is asking decides what they see.
  //  - the owner's own app (bearer) and a verified accepted follower or
  //    guardian get the friends-only history too, so a NEW friend's backfill
  //    brings the past along (Robins besluit: vrienden krijgen de
  //    geschiedenis mee);
  //  - a verified caller this instance BLOCKS gets an EMPTY collection, not
  //    even the public set: a block is a closed door, and a signed fetch is
  //    the caller knocking with their name on it;
  //  - everyone else gets the public collection, exactly as before.
  const bearer = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  let verifiedActor = null;
  if (!bearer && req.headers['signature']) {
    const verified = await AP.verifyRequest(req).catch(() => null);
    verifiedActor = verified && verified.id;
  }
  if (papSiteSuspended(site.slug)) return res.set('Cache-Control', 'no-store').sendStatus(404);
  const audience = AP.outboxAudience(req.params.slug, {
    bearerSlug: bearer ? bearer.site.slug : null,
    verifiedActor,
  });
  if (audience === 'blocked') {
    return AP.sendAP(res, AP.buildOutbox(baseUrl(req), site, [], [], { page: paginaNr(req) }), 'private, no-store');
  }
  // ECHT DOORBLADEREN (shaer-sk4). Hier stonden twintig posts uit SQL met een
  // tweede kap van twintig eroverheen: alles daarvoor was niet op een volgende
  // pagina maar helemaal onbereikbaar. outboxSlice pagineert over de UNION van
  // posts en tracks, want die vlechten op datum en zijn met twee losse queries
  // niet te offsetten.
  //
  // De tracks gaan mee voor iedereen die de deur door mag; de blocked-tak
  // hierboven levert bewust een outbox ZONDER posts en zonder tracks.
  const nr = paginaNr(req);
  // Wie de maker IS, krijgt ook de posts voor alleen de mensen erin
  // (shaer-ypug): de eigen app, en de instantie waar het account naartoe
  // verhuisde -- FEP-1580 behandelt die als ons. Een volger of guardian niet.
  // En wie ondertekend vraagt, krijgt de DM's die aan HEM gericht waren.
  const metDirect = !!(bearer && bearer.site.slug === req.params.slug)
    || (verifiedActor ? AP.isMoveTarget(site.slug, verifiedActor) : false);
  const { posts, tracks, dms, totaal } = AP.outboxSlice(site.id, {
    fanOnly: audience === 'friend',
    metDirect,
    dmVoor: verifiedActor || null,
    offset: (Math.max(1, nr || 1) - 1) * AP.PAGINA_GROOTTE,
    limit: AP.PAGINA_GROOTTE,
  });
  // FEP-1580: de instantie waar dit account naartoe verhuisd is krijgt de
  // RAUWE inhoud, met [[track:]] en [[playlist:]] er nog in. Zij is een
  // Klonkt en rendert die zelf tot een speler. De gebakken variant komt
  // daar aan als tekstlink, en is bovendien onherstelbaar afgeknot: het
  // bakken plakt hooguit vier titels aan.
  const rauweInhoud = verifiedActor ? AP.isMoveTarget(site.slug, verifiedActor) : false;
  const ob = AP.buildOutbox(baseUrl(req), site, posts, tracks, { page: nr, totalItems: totaal, alGesneden: true, rauweInhoud, dms });
  if (audience === 'friend') {
    // The owner's app builds its feed from this leg, and every note here is
    // by the site itself, so give it a byline too (avatar + name): de
    // ingesloten actor in attributedTo, net als de tijdlijn.
    const me = AP.selfAuthor(baseUrl(req), site);
    // De kaart op je eigen post (shaer-k3f): dezelfde quote/preview die de
    // tijdlijn voor andermans posts draagt, uit de snapshots die
    // deliverCreate bij het publiceren opsloeg. Op note-id gekoppeld, want
    // buildOutbox sorteert en mengt tracks erdoorheen. De embed alleen voor de
    // BEARER en langs zijn eigen poort: een remote vriend krijgt hem niet
    // (diens server resolvet en gate zelf bij ontvangst), en een ward zonder
    // open embeds-poort krijgt hem hier net zo min als in de tijdlijn.
    const byNote = new Map(posts.map((p) => [AP.noteId(baseUrl(req), p.id), p]));
    const bearerEmbeds = bearer ? (() => {
      const isWard = (() => { try { return Guardianship.listGuardians(bearer.site.slug).length > 0; } catch { return false; } })();
      return Guardianship.externalEmbedsAllowed(bearer.site.external_embeds, isWard)
        ? { playback: Guardianship.externalPlaybackAllowed(bearer.site.external_playback, isWard) } : null;
    })() : null;
    for (const it of ob.orderedItems) {
      if (it && it.object && typeof it.object === 'object') {
        it.object.attributedTo = AP.actorObject(
          (typeof it.object.attributedTo === 'string' ? it.object.attributedTo : undefined) || AP.actorId(baseUrl(req), site.slug),
          me,
        );
        const row = byNote.get(it.object.id);
        if (row) {
          it.object.quote = AP.quoteObject(row.quote_json);
          if (bearerEmbeds) {
            it.object.preview = AP.previewObject(row.embed_json, { playback: bearerEmbeds.playback });
          }
        }
      }
    }
  }
  AP.sendAP(res, ob, (audience === 'friend' || (dms && dms.length)) ? 'private, no-store' : undefined);
});

// ── Follow-QR (Robins verzoek, 31-7) ──────────────────────────────
// The QR carries an HTTPS url, not the share: scheme: camera apps (Google
// Lens voorop) treat unknown schemes as plain text and only offer to OPEN
// https links (Robins melding, 31-7). The url lands on the interstitial
// below, whose one big button fires the share: scheme — from a browser the
// custom scheme DOES work (BROWSABLE intent-filter; Safari prompts).
// Public on purpose: it encodes only the public handle, and the app's plain
// image loaders carry no bearer.
router.get('/ap/users/:slug/follow-qr.png', async (req, res) => {
  if (papEnabled()) return res.sendStatus(404);
  const site = db.prepare('SELECT slug FROM sites WHERE slug = ?').get(req.params.slug);
  if (!site) return res.status(404).end();
  try {
    const { default: QRCode } = await import('qrcode');
    const png = await QRCode.toBuffer(`${baseUrl(req)}/ap/users/${encodeURIComponent(site.slug)}/follow`, { width: 600, margin: 1 });
    res.set('Content-Type', 'image/png');
    res.set('Cache-Control', 'public, max-age=86400');
    res.send(png);
  } catch (e) {
    console.warn('[AP] follow-qr failed:', e && e.message);
    res.status(500).end();
  }
});

// The interstitial the QR opens: one big button into Shaer, and the handle
// in plain sight for whoever has no Shaer (yet).
router.get('/ap/users/:slug/follow', (req, res) => {
  if (papEnabled()) return res.sendStatus(404);
  const site = db.prepare('SELECT slug, title FROM sites WHERE slug = ?').get(req.params.slug);
  if (!site) return res.status(404).end();
  const host = hostOf(req);
  const esc = (t) => String(t).replace(/[<>&"]/g, (c) => ({ '<': '&lt;', '>': '&gt;', '&': '&amp;', '"': '&quot;' }[c]));
  const handle = `@${site.slug}@${host}`;
  const name = esc(site.title || site.slug);
  res.set('Cache-Control', 'public, max-age=3600');
  res.send(`<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Follow ${name}</title>
<style>
  body { font-family: system-ui, sans-serif; margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center;
         background: linear-gradient(160deg, #5A32E6, #2a1a5e); color: #fff; text-align: center; }
  main { padding: 32px; max-width: 420px; }
  h1 { font-size: 1.5rem; margin: 0 0 .4rem; }
  .handle { opacity: .85; font-family: ui-monospace, monospace; word-break: break-all; }
  a.go { display: block; margin: 28px auto 14px; padding: 16px 28px; border-radius: 999px; background: #fff; color: #2a1a5e;
         font-weight: 700; font-size: 1.15rem; text-decoration: none; }
  p.small { font-size: .85rem; opacity: .75; line-height: 1.5; }
</style></head><body><main>
  <h1>Follow ${name}</h1>
  <div class="handle">${esc(handle)}</div>
  <a class="go" href="share:social/follow/AP/${esc(handle)}">Open in Shaer</a>
  <p class="small">No Shaer? Any fediverse app can follow ${esc(handle)}.</p>
</main></body></html>`);
});

/** De byline-gegevens uit een tijdlijnrij, langs de emoji-poort. */
function authorInfoFrom(r, prefix, gates) {
  const info = {
    name: r[`${prefix}name`] || undefined, handle: r[`${prefix}handle`] || undefined,
    icon: r[`${prefix}icon`] || undefined, url: r[`${prefix}url`] || undefined,
    emojis: (() => { try { return r[`${prefix}emoji_json`] ? JSON.parse(r[`${prefix}emoji_json`]) : undefined; } catch { return undefined; } })(),
  };
  return (info.name || info.handle || info.icon) ? gates.gateAuthor(info) : undefined;
}

// ── Een tijdlijnpost als AS2-item: EEN beschrijving van de kaartvorm ──
//
// Zelfde reden als messageItem hieronder: de volledige lezing en de
// verschil-lezing bouwen dezelfde kaart, en twee beschrijvingen lopen uit de
// pas zonder dat iemand het merkt.
function timelineItem(t, { p, reactions }) {
  const authorInfo = (r, prefix) => authorInfoFrom(r, prefix, p);
  const {
    embedsAllowed, playbackAllowed, imagesAllowed, musicAllowed, videoAllowed, quotesAllowed, emojiAllowed,
  } = p;
  const reacties = reactions || new Map();
    const auteur = authorInfo(t, 'author_');
    const booster = authorInfo(t, 'reblog_');
    const boosterUri = t.reblog_url || t.reblog_handle || undefined;
    return {
    id: `${t.id}#create`,
    // EEN BOOST IS EEN ANNOUNCE (shaer-nmw): een Create met een
    // zijkanaal-property was onze uitvinding; de wrapper is de standaard, en
    // elke AP-client leest hem al.
    type: booster ? 'Announce' : 'Create',
    actor: booster ? (AP.actorObject(boosterUri || t.author_uri, booster)) : t.author_uri,
    published: t.published || t.created_at || undefined,
    object: {
      id: t.id,
      type: 'Note',
      // AS2 staat een INGESLOTEN actor toe; dan heeft elke client de byline,
      // niet alleen de onze (shaer-nmw).
      attributedTo: AP.actorObject(t.author_uri, auteur),
      content: t.content,
      url: t.url || undefined,
      published: t.published || t.created_at || undefined,
      sensitive: !!t.nsfw,
      summary: t.cw || undefined,
      // Friends' media travels along (media_json → AS2 attachment), so the
      // client renders their images/audio like own outbox posts.
      attachment: AP.gateAttachments(AP.timelineAttachments(t.media_json), { images: imagesAllowed, audio: musicAllowed, video: videoAllowed }),
      // The note's preserved tags, so the client can render them: FEP-9098
      // Emoji tags (:shortcode: → image) and FEP-e232 Link tags (quotes /
      // inline object references). Combined into one `tag` array; omitted
      // when the note has neither.
      tag: (() => {
        const tags = [...(emojiAllowed ? (AP.timelineEmojis(t.emoji_json) || []) : []), ...(AP.timelineObjectLinks(t.link_json) || [])];
        return tags.length ? tags : undefined;
      })(),
      // Whether THIS account already liked/boosted the note, so the app's
      // detail-view buttons show the current state (and can toggle/undo).
      'shaer:liked': !!(reacties.get(t.id) || {}).liked,
      'shaer:boosted': !!(reacties.get(t.id) || {}).boosted,
      // FEP-044f: de geciteerde post als object, zodat de client een kaart
      // rendert in plaats van een kale link. AS2 preview is diezelfde kaart
      // voor een EXTERNE link: thumbnail, nooit de iframe van de aanbieder.
      // Allebei weg zodra hun poort dicht staat; de speler in preview hangt
      // aan de playback-poort.
      quote: quotesAllowed ? AP.quoteObject(t.quote_json) : undefined,
      preview: embedsAllowed ? AP.previewObject(t.embed_json, { playback: playbackAllowed }) : undefined,
    },
  };
}

/** Een inkomend antwoord op je eigen post als AS2-item. */
function replyItem(m, { base, me, myHandle, p }) {
  return {
    id: `${m.object_uri}#create`,
    type: 'Create',
    actor: m.actor_uri,
    published: AP.isoStamp(m.published || m.created_at),
    object: {
      id: m.object_uri,
      type: 'Note',
      attributedTo: AP.actorObject(m.actor_uri, (m.actor_name || m.actor_handle || m.actor_icon) ? p.gateAuthor({
        name: m.actor_name || undefined, handle: m.actor_handle || undefined,
        icon: m.actor_icon || undefined, url: m.actor_url || undefined,
        emojis: (() => { try { return m.actor_emoji_json ? JSON.parse(m.actor_emoji_json) : undefined; } catch { return undefined; } })(),
      }) : undefined),
      content: AP.stripLeadingMentions(m.content),
      inReplyTo: m.parent_uri || `${base}/ap/notes/${m.post_id}`,
      published: AP.isoStamp(m.published || m.created_at),
      to: [me],
      tag: [{ type: 'Mention', href: me, name: myHandle }, ...(AP.timelineEmojis(m.emoji_json) || [])],
      attachment: AP.gateAttachments(AP.timelineAttachments(m.media_json), { images: p.imagesAllowed, audio: p.musicAllowed, video: p.videoAllowed }),
      quote: p.quotesAllowed ? AP.quoteObject(m.quote_json) : undefined,
      preview: p.embedsAllowed ? AP.previewObject(m.embed_json, { playback: p.playbackAllowed }) : undefined,
    },
  };
}

/** Wat deze lezer mag (FEP-633c 5.6), op EEN plek.
 *
 *  De verschil-lezing draagt ze net zo goed: een antwoord zonder rechten zou
 *  de client naar zijn standaard laten terugvallen, en die standaard is
 *  'alles mag'. Dan zet een gesloten poort zichzelf stil open. Dezelfde reden
 *  waarom een 304 de caps met rust laat.
 */
function capabilitiesOf(p, gate) {
  return {
      'shaer:externalEmbeds': p.embedsAllowed,
      'shaer:externalPlayback': p.playbackAllowed,
      // Leaving the app is the same decision as playing inside it: with the
      // gate shut a link is shown but not followed, so the door is closed too
      // and not just the picture over it.
      'shaer:externalLinks': p.playbackAllowed,
      // De rest van de familie (8-8): de app hoort VOORAF te weten wat hij mag
      // aanbieden in plaats van het bij de eerste weigering te ontdekken. De
      // (+) kaart leest shaer:compose al (Barts gate); de rest is er voor de
      // schermen die nog komen. Serveren wat waar is kost hier niets.
      'shaer:compose': p.composeAllowed,
      'shaer:replies': p.repliesAllowed,
      'shaer:messages': p.messagesAllowed,
      'shaer:images': p.imagesAllowed,
      'shaer:music': p.musicAllowed,
      'shaer:video': p.videoAllowed,
      'shaer:quoteCards': p.quotesAllowed,
      'shaer:customEmoji': p.emojiAllowed,
      'shaer:externalThreads': p.threadsAllowed,
      'shaer:following': p.followingAllowed,
      // Stond in de catalogus mét kolom, en ontbrak hier: de guardian zag de
      // poort in zijn paneel en de app van het kind heeft er nooit van gehoord.
      // Gevonden door de pariteitstest, niet door iemand die het toevallig zag.
      'shaer:accountMove': gate('gate_account_move'),
      'shaer:accountDelete': gate('gate_account_delete'),
    };
}

// ── De poorten van een lezer, op EEN plek (FEP-633c) ─────────────
//
// De inbox-lezing rekende ze inline uit. Nu er meer lezingen zijn die
// dezelfde poorten moeten eerbiedigen (de gesprekken, de geschiedenis), zou
// dat evenveel kopieen worden -- en een poort die op een van die plekken
// vergeten wordt, levert stil iets uit dat dicht hoorde te staan.
function gatesFor(site) {
  const isWard = (() => { try { return Guardianship.listGuardians(site.slug).length > 0; } catch { return false; } })();
  const embeds = Guardianship.externalEmbedsAllowed(site.external_embeds, isWard);
  const gate = (col) => Guardianship.wardGateAllowed(site[col], isWard);
  const emoji = gate('gate_custom_emoji');
  return {
    isWard,
    embedsAllowed: embeds,
    playbackAllowed: embeds && Guardianship.externalPlaybackAllowed(site.external_playback, isWard),
    imagesAllowed: gate('gate_images'),
    musicAllowed: gate('gate_music'),
    videoAllowed: gate('gate_video'),
    quotesAllowed: gate('gate_quote_cards'),
    emojiAllowed: emoji,
    messagesAllowed: gate('gate_messages'),
    composeAllowed: gate('gate_compose'),
    repliesAllowed: gate('gate_replies'),
    threadsAllowed: gate('external_threads'),
    followingAllowed: gate('gate_following'),
    // Emoji dicht raakt ook de bylines: de plaatjes in een naam komen net zo
    // goed van een vreemde server. De naam zelf blijft, met :shortcode: als tekst.
    gateAuthor: (a) => (a && !emoji ? { ...a, emojis: undefined } : a),
  };
}

/**
 * De naam waaronder deze lezer zichzelf herkent in een Mention.
 *
 * Via deriveHandle op de actor-URI, niet uit de slug hier opgebouwd. Dit stond
 * er als `@${slug}@${host}` met `@${slug}` als terugval, en die terugval is een
 * HALVE naam: zonder host zegt @dev niets op een oppervlak waar iedereen @dev
 * kan heten. Hij ging alleen af bij een onparseerbare PUBLIC_BASE_URL -- maar
 * dan klopt elke URI die we bouwen al niet, en is de kale actor-URI (wat
 * deriveHandle dan teruggeeft) eerlijker dan een naam die compleet lijkt.
 */
function ownHandle(base, slug) {
  return AP.deriveHandle(AP.actorId(base, slug));
}

// ── Een bericht als AS2-item: EEN beschrijving van de kaartvorm ──
//
// Gebruikt door de inbox-lezing en door de gesprekslezingen. Twee keer
// opschrijven is twee vormen die uit de pas kunnen lopen, en dat merk je pas
// als een kaart ergens anders rendert dan waar je keek.
function messageItem(m, { base, me, myHandle, p }) {
  return {
    id: `${m.object_uri}#create`,
    type: 'Create',
    actor: m.actor_uri,
    published: AP.isoStamp(m.published || m.created_at),
    object: {
      id: m.object_uri,
      type: 'Note',
      attributedTo: AP.actorObject(m.actor_uri, (m.actor_name || m.actor_handle || m.actor_icon) ? p.gateAuthor({
        name: m.actor_name || undefined, handle: m.actor_handle || undefined,
        icon: m.actor_icon || undefined, url: m.actor_url || undefined,
        emojis: (() => { try { return m.actor_emoji_json ? JSON.parse(m.actor_emoji_json) : undefined; } catch { return undefined; } })(),
      }) : undefined),
      content: AP.stripLeadingMentions(m.content),
      url: m.note_url || undefined,
      // Waar dit een antwoord op is (Robins melding, 26-8). Zonder dit veld
      // kwam elk antwoord binnen als het begin van een gesprek: de client kan
      // een keten alleen teruglopen langs inReplyTo. De andere twee legs
      // (replyItem uit ap_interactions, sentItem via buildNote) droegen hem
      // al -- deze was de enige die hem niet eens opsloeg.
      inReplyTo: m.in_reply_to || undefined,
      published: AP.isoStamp(m.published || m.created_at),
      // Addressed to us and to nobody we know of: the other recipients of a
      // note to several people are not ours to see, so we serve what we know.
      to: [me],
      // The Mention is how the client recognises itself as the addressee and
      // groups the note into a conversation. No FEP-e232 link tags here: a
      // mention row keeps the resolved quote, not the raw tags.
      tag: [{ type: 'Mention', href: me, name: myHandle }, ...(p.emojiAllowed ? (AP.timelineEmojis(m.emoji_json) || []) : [])],
      attachment: AP.gateAttachments(AP.timelineAttachments(m.media_json), { images: p.imagesAllowed, audio: p.musicAllowed, video: p.videoAllowed }),
      // FEP-633c: what kind of message this is. The wave is a gentle nudge from
      // a guardian; the help request is the buoy. Both render differently.
      'shaer:wave': m.wave ? true : undefined,
      'shaer:helpRequest': m.help_request ? true : undefined,
      quote: p.quotesAllowed ? AP.quoteObject(m.quote_json) : undefined,
      preview: p.embedsAllowed ? AP.previewObject(m.embed_json, { playback: p.playbackAllowed }) : undefined,
    },
  };
}

/** Een eigen verzonden note als AS2-item, zelfde vorm als de inbox-leg. */
function sentItem(n, { me, mine }) {
  return {
    id: `${n.id}#create`,
    type: 'Create',
    actor: me,
    published: n.published,
    // The leading mention anchor is addressing, not prose (the DM leg strips
    // it the same way); the Mention tags built from the full content stay.
    object: {
      ...n, content: AP.stripLeadingMentions(n.content),
      attributedTo: AP.actorObject(typeof n.attributedTo === 'string' ? n.attributedTo : me, mine),
    },
  };
}

// ── Gesprekken: eerst wie, dan pas wat (shaer-frontend-yso) ──────
//
// Twee lezingen naast de bestaande inbox-lezing, niet in de plaats ervan: de
// apps in het veld lezen die nog. /conversations geeft EEN rij per tegenpartij
// -- compleet van vorm, dus de avatarhemel kan niemand kwijtraken doordat een
// ander druk was -- en /messages geeft een gesprek met een cursor, zodat een
// 'load more' eerlijk kan verschijnen in plaats van dat de geschiedenis stil
// ophoudt.
//
// Beide lopen langs dezelfde poorten als de inbox-lezing (gatesFor) en
// dezelfde kaartvorm (messageItem/sentItem). Messages dicht sluit ook
// hier vreemden en vrienden, maar nooit het guardian-kanaal en nooit de boei.
function conversationItems(req, auth, refs) {
  const base = baseUrl(req);
  const P = gatesFor(auth.site);
  const me = AP.actorId(base, auth.site.slug);
  const ctx = { base, me, myHandle: ownHandle(base, auth.site.slug), p: P };
  const mine = AP.selfAuthor(base, auth.site);
  const guardianUris = (() => { try { return new Set(Guardianship.listGuardians(auth.site.slug).map((g) => g.other_uri)); } catch { return new Set(); } })();

  const incoming = new Map(AP.messageRowsByUri(auth.site.slug, refs.filter((r) => r.direction === 'in').map((r) => r.ref))
    .map((m) => [m.object_uri, m]));
  // PAREN, geen losse lijst: een kop levert niet altijd een item op (dichte
  // poort, ontbrekende rij), en dan zou de aanroeper op index koppelen en de
  // telling aan het verkeerde gesprek hangen. Stil, en pas te zien als iemand
  // een badge op de verkeerde naam ziet staan.
  const pairs = [];
  for (const r of refs) {
    if (r.direction === 'in') {
      const m = incoming.get(r.ref);
      if (!m) continue;
      if (!(P.messagesAllowed || m.help_request || guardianUris.has(m.actor_uri))) continue;
      pairs.push({ head: r, item: messageItem(m, ctx) });
    } else {
      const n = AP.getOutboxNote(base, r.ref);
      // Je eigen woorden blijven van jou: een dichte messages-poort verbergt
      // niet wat je zelf gezegd hebt.
      if (n) pairs.push({ head: r, item: sentItem(n, { me, mine }) });
    }
  }
  // WELK GESPREK, EN MET WIE (shaer-mbji). De client kon dat afleiden uit de
  // adressering van de note -- maar een binnenkomer draagt die niet mee in zijn
  // kaart, dus een bericht van Anna aan jou en Ben las als iets van Anna alleen.
  // De server weet het: de sleutel staat in de kop. Twee termen, zodat een
  // client die alleen de deelnemers wil niet een sleutel hoeft te ontleden.
  for (const { head, item } of pairs) {
    const obj = item && item.object;
    if (!obj || !head.other) continue;
    obj['shaer:conversation'] = head.other;
    obj['shaer:participants'] = ConversationKey.participantsOfKey(head.other);
  }
  // WAT JIJ ERMEE DEED (shaer-wc5y). Een bericht kan sinds de long-press in
  // Shaer een like krijgen, en de server onthield die ook -- maar deze lezing
  // zei het niet, dus was het hartje bij elke herlezing weer weg. Dezelfde
  // per-lezer-stand als op de tijdlijn, uit dezelfde tussentabel, in EEN query.
  const reacties = AP.getReactionsFor(auth.site.slug, pairs.map(({ item }) => item && item.object && item.object.id));
  for (const { item } of pairs) {
    const obj = item && item.object;
    if (obj && (reacties.get(obj.id) || {}).liked) obj['shaer:liked'] = true;
  }
  return pairs;
}

router.get('/ap/users/:slug/conversations', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const heads = AP.conversationHeads(auth.site.slug).filter(({ other }) => !papActorMuted(other));
  const pairs = conversationItems(req, auth, heads);
  const items = pairs.map((x) => x.item);
  // Ongelezen per gesprek (shaer-frontend-3tx): een COUNT, geen bijgehouden
  // getal. Hij hangt aan het NIEUWSTE kopje van elke persoon -- er kunnen er
  // twee zijn (zie conversationHeads) en het aantal hoort bij het gesprek, niet
  // bij een bericht.
  //
  // AS2 heeft geen term voor ongelezen; dit is per-lezer-interactiestatus,
  // dezelfde categorie als shaer:liked. Niet in totalItems persen: dat betekent
  // 'hoeveel er zijn' en niet 'hoeveel jij nog niet zag'.
  // De poorten van DEZE lezer, niet die van de inbox-handler: die leeft in een
  // andere functie en heette hier per ongeluk P.
  const poorten = gatesFor(auth.site);
  const ongelezen = AP.unreadPerConversation(auth.site.slug, {
    messagesAllowed: poorten.messagesAllowed,
    guardians: (() => { try { return new Set(Guardianship.listGuardians(auth.site.slug).map((g) => g.other_uri)); } catch { return new Set(); } })(),
  });
  const gezien = new Set();
  for (const { head, item } of pairs) {
    if (gezien.has(head.other)) continue;
    gezien.add(head.other);
    const u = ongelezen.get(head.other);
    if (!u) continue;
    item.object['shaer:unread'] = u.n;
    // Een zwaai is geen aantal maar een zetje van een guardian: eigen teken.
    if (u.wave) item.object['shaer:unreadWave'] = true;
  }
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    id: `${baseUrl(req)}/ap/users/${encodeURIComponent(auth.site.slug)}/conversations`,
    type: 'OrderedCollection',
    totalItems: items.length,
    orderedItems: items,
    'shaer:cursor': AP.feedCursor(auth.site.slug),
  }, 'private, no-store');
});

// ── Liked (AP §5.5, shaer-4wvb) ───────────────────────────────────
//
// Een plek om terug te zien wat je leuk vond, en het opnieuw te wegen of erop
// te antwoorden. Alleen voor de eigenaar. De items in dezelfde vorm als de
// inbox- en gesprekslezingen, zodat de app er geen tweede parser voor nodig
// heeft; een bericht zegt bij welk gesprek het hoort, want daar opent het.
// Wat deze server niet (meer) kent, staat er als kale link: AS2 staat dat toe,
// en de client haalt hem dan zelf -- geen netwerkronde per like in deze lezing.
router.get('/ap/users/:slug/liked', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const base = baseUrl(req);
  const slug = auth.site.slug;
  const P = gatesFor(auth.site);
  const me = AP.actorId(base, slug);
  const ctx = { base, me, myHandle: ownHandle(base, slug), p: P };
  const mine = AP.selfAuthor(base, auth.site);
  const guardianUris = (() => { try { return new Set(Guardianship.listGuardians(slug).map((g) => g.other_uri)); } catch { return new Set(); } })();
  const page = AP.likedPage(slug, { before: req.query.before, limit: req.query.limit });
  const uris = page.rows.map((r) => r.target_uri);
  const tl = new Map(AP.timelineRowsByIds(slug, uris).map((r) => [r.id, r]));
  const mn = new Map(AP.messageRowsByUri(slug, uris).map((r) => [r.object_uri, r]));
  const rp = new Map(AP.replyRowsByUri(slug, uris).map((r) => [r.object_uri, r]));
  const reacties = AP.getReactionsFor(slug, uris);
  const items = uris.map((uri) => {
    let item = null;
    if (tl.has(uri)) {
      item = timelineItem(tl.get(uri), { p: P, reactions: reacties });
    } else if (mn.has(uri)) {
      // Dezelfde poort als de gesprekslezingen: een dichte berichtenpoort
      // houdt vreemden buiten, ook hier.
      const m = mn.get(uri);
      if (P.messagesAllowed || m.help_request || guardianUris.has(m.actor_uri)) {
        item = messageItem(m, ctx);
        const gesprek = m.conv || m.actor_uri;
        item.object['shaer:conversation'] = gesprek;
        item.object['shaer:participants'] = ConversationKey.participantsOfKey(gesprek);
      }
    } else if (rp.has(uri)) {
      item = replyItem(rp.get(uri), ctx);
    } else {
      const n = AP.likedLocalNote(base, slug, uri);
      const door = n && (typeof n.attributedTo === 'string' ? n.attributedTo : me);
      if (n && door === me) item = sentItem(n, { me, mine });
      else if (n) item = { id: `${n.id}#create`, type: 'Create', actor: door, published: n.published, object: { ...n, content: AP.stripLeadingMentions(n.content) } };
    }
    if (!item) return uri;
    item.object['shaer:liked'] = true;
    return item;
  });
  const self = `${base}/ap/users/${encodeURIComponent(slug)}/liked`;
  const size = req.query.limit ? `&limit=${encodeURIComponent(String(req.query.limit))}` : '';
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    id: req.query.before ? `${self}?before=${encodeURIComponent(String(req.query.before))}${size}` : self,
    type: req.query.before ? 'OrderedCollectionPage' : 'OrderedCollection',
    partOf: req.query.before ? self : undefined,
    orderedItems: items,
    next: page.more ? `${self}?before=${page.oldest}${size}` : undefined,
  }, 'private, no-store');
});

// ── Wat anderen deden (shaer:notifications, shaer-1jgw) ───────────
//
// De Events-lade van Shaer. Alleen voor de eigenaar. Geen eigen soorten: elk item
// is de activiteit die het was -- een Like, een Announce, een Create van een
// antwoord, een Follow -- en een afgelopen poll is de Update van een gesloten
// Question, zoals Mastodon hem ook stuurt. De post waar het om gaat zit erin,
// zodat de app er meteen heen kan springen.
router.get('/ap/users/:slug/notifications', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const base = baseUrl(req);
  const slug = auth.site.slug;
  const P = gatesFor(auth.site);
  const me = AP.actorId(base, slug);
  const ctx = { base, me, myHandle: ownHandle(base, slug), p: P };
  const mine = AP.selfAuthor(base, auth.site);
  const self = `${me}/notifications`;
  const page = AP.notificationsPage(slug, me, { before: req.query.before, limit: req.query.limit });
  const ids = (...poten) => page.rows.filter((r) => poten.includes(r.leg)).map((r) => r.rid);
  const reacties = new Map(AP.interactionRowsByIds(ids('like', 'announce', 'reply')).map((r) => [r.id, r]));
  const volgers = AP.followerUrisByIds(ids('follow'));
  const gestemd = new Map(AP.timelineRowsByIds(slug, ids('voted')).map((r) => [r.id, r]));
  const mijnReacties = AP.getReactionsFor(slug, ids('voted'));
  // Tien likes op dezelfde post bouwen hem maar één keer.
  const posts = new Map();
  const eigenPost = (id) => {
    if (!posts.has(id)) {
      const n = AP.likedLocalNote(base, slug, AP.noteId(base, id));
      posts.set(id, n ? sentItem(n, { me, mine }).object : null);
    }
    return posts.get(id);
  };
  const wie = (uri, r) => {
    let emojis; try { emojis = r && r.actor_emoji_json ? JSON.parse(r.actor_emoji_json) : undefined; } catch { /* naam zonder plaatjes */ }
    const info = r && (r.actor_name || r.actor_icon)
      ? { name: r.actor_name || undefined, handle: r.actor_handle || undefined, icon: r.actor_icon || undefined, url: r.actor_url || undefined, emojis }
      : AP.actorDisplay(slug, uri);
    return AP.actorObject(uri, P.gateAuthor(info));
  };
  const items = page.rows.map((ref) => {
    const kop = { id: `${self}#${encodeURIComponent(ref.ref)}`, published: ref.stamp };
    if (ref.leg === 'follow') {
      const uri = volgers.get(ref.rid);
      return uri ? { ...kop, type: 'Follow', actor: wie(uri), object: me } : null;
    }
    if (ref.leg === 'poll') {
      const object = eigenPost(ref.rid);
      return object ? { ...kop, type: 'Update', actor: me, object } : null;
    }
    if (ref.leg === 'voted') {
      const t = gestemd.get(ref.rid);
      const uitslag = t && AP.pollQuestion(t.poll_json);
      if (!uitslag) return null;
      const { object } = timelineItem(t, { p: P, reactions: mijnReacties });
      return { ...kop, type: 'Update', actor: object.attributedTo, object: { ...object, ...uitslag } };
    }
    const r = reacties.get(ref.rid);
    if (!r) return null;
    if (r.kind === 'reply') return { ...kop, type: 'Create', actor: wie(r.actor_uri, r), object: replyItem(r, ctx).object };
    const object = eigenPost(r.post_id);
    return object ? { ...kop, type: r.kind === 'like' ? 'Like' : 'Announce', actor: wie(r.actor_uri, r), object } : null;
  }).filter(Boolean);
  const size = req.query.limit ? `&limit=${encodeURIComponent(String(req.query.limit))}` : '';
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    id: req.query.before ? `${self}?before=${encodeURIComponent(String(req.query.before))}${size}` : self,
    type: req.query.before ? 'OrderedCollectionPage' : 'OrderedCollection',
    partOf: req.query.before ? self : undefined,
    orderedItems: items,
    next: page.more ? `${self}?before=${encodeURIComponent(page.oldest)}${size}` : undefined,
  }, 'private, no-store');
});

router.get('/ap/users/:slug/messages', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  // EÉN OF MEER `with` (shaer-mbji). Eén is het gesprek met die persoon, zoals
  // altijd; meer is de zachte groep van precies die mensen. De sleutel komt
  // uit dezelfde functie als bij het schrijven, dus {Anna, Ben} en {Ben, Anna}
  // vragen hetzelfde gesprek op.
  const withs = [].concat(req.query.with || []).map(String);
  if (!withs.length || !withs.every((u) => /^https?:\/\//i.test(u))) {
    return res.status(400).json({ error: 'with must be one or more actor URIs' });
  }
  const other = ConversationKey.conversationKey(withs);
  if (!other) return res.status(400).json({ error: 'with must be one or more actor URIs' });
  if (papActorMuted(other)) return res.set('Cache-Control', 'no-store').sendStatus(404);
  const page = AP.conversationHistory(auth.site.slug, other, {
    before: req.query.before ? String(req.query.before) : null,
    limit: req.query.limit,
  });
  const items = conversationItems(req, auth, page.rows).map((x) => x.item);
  // De paginagrootte reist mee in next: vroeg je om 30, dan hoort de volgende
  // pagina er ook 30 te zijn. Zonder dit wordt hij stilletjes de standaard, en
  // dan klopt het ritme van een 'load more' niet meer met wat de gebruiker ziet.
  const size = req.query.limit ? `&limit=${encodeURIComponent(String(req.query.limit))}` : '';
  // Elke deelnemer een eigen `with`, zodat de next-link hetzelfde gesprek
  // opvraagt. De sleutel zelf er kaal in zetten zou bij een groep een spatie in
  // de URL leggen, en wie die als één adres leest vraagt iets anders op.
  const withQuery = ConversationKey.participantsOfKey(other).map((u) => `with=${encodeURIComponent(u)}`).join('&');
  const self = `${baseUrl(req)}/ap/users/${encodeURIComponent(auth.site.slug)}/messages?${withQuery}`;
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    id: req.query.before ? `${self}${size}&before=${encodeURIComponent(String(req.query.before))}` : `${self}${size}`,
    type: 'OrderedCollectionPage',
    partOf: self,
    orderedItems: items,
    // De volgende pagina is de standaardvorm van 'er is meer' (AS2). Ontbreekt
    // hij, dan is het gesprek op -- en dat mag de client weten zonder gokken,
    // want anders kan een 'load more' niet eerlijk verschijnen.
    next: page.more && page.oldest ? `${self}${size}&before=${encodeURIComponent(page.oldest)}` : undefined,
  }, 'private, no-store');
});

// De bel (/inbox/wait) is weg (shaer-pq4, 10-8). Hij deed hetzelfde als de
// WACHTENDE inbox-lezing hierboven, maar in twee rondjes in plaats van een:
// eerst 'er is nieuws', dan alsnog de lezing. Die lezing kan het zelf, en
// sinds ?changes=1 stuurt hij alleen nog het verschil.
//
// AP.onNews blijft bestaan: de Guardian-PWA hangt er ook aan.

// The server blocklist is the source of truth for Shaer's "in Orbit":
// clients read it here instead of keeping their own state. Actor-kind
// blocks only (domain blocks are instance policy, not an Orbit member).
//
// FEP-1580 zet deze deur één spleet verder open: de bronkant MOET de blokkades
// beschikbaar maken voor de instantie waar je NAARTOE verhuist, zodat je
// zichtbaarheidsvoorkeuren meeverhuizen. De doelkant haalt ze als eerste op,
// want ze bepalen wat de rest te zien krijgt. Geen nieuwe collectie: deze
// bestond al en staat al op de actor, alleen de toegang verbreedt.
router.get('/ap/users/:slug/blocked', async (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  let slug = (auth && auth.site.slug === req.params.slug) ? auth.site.slug : null;
  if (!slug && req.headers['signature']) {
    const verified = await AP.verifyRequest(req).catch(() => null);
    if (verified && verified.id && AP.isMoveTarget(req.params.slug, verified.id)) slug = req.params.slug;
  }
  if (!slug) return res.status(403).end();
  const base = baseUrl(req);
  const items = AP.listBlocks(slug)
    .filter((b) => b.kind === 'actor')
    .map((b) => b.target);
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    id: `${base}/ap/users/${slug}/blocked`,
    type: 'OrderedCollection',
    totalItems: items.length,
    orderedItems: items,
  }, 'private, no-store');
});

// ── Eigen volgverzoeken (alleen voor de eigenaar) ──────────
router.get('/ap/users/:slug/follow-requests', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug || auth.site.owner_id !== auth.user.id) return res.sendStatus(403);
  const actor = AP.actorId(baseUrl(req), auth.site.slug);
  const items = listOwnerFollowRequests(auth.site.slug).map((request) => ({
    id: request.id, type: 'Follow', actor: request.follower_uri, object: actor,
    'shaer:followerName': request.follower_name || undefined,
    'shaer:followerHandle': request.follower_handle || undefined,
    'shaer:followerIcon': request.follower_icon || undefined,
  }));
  AP.sendAP(res, AP.pagedCollection(`${actor}/follow-requests`, items, { page: paginaNr(req) }), 'private, no-store');
});

router.get('/ap/users/:slug/sent-follow-requests', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug || auth.site.owner_id !== auth.user.id) return res.sendStatus(403);
  const actor = AP.actorId(baseUrl(req), auth.site.slug);
  const items = listSentFollowRequests(auth.site.slug).map((request) => ({
    id: request.follow_id, type: 'Follow', actor, object: request.actor_uri,
    'shaer:targetName': request.name || undefined,
    'shaer:targetHandle': request.handle || undefined,
    'shaer:targetIcon': request.icon || undefined,
    // Wanneer het ging en of het aankwam (shaer-d8aa). Staat dit er, dan kan de app
    // het ook opnieuw versturen; een oudere Klonkt noemt het niet.
    published: AP.isoStamp(typeof request.sent_at === 'number' ? new Date(request.sent_at).toISOString() : request.sent_at),
    'shaer:delivery': followDelivery(request),
  }));
  AP.sendAP(res, AP.pagedCollection(`${actor}/sent-follow-requests`, items, { page: paginaNr(req) }), 'private, no-store');
});

// ── Guardian queues (owner only, FEP-633c, shaer:queues) ──────────
// The dashboard collections the Shaer clients read: pending adoption offers,
// gated follows (empty in Klonkt for now) and the guardian's wards. Same
// contract as the Shaer test daemon.
function queueRoute(name, build) {
  router.get(`/ap/users/:slug/queues/${name}`, (req, res) => {
    const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
    if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
    const base = baseUrl(req);
    const me = `${base}/ap/users/${auth.site.slug}`;
    // 304 als er niets veranderde (Barts punt, 9-8). Zonder dit haalde een app
    // bij elke actie de hele lijst opnieuw op -- een hulpvraag afvinken vroeg de
    // honderd wards inclusief poorten terug.
    AP.sendMaybe304(req, res, { '@context': AP.AP_CONTEXT, ...build(`${me}/queues/${name}`, auth.site.slug, me) });
  });
}
queueRoute('offers', (id, slug, me) => Guardianship.offersCollection(id, slug, me));
queueRoute('follows', (id, slug, me) => Guardianship.followsCollection(id, slug, me));
// §5.3 turned around (shaer-p729): what this ward has asked to follow, still
// waiting on its guardians. Owner-only like the rest — who a child wants to
// follow is nobody else's business.
queueRoute('outgoing-follows', (id, slug, me) => Guardianship.outgoingFollowsCollection(id, slug, me));
queueRoute('wards', (id, slug, me) => Guardianship.wardsCollection(id, slug, me));
// Availability (FEP-633c 3.6.1) is never public: the ward reads its
// guardians' real states here and nowhere else.
queueRoute('guardians', (id, slug) => Guardianship.guardiansCollection(id, slug));

// ── Het logboek (FEP-633c §4.2, shaer:log) ────────────────────────────
// NAAST de wachtrijen en niet erin: alles onder shaer:queues wacht op een
// antwoord, dit is wat er al besloten is. Eigen pad, dezelfde eigenaar-only
// bearer. Het bestaat omdat een weigering anders alleen te merken viel doordat
// er iets uit een lijst verdween, en "het is weg" is geen reden.
router.get('/ap/users/:slug/log', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const me = `${baseUrl(req)}/ap/users/${auth.site.slug}`;
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    ...Guardianship.logCollection(`${me}/log`, auth.site.slug, (s) => AP.listGuardianEvents(s, 50)),
  }, 'private, no-store');
});
// De hulpvragen MET hun staat (5.2.1, shaer-lgo). De apps lazen ze uit de feed
// en wisten dus niet of er al iemand op af was -- daarom bleef een afgehandeld
// verzoek daar staan (Barts melding, 8-8).
queueRoute('help', (id, slug) => Guardianship.helpCollection(id, slug));

// ── Inbox read (owner only, AP C2S) ───────────────────────────────
// GET on the inbox is part of ActivityPub C2S: the account owner (a bearer
// scoped to this site) reads recent inbound posts (the timeline: accounts
// they follow) as Create(Note) items, so an app (Shaer) can build a unified
// feed. Anyone else gets 403; the inbox stays write-only for the public.
router.get('/ap/users/:slug/inbox', async (req, res, next) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const base = baseUrl(req);
  // Wachten is een UITBREIDING van deze lezing, geen tweede endpoint (shaer-n05).
  // Geef `since` (de shaer:cursor van je vorige antwoord) en `wait` mee, en het
  // antwoord blijft hangen tot er iets is of de tijd om is. Zonder die twee
  // gedraagt de route zich exact zoals altijd.
  //
  // Bewust hetzelfde antwoord in plaats van een "er is nieuws"-seintje: dan
  // hoeft er niets nieuws geparsed te worden, is er geen tweede beschrijving van
  // de kaartvorm die uit de pas kan lopen, en scheelt het de client een tweede
  // ronde.
  const wachtS = Math.min(Math.max(parseInt(req.query.wait, 10) || 0, 0), 50);
  if (papEnabled() && auth.user.pap_status === 'pending') {
    const gates = gatesFor(auth.site);
    try {
      const caps = capabilitiesOf(gates, (col) => Guardianship.wardGateAllowed(auth.site[col], gates.isWard));
      const result = await starterFeed(req, res, base, auth, gates, caps, wachtS);
      if (result !== 'approved') return;
    } catch (error) { return next(error); }
  }
  const fromStarter = papEnabled() && starterCursor(req.query.since);
  if (!fromStarter && req.query.since && wachtS > 0) {
    const afbreken = new AbortController();
    res.on('close', () => afbreken.abort());   // client hing op: niet doorgaan met wachten
    const uit = await AP.waitForFeedChange(auth.site.slug, {
      since: String(req.query.since), waitMs: wachtS * 1000, signal: afbreken.signal,
    });
    if (res.writableEnded || afbreken.signal.aborted) return undefined;
    if (!OAuth.inspectBearer(req.headers.authorization)) return invalidBearer(res);
    if (papSiteSuspended(auth.site.slug)) return res.set('Cache-Control', 'no-store').status(403).json({ error: 'account_suspended' });
    // Niets veranderd? Dan een LEEG antwoord (Barts punt): de hele collectie
    // terugsturen terwijl er niets gebeurd is, is elke 25 seconden een tijdlijn
    // over de mobiele verbinding voor niets. Met 304 kost stilte niets en kost
    // nieuws nog steeds maar één rondje -- beter dan een apart seintje-endpoint,
    // dat voor nieuws twee rondjes nodig heeft.
    //
    // De '0'-uitzondering is geen franje. Ontbreekt ap_feed_state (een instance
    // die de migratie nog niet draaide), dan geeft feedCursor altijd '0' terug,
    // en zou een client hier eeuwig 304 krijgen en nooit meer inhoud zien. Bij
    // een lege merksteen sturen we dus gewoon de collectie.
    if (!uit.changed && uit.cursor !== '0') {
      res.set('Vary', 'Authorization');
      return res.status(304).end();
    }
  }
  // Gated feature (FEP-633c): may this account see EXTERNAL embeds? A ward's
  // world outside the fediverse is the guardians' call. The gate is applied
  // here, at serialisation: a blocked embed is never sent, because an embed the
  // client merely hides has still been delivered to the device.
  // De poorten van deze lezer (gatesFor): een plek waar ze berekend worden,
  // zodat de gesprekslezingen dezelfde stand eerbiedigen en niet hun eigen
  // kopie krijgen die kan gaan afwijken.
  const P = gatesFor(auth.site);
  const {
    embedsAllowed, playbackAllowed, imagesAllowed, musicAllowed, videoAllowed, quotesAllowed,
    emojiAllowed, messagesAllowed, composeAllowed, repliesAllowed, threadsAllowed,
    followingAllowed, gateAuthor,
  } = P;
  // De rechten-lijst hieronder vraagt er nog een paar rechtstreeks op.
  const gate = (col) => Guardianship.wardGateAllowed(auth.site[col], P.isWard);
  // ── Standaardvormen naast het dialect (shaer-nmw) ────────────────
  //
  // Een lezer die AS2 kent heeft nu genoeg aan attributedTo (ingesloten
  // actor), quote (FEP-044f als object), preview (AS2 core) en de
  // Announce-wrapper. De shaer:-velden blijven er nog naast staan voor apps
  // in het veld; die gaan eruit als de clients om zijn.
  // Wie ik ben en wie mijn guardians zijn: allebei de lezingen hieronder
  // hebben ze nodig, dus een keer, hierboven.
  const me = AP.actorId(base, auth.site.slug);
  const myHandle = AP.deriveHandle(me);   // een naam, of de kale URI -- nooit een halve
  const guardianUris = (() => { try { return new Set(Guardianship.listGuardians(auth.site.slug).map((g) => g.other_uri)); } catch { return new Set(); } })();
  // ── Alleen het VERSCHIL, als de client daarom vraagt (shaer-pq4) ──
  //
  // De wachtende lezing zei tot nu toe alleen DAT er iets veranderde, waarna de
  // client alles opnieuw las: vier legs van zestig met al hun media-, quote- en
  // embed-JSON, voor een enkel nieuw bericht. ap_feed_state houdt per object al
  // bij wat er wanneer veranderde, dus het verschil lag er klaar en werd alleen
  // nooit uitgedeeld (feedChangesSince had geen enkele aanroeper).
  //
  // OPT-IN met ?changes=1, en dat is geen franje: een app in het veld stuurt
  // `since` al mee en vervangt haar hele feed door wat er terugkomt. Zou
  // `since` opeens een verschil betekenen, dan wist die app zichzelf leeg.
  //
  // Het antwoord is een OrderedCollectionPage met partOf, want dat is wat het
  // IS -- een deel, geen collectie. Een generieke lezer ziet dat verschil ook.
  if (!fromStarter && req.query.changes && req.query.since && !papFeedVisibilityChanged(auth.site.slug, req.query.since)) {
    const veranderd = AP.feedChangesSince(auth.site.slug, String(req.query.since));
    const levend = veranderd.filter((c) => c.kind !== 'deleted').map((c) => c.object_uri);
    const tl = new Map(AP.timelineRowsByIds(auth.site.slug, levend).map((r) => [r.id, r]));
    const mn = new Map(AP.messageRowsByUri(auth.site.slug, levend.filter((u) => !tl.has(u))).map((r) => [r.object_uri, r]));
    const rp = new Map(AP.replyRowsByUri(auth.site.slug, levend.filter((u) => !tl.has(u) && !mn.has(u))).map((r) => [r.object_uri, r]));
    const reacties = AP.getReactionsFor(auth.site.slug, [...tl.keys()]);
    const ctx = { base, me, myHandle, p: P };
    const items = [];
    for (const c of veranderd) {
      if (c.kind === 'deleted') {
        // Een verwijdering reisde tot nu toe als AFWEZIGHEID mee: de volledige
        // lezing bevatte hem simpelweg niet meer. Die volledigheid is precies
        // wat hier wegvalt, dus zonder grafsteen zou een weggehaalde post voor
        // altijd in de app blijven staan -- en dat faalt stil. AS2 heeft er een
        // vorm voor, en de rij lag er al.
        items.push({ type: 'Delete', actor: me, object: { id: c.object_uri, type: 'Tombstone' } });
        continue;
      }
      const t = tl.get(c.object_uri);
      if (t) { items.push(timelineItem(t, { p: P, reactions: reacties })); continue; }
      const m = mn.get(c.object_uri);
      if (m) {
        if (messagesAllowed || m.help_request || guardianUris.has(m.actor_uri)) items.push(messageItem(m, ctx));
        continue;
      }
      const r = rp.get(c.object_uri);
      if (r) { items.push(replyItem(r, ctx)); continue; }
      const n = AP.getOutboxNote(base, c.object_uri);
      if (n) items.push(sentItem(n, { me, mine: AP.selfAuthor(base, auth.site) }));
    }
    return AP.sendAP(res, {
      '@context': AP.AP_CONTEXT,
      id: `${base}/ap/users/${encodeURIComponent(auth.site.slug)}/inbox?changes=1&since=${encodeURIComponent(String(req.query.since))}`,
      type: 'OrderedCollectionPage',
      partOf: `${base}/ap/users/${auth.site.slug}/inbox`,
      orderedItems: items,
      // De rechten gaan MEE. Zonder dit valt de client terug op zijn standaard,
      // en die standaard is 'alles mag' -- dan zet een gesloten poort zichzelf
      // stil open bij elke verschil-lezing. Dezelfde reden waarom een 304 de
      // caps met rust laat.
      'shaer:capabilities': capabilitiesOf(P, gate),
      'shaer:cursor': AP.feedCursor(auth.site.slug),
    }, 'private, no-store');
  }
  // ── Ouder dan wat je hebt (shaer-ewrt) ──────────────────────────
  //
  // De volle lezing hieronder is vier poten van de nieuwste zestig, en wat
  // daaronder lag was nergens te vragen: een 'load more' had geen adres. Dit is
  // dat adres, met een samengestelde cursor zoals bij /messages, en het antwoord
  // is een OrderedCollectionPage met partOf -- een deel, en dat zegt het ook.
  //
  // De pagina's volgen elkaar via `next`; de client bouwt er geen na.
  const inboxId = `${base}/ap/users/${auth.site.slug}/inbox`;
  const size = req.query.limit ? `&limit=${encodeURIComponent(String(req.query.limit))}` : '';
  const ouderLink = (pagina) => (pagina.more && pagina.oldest
    ? `${inboxId}?before=${encodeURIComponent(pagina.oldest)}${size}` : undefined);
  // ?random=1 is dezelfde pagina, maar vanaf een willekeurige plek in je
  // geschiedenis: met inbox-zero aan is 'ouder' alles wat je al doorgenomen
  // hebt, en dan is een greep eruit zinniger dan een rij ervan. De pagina
  // noemt zichzelf naar waar hij werkelijk begint, en `next` loopt vanaf daar
  // gewoon door naar beneden.
  if (req.query.before || req.query.random) {
    const pagina = req.query.random
      ? AP.inboxRandomPage(auth.site.slug, { limit: req.query.limit })
      : AP.inboxPage(auth.site.slug, { before: String(req.query.before), limit: req.query.limit });
    const vanaf = req.query.random ? pagina.start : String(req.query.before);
    const ids = (leg) => pagina.rows.filter((r) => r.leg === leg).map((r) => r.ref);
    const tl = new Map(AP.timelineRowsByIds(auth.site.slug, ids('timeline')).map((r) => [r.id, r]));
    const mn = new Map(AP.messageRowsByUri(auth.site.slug, ids('message')).map((r) => [r.object_uri, r]));
    const rp = new Map(AP.replyRowsByUri(auth.site.slug, ids('reply')).map((r) => [r.object_uri, r]));
    const reacties = AP.getReactionsFor(auth.site.slug, [...tl.keys()]);
    const ctx = { base, me, myHandle, p: P };
    const mine = AP.selfAuthor(base, auth.site);
    const items = [];
    for (const r of pagina.rows) {
      if (r.leg === 'timeline') {
        const t = tl.get(r.ref);
        if (t) items.push(timelineItem(t, { p: P, reactions: reacties }));
      } else if (r.leg === 'message') {
        // Dezelfde poort als de volle lezing: een dichte berichtenpoort houdt
        // vreemden buiten, nooit de hulpvraag en nooit de guardians.
        const m = mn.get(r.ref);
        if (m && (messagesAllowed || m.help_request || guardianUris.has(m.actor_uri))) items.push(messageItem(m, ctx));
      } else if (r.leg === 'reply') {
        const m = rp.get(r.ref);
        if (m) items.push(replyItem(m, ctx));
      } else {
        const n = AP.getOutboxNote(base, r.ref);
        if (n) items.push(sentItem(n, { me, mine }));
      }
    }
    return AP.sendAP(res, {
      '@context': AP.AP_CONTEXT,
      id: vanaf ? `${inboxId}?before=${encodeURIComponent(vanaf)}${size}` : `${inboxId}?random=1${size}`,
      type: 'OrderedCollectionPage',
      partOf: inboxId,
      orderedItems: items,
      // Ontbreekt next, dan is de inbox op. De client hoort dat te weten zonder
      // te gokken, anders kan zijn knop niet eerlijk verdwijnen.
      next: ouderLink(pagina),
    }, 'private, no-store');
  }
  const rows = AP.getTimeline(auth.site.slug, 60);
  // Eén query voor de hele pagina (shaer-9e9 fase 2): shaer:liked komt uit de
  // tussentabel, de bron van waarheid, en niet meer uit de afgeleide kolom op
  // ap_timeline. Per rij vragen zou hier een N+1 opleveren.
  const reacties = AP.getReactionsFor(auth.site.slug, rows.map((t) => t.id));
  const posts = rows.map((t) => timelineItem(t, { p: P, reactions: reacties }));
  // The direct notes addressed to this account: a plain DM, a guardian's wave
  // (§5), a ward's 🛟 help request (§5.2.1). Those are messages, not posts, so
  // they are not in the timeline; without them the app's Berichten shows only
  // what you said yourself. Same shape as a post, so one parser handles both.
  // Messages dicht (shaer-3ow) sluit vreemden en vrienden, maar NOOIT het
  // guardian-kanaal: de zwaai en het gesprek na een hulpvraag zijn precies
  // het kanaal dat het kind veilig houdt, en een poort die dat afsnijdt
  // beschermt niemand. De hulpvraag zelf gaat aan de innamekant al altijd voor.
  const messageCtx = { base, me, myHandle, p: P };
  const messages = AP.getDirectMessages(auth.site.slug, 60)
    .filter((m) => messagesAllowed || m.help_request || guardianUris.has(m.actor_uri))
    .map((m) => messageItem(m, messageCtx));
  // Inbound REPLIES on your own posts: stored as interactions (the web's
  // comment machinery), never as mentions, so this read missed them and a
  // friend's reply arrived everywhere except in your app (Robins melding,
  // 30-7). Same shape as the other legs; media/quotes ride the stored JSON.
  const replies = AP.getReplyMessages(auth.site.slug, 60).map((m) => replyItem(m, messageCtx));
  // Your OWN sent notes (replies and direct messages, ap_outbox): without
  // them a reply existed everywhere except in your own app, Messages showed
  // half a conversation, and a retry ran into the duplicate guard (Robins
  // melding, 30-7). Served like the other legs: same shape, one parser.
  const mine = AP.selfAuthor(base, auth.site);
  const sent = AP.getSentNotes(base, auth.site, 60).map((n) => ({
    id: `${n.id}#create`,
    type: 'Create',
    actor: me,
    published: n.published,
    // The leading mention anchor is addressing, not prose (the DM leg strips
    // it the same way); the Mention tags built from the full content stay.
    object: {
      ...n, content: AP.stripLeadingMentions(n.content),
      attributedTo: AP.actorObject(typeof n.attributedTo === 'string' ? n.attributedTo : me, mine),
    },
  }));
  // Newest first over all legs, so the app can keep treating this as one feed.
  const items = [...posts, ...messages, ...replies, ...sent].sort((a, b) => String(b.published || '').localeCompare(String(a.published || '')));
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    id: `${base}/ap/users/${auth.site.slug}/inbox`,
    type: 'OrderedCollection',
    // What this account may do with what is in here (FEP-633c 5.6). Owner-only
    // by construction, and never on the public actor document: it says
    // something about a child, and only the child and its guardians need it.
    'shaer:capabilities': capabilitiesOf(P, gate),
    // Het merk van wat hierin zit. Geef hem terug als `since` om op het
    // volgende te wachten. NA het samenstellen bepaald, zodat hij precies dekt
    // wat je in handen hebt en niet iets dat er ondertussen bij kwam.
    'shaer:cursor': AP.feedCursor(auth.site.slug),
    totalItems: items.length,
    orderedItems: items,
    // Waar het oudere begint (shaer-ewrt). Een `next` op de wortel en geen
    // `first`, en dat is een afweging: de items hierboven ZIJN de eerste
    // pagina, en een `first` ernaast laat een lezer die de paginaweg voorrang
    // geeft -- de onze, op iOS en op Android -- bij elke verversing de hele
    // inbox opnieuw in pagina's binnenhalen. `next` volgt niemand vanzelf; hij
    // is er voor wie erom vraagt.
    //
    // De cursor komt uit dezelfde unie als de pagina's, over de nieuwste zestig
    // van alle poten samen. Die zitten hier allemaal tussen, dus de volgende
    // pagina sluit aan zonder gat; wat de wortel per poot dieper had komt daar
    // hooguit nog een keer langs.
    next: ouderLink(AP.inboxPage(auth.site.slug, { limit: req.query.limit || 60 })),
  });
  return undefined;
});

// ── uploadMedia (owner only, AP C2S) ──────────────────────────────
// The actor advertises endpoints.uploadMedia; this implements it. A bearer
// scoped to this site uploads one image/audio/video (multipart field "file",
// AP convention) into the same store the reply editor uses, and gets back
// { url, mediaType, name } to attach on a note (e.g. the help-buoy capture).
const AP_MEDIA_DIR = mediaDir('REPLY_MEDIA_PATH', 'reply-media');
fs.mkdirSync(AP_MEDIA_DIR, { recursive: true });
const AP_MEDIA_EXT = new Set(['.jpg', '.jpeg', '.png', '.webp', '.gif', '.mp3', '.m4a', '.ogg', '.opus', '.flac', '.wav', '.mp4', '.webm', '.mov']);

// Wat een bijlage mag wegen, PER SOORT (Barts 600 MB, 22-9).
//
// Eén plafond voor alles kan hier niet meer. 32 MB was voor een foto en een
// spraakmemo royaal en voor bewegend beeld niets: een half uur 720p op een
// bitrate die op een scherm goed oogt (~1,5 Mbit/s) is ruim 350 MB, dus het
// plafond moet daar overheen. Datzelfde getal voor een JPEG laten gelden zou
// een half-gigabyte-foto toelaten, en dat is geen limiet meer.
//
// Multer kent de soort nog NIET als het zijn limiet zet -- fileFilter draait
// op de naam, niet op de inhoud -- dus daar staat het hoogste getal en de
// soort-controle volgt in de handler, zodra req.file.mimetype er is.
const MAX_VIDEO_BYTES = 600 * 1024 * 1024;
const MAX_AUDIO_BYTES = 64 * 1024 * 1024;
const MAX_PICTURE_BYTES = 16 * 1024 * 1024;
const maxBytesFor = (mime) => (mime.startsWith('video/') ? MAX_VIDEO_BYTES
  : mime.startsWith('audio/') ? MAX_AUDIO_BYTES : MAX_PICTURE_BYTES);

const apMediaUpload = multer({
  storage: multer.diskStorage({
    destination: (req, file, cb) => cb(null, AP_MEDIA_DIR),
    filename: (req, file, cb) => cb(null, `${randomUUID()}${path.extname(file.originalname || '').toLowerCase()}`),
  }),
  limits: { fileSize: MAX_VIDEO_BYTES },
  fileFilter: (req, file, cb) => {
    const ext = path.extname(file.originalname || '').toLowerCase();
    if (!AP_MEDIA_EXT.has(ext)) return cb(new Error('Media must be an image, audio or video file'));
    cb(null, true);
  },
});
// ── Identiteitsbewijzen (FEP-c390, shaer-jpxj) ────────────────────
//
// De eigenaar biedt een verklaring aan die met een sleutel van ELDERS is
// ondertekend: "did:key:... is ook deze actor". Deze server ondertekent niets;
// hij controleert (IdentityProof.checkStatement) en publiceert onder
// `attachment` op de actor, waar iedereen hem zelf kan nalopen.
//
// Eén per did:key: een nieuwe verklaring met dezelfde sleutel vervangt de
// vorige, want een verhuizing of een vernieuwde datum is dezelfde bewering.
// Een handvol is genoeg; meer is geen identiteit meer maar een verzameling.
const MAX_IDENTITY_PROOFS = 3;
function readProofs(site) {
  try { const a = JSON.parse(site.identity_proofs || '[]'); return Array.isArray(a) ? a : []; } catch { return []; }
}
function writeProofs(site, list, { announce = true } = {}) {
  db.prepare('UPDATE sites SET identity_proofs = ? WHERE id = ?').run(list.length ? JSON.stringify(list) : null, site.id);
  // De volgers horen dat de actor veranderde; anders blijft hun kopie de oude.
  // Behalve als alleen het bewijs van een sleutel die er al stond vernieuwd
  // is: Playtime koppelt bij elke aanmelding opnieuw, en dan zou elke
  // aanmelding een Update naar alle volgers sturen voor dezelfde bewering.
  if (!announce) return;
  const vers = db.prepare('SELECT * FROM sites WHERE id = ?').get(site.id);
  if (vers) AP.deliverActorUpdate(vers).catch((e) => console.warn('[c390] actor-update:', e && e.message));
}
// Wie koppelde deze sleutel? Een write:door-token komt alleen aan zijn eigen.
const proofClient = (slug, subject) => {
  const r = db.prepare('SELECT client_id FROM identity_proof_clients WHERE slug = ? AND subject = ?').get(slug, subject);
  return r ? r.client_id : null;
};
const vollePen = (auth) => OAuth.grantsOf(auth.scope).has('write');
router.post('/ap/users/:slug/identityProofs', express.json({ limit: '16kb', type: ['application/json', 'application/activity+json', 'application/ld+json'] }), (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const base = baseUrl(req);
  const me = AP.actorId(base, auth.site.slug);
  const stmt = req.body;
  const uitslag = IdentityProof.checkStatement(stmt, me);
  if (!uitslag.ok) return res.status(422).json({ error: uitslag.error });
  const site = db.prepare('SELECT * FROM sites WHERE id = ?').get(auth.site.id);
  const alles = readProofs(site);
  const stondEr = alles.some((b) => b && b.subject === uitslag.subject);
  // write:door vernieuwt zijn eigen sleutel, en koppelt nieuwe; die van een
  // andere client (de papieren sleutel uit Shaer) laat hij met rust.
  if (!vollePen(auth) && stondEr && proofClient(auth.site.slug, uitslag.subject) !== auth.client_id) {
    return OAuth.clientNotAuthorized(res, { clientId: auth.client_id, need: 'write' });
  }
  const rest = alles.filter((b) => b && b.subject !== uitslag.subject);
  if (rest.length >= MAX_IDENTITY_PROOFS) return res.status(409).json({ error: 'too_many_identity_proofs', max: MAX_IDENTITY_PROOFS });
  writeProofs(site, [...rest, stmt], { announce: !stondEr });
  db.prepare('INSERT OR IGNORE INTO identity_proof_clients (slug, subject, client_id) VALUES (?,?,?)').run(auth.site.slug, uitslag.subject, auth.client_id);
  res.status(201).json({ subject: uitslag.subject, alsoKnownAs: me });
});
router.delete('/ap/users/:slug/identityProofs', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const subject = String(req.query.subject || '');
  if (!IdentityProof.publicKeyFromDidKey(subject)) return res.status(400).json({ error: 'subject must be an Ed25519 did:key' });
  const site = db.prepare('SELECT * FROM sites WHERE id = ?').get(auth.site.id);
  const voor = readProofs(site);
  const na = voor.filter((b) => b && b.subject !== subject);
  if (na.length === voor.length) return res.status(404).json({ error: 'no_such_identity_proof' });
  if (!vollePen(auth) && proofClient(auth.site.slug, subject) !== auth.client_id) {
    return OAuth.clientNotAuthorized(res, { clientId: auth.client_id, need: 'write' });
  }
  writeProofs(site, na);
  db.prepare('DELETE FROM identity_proof_clients WHERE slug = ? AND subject = ?').run(auth.site.slug, subject);
  res.status(204).end();
});

// ── De deur van Playtime (shaer-ivi4) ────────────────────────────────
//
// GET is openbaar zolang hij open staat (Bart, 15-11: geen lezerscontrole, geen
// authorized fetch), en nooit uit een cache: het adres verandert met het
// netwerk. PUT en DELETE alleen met een token van de eigenaar dat write:door
// heeft -- c2s heeft dat ook, een write:door-token heeft verder niets.
router.get('/ap/users/:slug/door', (req, res) => {
  res.set('Cache-Control', 'no-store');
  const d = Door.get(req.params.slug);
  if (!d) return res.status(404).json({ error: 'door_closed' });
  res.type('application/activity+json').send(d.body);
});
router.put('/ap/users/:slug/door', express.json({ limit: '16kb', type: ['application/json', 'application/activity+json', 'application/ld+json'] }), (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, 'write:door');
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const mag = Door.allowWrite(auth.site.slug);
  if (!mag.ok) { res.set('Retry-After', String(mag.retryAfter)); return res.status(429).json({ error: 'too_many_door_writes', max_per_hour: Door.DOOR_WRITES_PER_HOUR }); }
  const base = baseUrl(req);
  const url = Door.doorUrl(base, auth.site.slug);
  const site = db.prepare('SELECT * FROM sites WHERE id = ?').get(auth.site.id);
  const uitslag = Door.checkDoor(req.body, { url, actor: AP.actorId(base, auth.site.slug), keys: Door.linkedKeys(site) });
  if (!uitslag.ok) return res.status(422).json({ error: uitslag.error });
  // Dezelfde JSON terug als er kwam. Niet per se dezelfde bytes (witruimte),
  // maar de handtekening is over de JCS-vorm, dus die klopt bij elke lezer.
  const { cameOnline } = Door.set(auth.site.slug, JSON.stringify(req.body));
  if (cameOnline) Door.announce(base, auth.site.slug, true);
  res.set('Cache-Control', 'no-store');
  res.status(cameOnline ? 201 : 200).json({ id: url, open: true });
});
router.delete('/ap/users/:slug/door', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, 'write:door');
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  // Dichtdoen telt mee voor de grens, maar wordt nooit geweigerd: een eigenaar
  // die sluit moet altijd dicht kunnen.
  Door.allowWrite(auth.site.slug);
  if (!Door.close(auth.site.slug)) return res.status(404).json({ error: 'door_closed' });
  Door.announce(baseUrl(req), auth.site.slug, false);
  res.status(204).end();
});

// ── De open deuren in je lucht (shaer-3dwr) ──────────────────────────
//
// Eigenaar-only, met `read`. `since` (de shaer:cursor van je vorige antwoord)
// en `wait` (tot 50 s) werken zoals bij de inbox: het antwoord blijft hangen tot
// er een deur open of dicht gaat, en is 304 als er niets veranderde. PUT met
// {"shaer:followDoors": true|false} zet het volgen aan of uit (write:door).
router.get('/ap/users/:slug/openDoors', async (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  res.set('Cache-Control', 'no-store');
  const wachtS = Math.min(Math.max(parseInt(req.query.wait, 10) || 0, 0), 50);
  if (req.query.since && wachtS > 0) {
    const afbreken = new AbortController();
    res.on('close', () => afbreken.abort());
    const uit = await DoorWatch.waitForChange(auth.site.slug, { since: String(req.query.since), waitMs: wachtS * 1000, signal: afbreken.signal });
    if (res.writableEnded || afbreken.signal.aborted) return undefined;
    if (!uit.changed) return res.status(304).end();
  }
  AP.sendAP(res, DoorWatch.buildCollection(baseUrl(req), auth.site.slug));
});
router.put('/ap/users/:slug/openDoors', express.json({ limit: '4kb', type: ['application/json', 'application/activity+json', 'application/ld+json'] }), async (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const aan = req.body && req.body['shaer:followDoors'];
  if (typeof aan !== 'boolean') return res.status(400).json({ error: 'shaer:followDoors must be true or false' });
  const base = baseUrl(req);
  // Aanzetten haalt een deel van de lucht op; daar wacht het antwoord niet op.
  DoorWatch.setFollowing(base, auth.site.slug, aan).catch((e) => console.warn('[door-watch] aan/uit:', e && e.message));
  res.set('Cache-Control', 'no-store');
  AP.sendAP(res, DoorWatch.buildCollection(base, auth.site.slug));
});

router.post('/ap/users/:slug/uploadMedia', (req, res, next) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  apMediaUpload.single('file')(req, res, async (err) => {
    // Te groot is 413 en geen 400: een client die zijn eigen grens niet kent
    // moet aan de STATUS kunnen zien dat dit over de maat ging en niet over de
    // vorm, en `limit` geeft hem het getal in plaats van een gok.
    if (err) {
      if (err.code === 'LIMIT_FILE_SIZE') return res.status(413).json({ error: 'File too large', limit: MAX_VIDEO_BYTES });
      return res.status(400).json({ error: err.message });
    }
    if (!req.file) return res.status(400).json({ error: 'No file' });
    const mime = String(req.file.mimetype || '');
    if (!/^(image|audio|video)\//.test(mime)) {
      try { fs.unlinkSync(req.file.path); } catch { /* best effort */ }
      return res.status(400).json({ error: 'Media must be an image, audio or video file' });
    }
    // De soort-grens, nu de soort bekend is. Het bestand staat al op schijf --
    // multer schrijft tijdens het ontvangen -- dus opruimen hoort erbij.
    const maxBytes = maxBytesFor(mime);
    if (req.file.size > maxBytes) {
      try { fs.unlinkSync(req.file.path); } catch { /* best effort */ }
      return res.status(413).json({ error: 'File too large', limit: maxBytes });
    }
    // Wat er naast het beeld of geluid in zit -- de plek waar het gemaakt is --
    // gaat eruit voordat het onder /media komt (shaer-5la3). Lukt dat niet, dan
    // bewaren we het niet.
    if (!(await stripUpload(req.file))) return res.status(422).json({ error: STRIP_FAILED });
    if (papEnabled()) {
      if (papSiteSuspended(auth.site.slug)) {
        try { fs.unlinkSync(req.file.path); } catch { /* best effort */ }
        return res.status(403).json({ error: 'account_suspended' });
      }
      try { recordPapMediaOwner('reply-media/' + req.file.filename, auth.user.id); }
      catch (error) {
        try { fs.unlinkSync(req.file.path); } catch { /* best effort */ }
        return next(error);
      }
    }
    // A video gets a poster frame next to it (shaer-zowq), best-effort and
    // out of band: ffmpeg pulls one frame at 1s into <name>.poster.jpg. On a
    // machine without ffmpeg nothing happens and nothing breaks; the clients
    // fall back to extracting a frame natively.
    if (mime.startsWith('video/')) {
      // The bundled static build (ffmpeg-static) does the work, exactly like
      // VideoCoverService and AudioTranscoder already do: Klonkt SHIPS its
      // ffmpeg (Robins opmerking, 30-7), so nothing needs installing on any
      // machine. Soft dependency + best-effort: absent stays silent, and
      // FFMPEG_PATH can still override for an operator who wants a newer one.
      Promise.all([import('child_process'), import('ffmpeg-static')]).then(([{ execFile }, ff]) => {
        const bin = process.env.FFMPEG_PATH || ff.default;
        if (!bin) return;
        const poster = req.file.path + '.poster.jpg';
        execFile(bin, ['-hide_banner', '-loglevel', 'error', '-y', '-ss', '1', '-i', req.file.path, '-frames:v', '1', '-vf', "scale='min(640,iw)':-2", poster],
          { timeout: 30000 }, (e) => { if (e && e.code !== 'ENOENT') console.warn('[media] poster failed:', e.message); });
      }).catch(() => { /* never blocks the upload */ });
    }
    // Audio gets the same courtesy (Robins vraag, 30-7: vrolijk de kale
    // audio-tegel op): ffmpeg draws the waveform into <name>.poster.png.
    // White on transparent, so the tile's own gradient stays the backdrop
    // and every audio post keeps its own hue. The shape is bars, not the
    // raw hairy wave (Robins tweede vraag): peak and average sampled into
    // 57 columns (soft tip over bright core), blown up nearest-neighbor to
    // 14px bars, and drawgrid ERASES 5px gaps (c=black@0 + replace=1 writes
    // transparent pixels; h=2*ih keeps horizontal grid lines out of frame).
    if (mime.startsWith('audio/')) {
      Promise.all([import('child_process'), import('ffmpeg-static')]).then(([{ execFile }, ff]) => {
        const bin = process.env.FFMPEG_PATH || ff.default;
        if (!bin) return;
        const poster = req.file.path + '.poster.png';
        const graph = '[0:a]aformat=channel_layouts=mono,asplit[a][b];'
          + '[a]showwavespic=s=57x256:colors=white@0.5:filter=peak:scale=sqrt:draw=full[pk];'
          + '[b]showwavespic=s=57x256:colors=white:filter=average:scale=sqrt:draw=full[av];'
          + '[pk][av]overlay=format=auto,scale=798:256:flags=neighbor,drawgrid=w=14:h=2*ih:t=5:c=black@0:replace=1';
        execFile(bin, ['-hide_banner', '-loglevel', 'error', '-y', '-i', req.file.path, '-filter_complex', graph, '-frames:v', '1', poster],
          { timeout: 30000 }, (e) => { if (e && e.code !== 'ENOENT') console.warn('[media] waveform failed:', e.message); });
      }).catch(() => { /* never blocks the upload */ });
    }
    res.status(201).json({
      url: '/media/reply-media/' + req.file.filename,
      mediaType: mime,
      name: String(req.file.originalname || '').slice(0, 120),
    });
  });
});

// ── Followers (count-only public, full for the owner) ─────────────
// A C2S bearer scoped to this site (the account owner) gets the real actor
// URIs so their own client can build a friends list; everyone else gets the
// count only (privacy).
// FEP-9876: enrichment is opt-in via `Prefer: return=representation` (RFC 7240).
// Returns true and sets the response headers when the owner asked for it.
function wantsEnriched(req, res) {
  res.set('Vary', 'Prefer');   // enriched and bare are two representations
  if (AP.prefersEnriched(req.get('Prefer'))) {
    res.set('Preference-Applied', 'return=representation');
    return true;
  }
  return false;
}

router.get('/ap/users/:slug/followers', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  const owner = auth && auth.site.slug === req.params.slug;
  const site = owner ? auth.site : publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  if (owner) {
    const uris = db.prepare(`SELECT actor_uri FROM ap_followers f WHERE slug = ? AND ${papActorVisible('f.actor_uri')} ORDER BY created_at`).all(site.slug).map((r) => r.actor_uri);
    // Default = bare references; enrich only when the client asks (FEP-9876).
    const enrich = wantsEnriched(req, res);
    const items = enrich ? uris.map((u) => AP.buildActorRef(site.slug, u)) : uris;
    // Wie naam en avatar vraagt, krijgt wat er staat -- en daarna worden oude
    // rijen op de achtergrond ververst (shaer-xc4g), hooguit eens per uur.
    if (enrich) AP.refreshStaleDisplaysSoon(site.slug);
    return AP.sendAP(res, AP.buildFollowers(baseUrl(req), site, items.length, items, { page: paginaNr(req) }), 'private, no-store');
  }
  const n = db.prepare(`SELECT COUNT(*) n FROM ap_followers f WHERE slug = ? AND ${papActorVisible('f.actor_uri')}`).get(site.slug).n;
  AP.sendAP(res, AP.buildFollowers(baseUrl(req), site, n, null, { page: paginaNr(req) }));
});

// ── Gezichten verversen op verzoek van de app (shaer-9r7f) ─────────
// { "actors": ["https://..."] } -- de mensen die in de app alleen een initiaal
// tonen. 202 met hoeveel er gevraagd en overgeslagen zijn; het ophalen loopt
// erachter (refreshActorsOnRequest begrenst het).
router.post('/ap/users/:slug/actors/refresh', express.json({ limit: '64kb', type: ['application/json', 'application/activity+json', 'application/ld+json'] }), (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(401).end();
  const { gevraagd, overgeslagen } = AP.refreshActorsOnRequest(auth.site.slug, req.body && req.body.actors);
  res.status(202).json({ requested: gevraagd, skipped: overgeslagen });
});

// ── Following (count-only public, full for the owner) ─────────────
router.get('/ap/users/:slug/following', (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  const owner = auth && auth.site.slug === req.params.slug;
  const site = owner ? auth.site : publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  if (owner) {
    const enrich = wantsEnriched(req, res);   // FEP-9876 opt-in
    let items = [];
    try {
      const uris = db.prepare(`SELECT actor_uri FROM ap_following f WHERE slug = ? AND status = 'accepted' AND ${papActorVisible('f.actor_uri')} ORDER BY created_at`).all(site.slug).map((r) => r.actor_uri);
      items = enrich ? uris.map((u) => AP.buildActorRef(site.slug, u)) : uris;
      if (enrich) AP.refreshStaleDisplaysSoon(site.slug);   // shaer-xc4g
    } catch { /* table may not exist */ }
    return AP.sendAP(res, AP.buildFollowing(baseUrl(req), site, items.length, items, { page: paginaNr(req) }), 'private, no-store');
  }
  let n = 0;
  try { n = db.prepare(`SELECT COUNT(*) n FROM ap_following f WHERE slug = ? AND status = 'accepted' AND ${papActorVisible('f.actor_uri')}`).get(site.slug).n; } catch { /* table may not exist */ }
  AP.sendAP(res, AP.buildFollowing(baseUrl(req), site, n, null, { page: paginaNr(req) }));
});

/**
 * Mag deze aanvrager alles van `slug` zien? Waar bij de eigenaar zelf, en waar
 * voor de actor waar `slug` naartoe verhuisd is (FEP-1580, Source Instance).
 *
 * Eén plek voor die vraag, want hij komt op meerdere collecties terug en twee
 * antwoorden op dezelfde vraag lopen vroeg of laat uiteen.
 */
async function magAlles(req, slug) {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (auth && auth.site.slug === slug) return true;
  if (!req.headers['signature']) return false;
  const v = await AP.verifyRequest(req).catch(() => null);
  return !!(v && v.id && AP.isMoveTarget(slug, v.id));
}

// ── FEP-1580: de vertaaltabel van een verhuizing ──────────────────
//
// Publiek leesbaar, want dat is het hele doel: een derde die een oude URI in
// zijn database heeft leest hier wat de nieuwe is. Zonder deze collectie blijft
// elke reactie op een verhuisd bericht naar een dood adres wijzen.
//
// Niet-publieke items komen er alleen in voor een lezer die ze mocht zien. De
// spec: Moves voor objecten die niet aan as:Public gericht zijn MOGEN NIET
// publiek getoond worden. Een lijst met de URIs van je fan-only posts is een
// lek, ook al staat de inhoud er niet bij.
router.get('/ap/users/:slug/migration', async (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  let alles = false;
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (auth && auth.site.slug === site.slug) alles = true;
  else if (req.headers['signature']) {
    const v = await AP.verifyRequest(req).catch(() => null);
    // Een geverifieerde volger zat in het publiek van de fan-only posts, dus
    // die mag ook weten waar ze heen zijn.
    if (v && v.id && AP.outboxAudience(site.slug, { verifiedActor: v.id }) === 'friend') alles = true;
  }
  AP.sendAP(res, Migration.buildMigration(baseUrl(req), site, { page: paginaNr(req), alles }),
    alles ? 'private, no-store' : undefined);
});

// De Moves die de vertaaltabel rechtvaardigen. Altijd publiek: een bewijs dat
// je moet kunnen nakijken heeft niets aan een slot.
//
// LET OP: zonder FEP-8b32 (shaer-j1v0) staat hier geen handtekening onder. De
// collectie is structureel goed en niet verifieerbaar, en een derde die de spec
// streng volgt mag hem daarom weigeren. Bewust geen leeg proof-veld erbij.
router.get('/ap/users/:slug/moves', (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  AP.sendAP(res, Migration.buildMoves(baseUrl(req), site));
});

// ── Featured (pinned posts → Mastodon "Featured" tab) ─────────────
router.get('/ap/users/:slug/featured', (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  // NB: Mastodon DISPLAYS the featured collection in REVERSE (pins shown
  // last-processed-first). So we emit it reversed (lowest pin priority first,
  // rank 1 last) → Mastodon flips it back to pin-rank ascending on the profile.
  // fan_only, ap_visibility, paid en excerpt MOETEN mee, om dezelfde reden als
  // in outboxSlice en backfillNewFollower (shaer-6oth, en Barts melding van
  // 15-8). buildNote beslist op deze velden, en een ontbrekende kolom is daar
  // `undefined` -- wat stilletjes het ruimste gedrag oplevert:
  //
  //   zonder `paid`    slaat buildNote zijn redactie over en gaat de VOLLEDIGE
  //                    tekst van een betaalde post mee. Deze collectie is
  //                    publiek en onbetekend opvraagbaar, dus dat is de post
  //                    gewoon te lezen. `excerpt` hoort erbij, anders valt de
  //                    teaser terug op de eerste alinea van precies de tekst
  //                    die verborgen moet blijven.
  //   zonder ap_vis    krijgt een quiet/unlisted post `to: as:Public` in plaats
  //                    van zijn volgers -- luider dan de schrijver koos.
  //
  // Het filter erbij: fan_only stond er al, ap_visibility ontbrak. Een post die
  // niet publiek bedoeld is hoort niet in een publieke collectie, ook niet als
  // hij vastgezet is.
  const posts = db.prepare(
    `SELECT id, slug, title, content, cover_image_url, cover_video_url, nsfw, content_warning, c2s_attachments, emoji_story_json, published_at, created_at,
            fan_only, ap_visibility, paid, paid_min_cents, excerpt
     FROM posts WHERE site_id = ? AND status = 'published' AND (fan_only IS NULL OR fan_only = 0)
       AND IFNULL(ap_visibility, 'public') IN ('public', 'quiet')
       AND pinned IS NOT NULL AND pinned > 0
     ORDER BY pinned DESC, ${isoSql('COALESCE(published_at, created_at)')} ASC LIMIT 20`
  ).all(site.id);
  AP.sendAP(res, AP.buildFeatured(baseUrl(req), site, posts, { page: paginaNr(req) }));
});

// ── Playlist als dereferenceerbare AP-collectie (shaer-ayc) ───────
// De eerste stap van het Funkwhale-spoor: een playlist heeft een id, dus een
// stabiele URI. Alleen het fedi_open-deel staat erin (de poort is per bestand
// en eenrichtings; zie setAudioFediOpen in routes/posts.js) — een collectie
// zonder open tracks bestaat wel maar is leeg, want de playlist zelf is niet
// geheim, alleen de bestanden erachter.
// De lijst van alle playlist-collecties (shaer-ayc, stap 2). De actor wijst
// hierheen via AS2 `streams`. Kaal standaard; verrijkte stubs op verzoek
// (FEP-9876), dezelfde conventie als followers/following.
router.get('/ap/users/:slug/playlists', (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  AP.sendAP(res, AP.listPlaylistsAP(baseUrl(req), site, wantsEnriched(req, res), { page: paginaNr(req) }));
});

// De tracks van deze site: de kanonieke plek voor onze muziek (shaer-0nh,
// stap 3). Een playlist is een keuze hieruit; deze collectie is alles wat de
// artiest heeft opengezet, ook wat in geen enkele playlist staat.
router.get('/ap/users/:slug/tracks', async (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  AP.sendAP(res, AP.buildTrackCollection(baseUrl(req), site, AP.siteOpenTracks(site.id, { alles: await magAlles(req, site.slug) }), { page: paginaNr(req) }));
});

// De bibliotheek van deze site (shaer-0nh). Funkwhale's Audio draagt een
// `library`, en dat is bij hen het haakje waar een UPLOAD aan komt te hangen --
// zonder die bak blijft een binnengehaalde track daar een naam zonder geluid.
// Gemeten op 13-8: open.audio had onze vier tracks wel, met onze eigen AP-id's,
// maar uploads leeg en is_playable false.
//
// Openbaar, want alles erin is fedi_open. Er valt dus niets goed te keuren en de
// volgerslijst blijft leeg: wie ons volgt volgt de ACTOR, niet de bak.
//
// `?page=` MOET hier doorgegeven worden. Zonder dat adverteert de wortel een
// `first` die op zichzelf uitkomt: de lezer volgt hem, krijgt weer een `Library`
// in plaats van een pagina, en klapt eruit -- open.audio gaf op 15-8 een 500 op
// precies deze URL. Dezelfde les als bij de outbox (shaer-sk4): een `first`
// beloven is een pagina beloven.
router.get('/ap/users/:slug/library', (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  AP.sendAP(res, AP.buildLibrary(baseUrl(req), site, AP.siteOpenTracks(site.id), { page: paginaNr(req) }));
});

// De volgerscollectie die hun docs als vereist noemen. Leeg en eerlijk: er is
// geen goedkeuringspad omdat de bibliotheek openbaar is.
router.get('/ap/users/:slug/library/followers', (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  AP.sendAP(res, AP.pagedCollection(`${AP.libraryId(baseUrl(req), site)}/followers`, [], { page: paginaNr(req) }));
});

// Eén track, los op te halen. Een gesloten track is AFWEZIG, niet leeg: 404,
// dezelfde regel als in de collectie, zodat het bestaan van een gated nummer
// niet uit een ander antwoord af te leiden is.
router.get('/ap/users/:slug/tracks/:id', (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  const row = AP.openTrack(site.id, req.params.id);
  if (!row) return res.status(404).end();
  AP.sendAP(res, AP.buildTrackAudio(baseUrl(req), site, row, { standalone: true }));
});

// De losse tracks van een post als EEN uitgave (shaer-38y). Ze gingen tot nu
// toe los de deur uit -- Audio-objecten die een lezer nergens kon plaatsen. Ze
// horen bij elkaar omdat ze in dezelfde post staan, en die post leent zijn
// titel, tekst, hoes en tags uit. 404 als de post geen muzikale eenheid IS:
// dan is er niets om naar te wijzen, en dat is geen lege collectie maar een
// collectie die niet bestaat.
router.get('/ap/users/:slug/posts/:id/tracks', (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  // Dezelfde poort als de Note voor een vreemde: een fans-only of besloten post
  // bestaat hier niet, en van een betaalde post gaat alleen de teaser mee
  // (shaer-oeru, uit de Rust-port).
  const post = db.prepare(
    `SELECT id, slug, title, excerpt, content, cover_image_url, tags, paid FROM posts
      WHERE id = ? AND site_id = ? AND status = 'published'
        AND (fan_only IS NULL OR fan_only = 0) AND IFNULL(ap_visibility, 'public') IN ('public', 'quiet')`
  ).get(req.params.id, site.id);
  if (!post) return res.status(404).end();
  const col = AP.buildPostTrackCollection(baseUrl(req), site, post);
  if (!col) return res.status(404).end();
  AP.sendAP(res, col);
});

router.get('/ap/users/:slug/playlists/:id', async (req, res) => {
  const site = publicSite(req.params.slug);
  if (!site) return res.status(404).end();
  const pl = db.prepare('SELECT id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at FROM playlists WHERE id = ? AND site_id = ?')
    .get(req.params.id, site.id);
  if (!pl) return res.status(404).end();
  // De doel-actor van een verhuizing krijgt de VOLLEDIGE plaat, niet alleen de
  // nummers die voor de fediverse opengezet zijn (FEP-1580).
  const alles = await magAlles(req, site.slug);
  AP.sendAP(res, AP.buildPlaylistCollection(baseUrl(req), site, pl, AP.playlistOpenTracks(pl.id, { alles })));
});

// ── Note ──────────────────────────────────────────────────────────
router.get('/ap/notes/:id', async (req, res) => {
  if (papEnabled()) res.set('Cache-Control', 'no-store');
  if (papNoteSuspended(req.params.id)) return res.status(404).end();
  // No fan_only filter in the SELECT anymore: a friends-only post is not
  // absent, it is GATED. The old route hid it from EVERYONE, also from the
  // follower whose friendship earns it — so the signed resolution the reply
  // path performs knocked on a door that could never open, and every reply
  // to a friends-only post (Shaer's default!) died in
  // cannot_resolve_inReplyTo. Strangers still get the exact same 404, so a
  // note's existence stays as private as before.
  // EEN GEBLOKKEERDE KRIJGT DE DEUR DICHT (Robin, 21-8), net als bij de outbox:
  // wie ondertekend aanklopt, klopt met zijn naam erop, en een blokkade is een
  // gesloten deur. Dezelfde 404 als een vreemde, zodat het bestaan van een note
  // niets extra's verraadt. Onbetekende verzoeken kunnen we niet thuisbrengen
  // en houden de publieke weergave -- daarvoor is de Block-bezorging.
  if (req.headers['signature']) {
    const wie = await AP.verifyRequest(req).catch(() => null);
    if (wie && wie.id && AP.isBlockedAny(wie.id)) return res.status(404).end();
  }
  const post = db.prepare(
    "SELECT * FROM posts WHERE id = ? AND status = 'published'"
  ).get(req.params.id);
  if (post && AP.noteAudience(post) !== 'public') {
    // The whole gate in a try: this is the only async route in this file,
    // and Express 4 does not catch an async rejection — the request would
    // hang forever instead of failing (which is exactly how the missing
    // default-export entry manifested while building this). Any error here
    // reads as "not authorized", never as silence.
    try {
      // Ook 'direct' loopt nu door mayReadNote: die laat alleen de
      // verhuisbestemming door (shaer-ypug), en verder niemand.
      const gsite = db.prepare('SELECT * FROM sites WHERE id = ?').get(post.site_id);
      const actor = await AP.verifyRequest(req).catch(() => null);
      if (!actor || !AP.mayReadNote(gsite, post, actor.id)) return res.status(404).end();
    } catch { return res.status(404).end(); }
  }
  if (!post) {
    // Could be one of OUR outbound replies (ap_outbox), not a post.
    // Deze gaf elke rij aan iedereen, ook ongetekend -- een DM of een
    // 🛟-hulpvraag was te lezen voor wie het id had (shaer-ypug). Nu dezelfde
    // poort als de note zelf adresseert; wie er niet bij mag krijgt dezelfde
    // 404 als bij een id dat niet bestaat, en ook geen doorverwijzing naar de
    // ouder.
    const rij = AP.getSentRow(req.params.id);
    if (!rij || papSiteSuspended(rij.site_slug)) return res.status(404).end();
    if (rij.visibility === 'direct' || rij.visibility === 'friends') {
      try {
        const eigen = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
        const vanMij = !!(eigen && eigen.site && eigen.site.slug === rij.site_slug);
        const wie = vanMij ? null : await AP.verifyRequest(req).catch(() => null);
        if (!vanMij && !AP.mayReadSentNote(rij, wie && wie.id)) return res.status(404).end();
      } catch { return res.status(404).end(); }
    }
    const note = AP.getOutboxNote(baseUrl(req), req.params.id);
    if (!note) return res.status(404).end();
    if (!papEnabled() && !AP.apWants(req)) {
      // A browser hit a reply's AP URL → send them to the source it replies to
      // (where the post + its reactions live), falling back to the site home.
      const src = (typeof note.inReplyTo === 'string' && /^https?:\/\//i.test(note.inReplyTo))
        ? note.inReplyTo : (baseUrl(req) + '/');
      return res.redirect(302, src);
    }
    return AP.sendAP(res, { '@context': AP.AP_CONTEXT, ...note });
  }
  const forPeerTube = VideoChannel.videoForPeerTube(req, post);
  if (forPeerTube) return res.redirect(302, forPeerTube);
  const site = db.prepare('SELECT * FROM sites WHERE id = ?').get(post.site_id);
  if (!site || papSiteSuspended(site.slug)) return res.status(404).end();
  const note = AP.buildNote(baseUrl(req), site, post);
  if (!papEnabled() && !AP.apWants(req)) {
    // A browser hit a post's AP note URL → send them to the human post page
    // (which shows the post + its "from the fediverse" reactions).
    return res.redirect(302, note.url || (baseUrl(req) + '/'));
  }
  AP.sendAP(res, { '@context': AP.AP_CONTEXT, ...note });
});

// ── Het videokanaal ── zie VideoChannel.js (shaer-3y5a.4).
const channelSite = (slug) => { const site = publicSite(slug); return VideoChannel.hasChannel(site) ? site : null; };
router.get('/ap/users/:slug/videos', (req, res) => {
  const site = channelSite(req.params.slug);
  if (!site) return res.status(404).end();
  const channel = VideoChannel.buildChannel(baseUrl(req), site);
  if (!AP.apWants(req)) return res.redirect(302, channel.url[0].href);
  AP.sendAP(res, channel);
});
router.get('/ap/users/:slug/videos/outbox', (req, res) => {
  const site = channelSite(req.params.slug);
  if (!site) return res.status(404).end();
  const base = baseUrl(req);
  const items = VideoChannel.channelVideos(site).map((v) => VideoChannel.buildAnnounce(base, v));
  AP.sendAP(res, AP.pagedCollection(`${videoChannelId(base, site.slug)}/outbox`, items, { page: paginaNr(req) }));
});
// Alleen hoeveel, niet wie.
router.get('/ap/users/:slug/videos/followers', (req, res) => {
  const site = channelSite(req.params.slug);
  if (!site) return res.status(404).end();
  AP.sendAP(res, AP.pagedCollection(`${videoChannelId(baseUrl(req), site.slug)}/followers`, [], { totalItems: VideoChannel.followerCount(site.slug), page: paginaNr(req) }));
});
router.get('/ap/videos/:id', (req, res) => {
  const found = VideoChannel.publicVideo(req.params.id);
  if (!found) return res.status(404).end();
  const video = VideoChannel.buildVideo(baseUrl(req), found);
  if (!AP.apWants(req)) return res.redirect(302, video.url[0].href);
  AP.sendAP(res, video);
});

// ── Replies collection ── lets remote servers fetch a post's whole thread.
// ── De composer-preview (shaer-k3f): een URL wordt alvast een kaart ──
//
// Bearer-only, net als de thread: dit is de eigen app die tijdens het typen
// vraagt wat een link gaat worden. Dezelfde pijplijn als publiceren, dus de
// preview kan niet iets beloven dat de post niet waarmaakt. De embed gaat
// langs de eigen poort van de lezer -- een ward zonder open embeds-poort
// krijgt in de composer geen kaart die zijn feed hem ook niet zou tonen.
router.get('/ap/users/:slug/card', async (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const uit = await AP.previewCard(String(req.query.url || ''));
  const isWard = (() => { try { return Guardianship.listGuardians(auth.site.slug).length > 0; } catch { return false; } })();
  const embedsAllowed = Guardianship.externalEmbedsAllowed(auth.site.external_embeds, isWard);
  const playback = embedsAllowed && Guardianship.externalPlaybackAllowed(auth.site.external_playback, isWard);
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    quote: AP.quoteObject(uit.quoteJson),
    preview: embedsAllowed ? AP.previewObject(uit.embedJson, { playback }) : undefined,
  }, 'private, no-store');
});

// De poorten op één vreemde note, voor de thread en voor de losse note:
// beeld, muziek, video en emoji, per verzoek en buiten elke cache om. De
// emoji-poort knipt in de byline zelf: FEP-9098 zit in de tag van de
// ingesloten actor, niet meer in een eigen emoji-kaart ernaast.
function readerGates(site, isWard) {
  const gate = (col) => Guardianship.wardGateAllowed(site[col], isWard);
  const images = gate('gate_images'), audio = gate('gate_music'), video = gate('gate_video');
  const emoji = gate('gate_custom_emoji');
  return (n) => ({
    ...n,
    attachment: AP.gateAttachments(n.attachment, { images, audio, video }),
    tag: emoji ? n.tag : AP.stripEmojiTags(n.tag),
    attributedTo: (!emoji && n.attributedTo && typeof n.attributedTo === 'object')
      ? { ...n.attributedTo, tag: undefined } : n.attributedTo,
  });
}

// ── De thread onder een post (shaer-tqz): ophalen, niet bewaren ────
//
// Bearer-only: dit is de eigen app van deze account die vraagt, nooit een
// vreemde. Klonkt doet de ondertekende GET die de app zelf niet kan (de
// sleutel staat hier), loopt één pagina van de replies-collectie af en geeft
// genormaliseerde notes terug. Er wordt NIETS opgeslagen; zie getThread.
//
// Voor een ward geldt de veiligste stand tot shaer-vw4 beslist is: alleen
// antwoorden uit de kring die de guardians al kennen, en shaer:hidden telt wat
// er buiten viel. De telling staat er zodat de UI eerlijk kan zijn -- OF hij
// getoond wordt is onderdeel van datzelfde besluit.
router.get('/ap/users/:slug/thread', async (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const objectUri = String(req.query.object || '');
  if (!/^https:\/\//i.test(objectUri)) return res.status(400).json({ error: 'object must be an https URI' });
  const isWard = (() => { try { return Guardianship.listGuardians(auth.site.slug).length > 0; } catch { return false; } })();
  const uit = await AP.getThread(auth.site.slug, objectUri);
  if (!uit.found) {
    // WIENS schuld is dit? De oude melding zei "jouw server kon het niet
    // laden" terwijl onze server het prima deed en de BRON weigerde -- dat
    // wees naar de verkeerde partij (Barts melding, 10-8: een post van een
    // account dat hij vanochtend nog volgde, en dat nu niet meer).
    // 401/403/404/410 is een besluit van die server; al het andere, inclusief
    // een status die we niet eens kregen, is een storing.
    const geweigerd = [401, 403, 404, 410].includes(uit.sourceStatus);
    return res.status(geweigerd ? 404 : 502)
      .json({ error: geweigerd ? 'not shared by source' : 'source unreachable', sourceStatus: uit.sourceStatus || undefined });
  }
  // De poortstand komt uit de kolom (shaer-9y2): expliciete 0/1 van de
  // guardians wint, de automatiek is dicht-voor-een-ward. Dicht is de KRING,
  // niet niets: antwoorden van al goedgekeurd volk blijven staan, en wat er
  // buiten valt wordt geteld. Beeld, muziek en emoji gaan door dezelfde
  // poorten als de tijdlijn -- per verzoek, buiten de threadcache om.
  const threadsOpen = Guardianship.wardGateAllowed(auth.site.external_threads, isWard);
  const kring = threadsOpen ? { notes: uit.notes, hidden: 0 } : AP.filterThreadToCircle(auth.site.slug, uit.notes);
  uit.notes = kring.notes.map(readerGates(auth.site, isWard));
  uit.hidden = kring.hidden;
  // Liked/boosted per antwoord, BUITEN de cache om: de genormaliseerde notes
  // mogen twee minuten oud zijn, maar of JIJ iets geliked hebt hoort van nu te
  // zijn -- anders springt het hartje terug zodra de reader opnieuw opent.
  const reacties = AP.getReactionsFor(auth.site.slug, uit.notes.map((n) => n.id));
  // De thread heeft al een ?object= in zijn id, dus geen ?page= erachter: die
  // collectie is niet te pagineren zonder de vraag zelf te herhalen. Hij is
  // owner-only en wordt door Shaer gelezen, niet door de federatie.
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    id: `${baseUrl(req)}/ap/users/${encodeURIComponent(auth.site.slug)}/thread?object=${encodeURIComponent(objectUri)}`,
    type: 'OrderedCollection',
    totalItems: uit.notes.length,
    orderedItems: uit.notes.map((n) => ({
      ...n,
      'shaer:liked': !!(reacties.get(n.id) || {}).liked,
      'shaer:boosted': !!(reacties.get(n.id) || {}).boosted,
    })),
    'shaer:hidden': uit.hidden || undefined,
  }, 'private, no-store');
});

// ── Eén note, voor wie een gesprek naar boven volgt ────────────────
//
// De thread hierboven geeft wat onder een post hangt; dit geeft de post zelf.
// Een lezer die een antwoord kreeg en de ouder niet, kan die ouder bij een
// server in secure mode alleen ondertekend halen, en de sleutel staat hier.
// Bearer-only en niets bewaren, net als de thread. Dezelfde weigering-of-
// storing en dezelfde poorten; voor een ward met een dichte kring is een note
// van buiten de kring er niet, en dat wordt gezegd in plaats van verzwegen.
router.get('/ap/users/:slug/object', async (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const objectUri = String(req.query.uri || '');
  if (!/^https:\/\//i.test(objectUri)) return res.status(400).json({ error: 'uri must be an https URI' });
  const uit = await AP.getObject(auth.site.slug, objectUri);
  if (!uit.found) {
    const geweigerd = [401, 403, 404, 410].includes(uit.sourceStatus);
    return res.status(geweigerd ? 404 : 502)
      .json({ error: geweigerd ? 'not shared by source' : 'source unreachable', sourceStatus: uit.sourceStatus || undefined });
  }
  const isWard = (() => { try { return Guardianship.listGuardians(auth.site.slug).length > 0; } catch { return false; } })();
  const threadsOpen = Guardianship.wardGateAllowed(auth.site.external_threads, isWard);
  if (!threadsOpen && !AP.filterThreadToCircle(auth.site.slug, [uit.note]).notes.length) {
    return res.status(404).json({ error: 'outside the circle', 'shaer:hidden': 1 });
  }
  AP.sendAP(res, { '@context': AP.AP_CONTEXT, ...readerGates(auth.site, isWard)(uit.note) }, 'private, no-store');
});

// ── De keten boven een note, in één keer (shaer-5ng4) ──────────────
//
// Wat de app eerst zelf deed, ongetekend en ouder voor ouder: hier, met de
// sleutel van deze account, zodat elke bron zelf beslist of hij deze lezer
// antwoordt. `object` is de OUDER van wat de lezer open heeft; terug komt die
// ouder plus alles erboven, oudste eerst. Bearer-only, niets bewaren, en
// dezelfde poorten en dezelfde weigering-of-storing als /thread en /object.
router.get('/ap/users/:slug/chain', async (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req));
  if (!auth || auth.site.slug !== req.params.slug) return res.status(403).end();
  const objectUri = String(req.query.object || '');
  if (!/^https:\/\//i.test(objectUri)) return res.status(400).json({ error: 'object must be an https URI' });
  const isWard = (() => { try { return Guardianship.listGuardians(auth.site.slug).length > 0; } catch { return false; } })();
  const threadsOpen = Guardianship.wardGateAllowed(auth.site.external_threads, isWard);
  const keep = threadsOpen ? null : (n) => AP.filterThreadToCircle(auth.site.slug, [n]).notes.length > 0;
  const uit = await AP.getChain(auth.site.slug, objectUri, { keep });
  if (!uit.found) {
    const geweigerd = [401, 403, 404, 410].includes(uit.sourceStatus);
    return res.status(geweigerd ? 404 : 502)
      .json({ error: geweigerd ? 'not shared by source' : 'source unreachable', sourceStatus: uit.sourceStatus || undefined });
  }
  if (!uit.notes.length) return res.status(404).json({ error: 'outside the circle', 'shaer:hidden': uit.hidden || 1 });
  const notes = uit.notes.map(readerGates(auth.site, isWard));
  const reacties = AP.getReactionsFor(auth.site.slug, notes.map((n) => n.id));
  AP.sendAP(res, {
    '@context': AP.AP_CONTEXT,
    id: `${baseUrl(req)}/ap/users/${encodeURIComponent(auth.site.slug)}/chain?object=${encodeURIComponent(objectUri)}`,
    type: 'OrderedCollection',
    totalItems: notes.length,
    orderedItems: notes.map((n) => ({
      ...n,
      'shaer:liked': !!(reacties.get(n.id) || {}).liked,
      'shaer:boosted': !!(reacties.get(n.id) || {}).boosted,
    })),
    'shaer:hidden': uit.hidden || undefined,
  }, 'private, no-store');
});

router.get('/ap/notes/:id/replies', async (req, res) => {
  const base = baseUrl(req);
  if (papNoteSuspended(req.params.id)) return res.set('Cache-Control', 'no-store').sendStatus(404);
  // Wie ondertekend vraagt, krijgt ook de friends-only antwoorden die hij los
  // mag lezen (shaer-sajc) -- zo ziet een volger in de thread wat hij in zijn
  // inbox al kreeg. Een geblokkeerde vrager telt als ongetekend: de publieke
  // lijst, zoals altijd. De .catch is geen sier: Express 4 vangt geen
  // afgewezen async-route, en dan hangt het verzoek in plaats van te falen.
  let viewer = null;
  if (req.headers['signature']) {
    const wie = await AP.verifyRequest(req).catch(() => null);
    if (wie && wie.id && !AP.isBlockedAny(wie.id)) viewer = wie.id;
  }
  const items = AP.getReplyUris(base, req.params.id, { viewer });
  // Een lijst per vrager mag geen gedeelde cache in.
  AP.sendAP(res, AP.pagedCollection(`${base}/ap/notes/${req.params.id}/replies`, items), viewer ? 'private, no-store' : undefined);
});

// ── NodeInfo ── standard instance metadata so fediverse tools recognise Klonkt.
router.get('/.well-known/nodeinfo', (req, res) => {
  res.type('application/json');
  res.set('Cache-Control', 'public, max-age=3600');
  res.send(JSON.stringify({ links: [{ rel: 'http://nodeinfo.diaspora.software/ns/schema/2.1', href: `${baseUrl(req)}/nodeinfo/2.1` }] }));
});
router.get('/nodeinfo/2.1', (req, res) => {
  let users = 0; let posts = 0;
  // "users" = public AP actors (sites), not the admin/member account rows.
  try { users = db.prepare(`SELECT COUNT(*) c FROM sites s WHERE (is_public IS NULL OR is_public = 1) AND ${papSiteVisible('s.slug')}`).get().c; } catch { /* */ }
  try { posts = db.prepare(`SELECT COUNT(*) c FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.status = 'published' AND ${papSiteVisible('s.slug')}`).get().c; } catch { /* */ }
  res.type('application/json; charset=utf-8');
  res.set('Cache-Control', 'public, max-age=600');
  res.send(JSON.stringify({
    version: '2.1',
    software: { name: 'klonkt', version: _ver, repository: 'https://github.com/roboburr/klonkt' },
    protocols: ['activitypub'],
    services: { inbound: [], outbound: [] },
    openRegistrations: enrollmentEnabled(),
    usage: { users: { total: users }, localPosts: posts },
    metadata: { nodeName: papEnabled() ? 'Klonkt-PAP' : 'Klonkt' },
  }));
});

// ── Inbox — Follow→Accept, Undo Follow (best-effort signature verify) ──
const apJson = express.json({
  type: ['application/activity+json', 'application/ld+json', 'application/json'],
  limit: '1mb',
  verify: (req, _res, buf) => { req.rawBody = buf; }, // raw body for digest verification
});
router.post(['/ap/users/:slug/inbox', '/ap/inbox'], apInboxLimiter, apJson, async (req, res) => {
  try { return res.status(await AP.handleInbox(req, req.params.slug || null) || 202).end(); }
  // Met de STACK erbij. Hier stond alleen `e.message`, en op 15-8 leverde dat
  // zes keer "[AP inbox] error: slug is not defined" op zonder één aanwijzing
  // waar -- een ReferenceError in een handler van duizenden regels, met een
  // naam die overal voorkomt. Een fout die je niet kunt plaatsen is niet
  // gemeld. Het type en de activiteit erbij, want dat zegt welke tak liep.
  catch (e) {
    const soort = req.body && req.body.type;
    console.warn('[AP inbox] error:', e.message, '| type:', soort, '| slug:', req.params.slug || '(gedeeld)');
    console.warn(e.stack);
    return res.status(202).end();
  }
});

// ── Outbox POST: ActivityPub Client-to-Server ─────────────────────
// A bearer-authenticated client (Shaer) POSTs an activity; we translate it onto
// the normal delivery machinery. The token is scoped to one user+site (OAuth
// consent), so it must match the slug in the URL. (Declared after apJson, which
// this shares with the inbox handler.)
router.post('/ap/users/:slug/outbox', apInboxLimiter, apJson, async (req, res) => {
  const auth = OAuth.verifyBearer(req.headers.authorization, OAuth.needFor(req), { pendingOutbox: true });
  if (!auth) { res.set('WWW-Authenticate', 'Bearer'); return res.status(401).json({ error: 'invalid_token' }); }
  if (auth.site.slug !== req.params.slug) return res.status(403).json({ error: 'wrong_site', detail: 'token is scoped to a different site' });
  if (auth.user.readonly) return res.status(403).json({ error: 'read_only_account' });

  const out = await AP.ingestOutboxActivity(auth.site, auth.user, req.body);
  if (out.error) return res.status(out.status || 400).json({ error: out.error, detail: out.detail });
  // 201 Created → Location header (AP spec); 202 Accepted for side-effect verbs.
  if (out.status === 201 && out.url) res.set('Location', out.url);
  // `state` carries a third outcome the app must be able to tell apart from a
  // plain success: a ward's follow held for its guardians (§5.3, shaer-p729).
  return res.status(out.status || 202).json({ ok: true, id: out.id, url: out.url, ...(out.state ? { state: out.state } : {}) });
});

export default router;
