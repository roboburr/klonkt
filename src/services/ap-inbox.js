/**
 * ap-inbox.js — de inbox (stap 9 van shaer-drc).
 *
 * Het hart van de federatie-ontvangst: handleInbox (de grote switch over
 * Follow, Accept, Undo, Create, Like, Announce, Delete, Update, Move, Flag en
 * Block), de her-verificatie van doorgestuurde activiteiten
 * (dereferenceForwarded, shaer-s8k) en de kleine kas eromheen (bekende notes,
 * geziene notes, recente ophaal-missers).
 *
 * De inbox is de SCHAKELKAST van de dienst: hij raakt vrijwel elk cluster.
 * Wat al een eigen module heeft komt statisch binnen (transport, tijdlijn,
 * peilingen, volgwinkel, guardianship, ap-core); de tweeendertig werktuigen
 * die nog in de dienstlaag wonen komen via wireInbox. Die lijst is bewust
 * lang en expliciet -- hij IS de kaart van wat de inbox aanraakt, en elke
 * naam die er ooit afgaat is een cluster dat zelf verhuisd is.
 * De §5.3-goedkeuring (handleFollowApprovalInbox) blijft bij zijn
 * guardian-broers in de dienst, zoals gateOutgoingFollow bij stap 7.
 */
import db, { NU_ISO } from '../config/database.js';
import HtmlSanitizerService from './HtmlSanitizerService.js';
import * as Guardianship from './guardianship/index.js';
import { t as i18nT } from './i18n.js';
import { safeUrl, actorId, videoChannelId, AP_CONTEXT } from './ap-core.js';
import { papActorMuted, papActorSuspended, papSiteSuspended, papSiteVisible } from './PapAccounts.js';
import { dropBoosts, forgetActor } from './ap-forget.js';
import {
  verifyRequest, fetchActor, deliver, deliverWithRetry, signedGetJson,
  apGetJson, anySigningSlug, getOrCreateKeys, asksForSignature, logSigned,
} from './ap-transport.js';
import { actingAs } from './acting-user.js';
import { forgetActorKey } from './ap-key-cache.js';
import { noteOwners, signerInAudience, MAX_SIGNERS } from './ap-signers.js';
import { papEnabled } from '../config/features.js';
import { tlStmts, extractEmojiTags, extractLinkJson, quoteHrefOf } from './ap-timeline.js';
import { parsePoll, recordPollBallot } from './ap-polls.js';
import { fwStmts, acceptByDelivery, earlierFollowIds } from './ap-following.js';
import * as HubInvite from './hub-invite.js';
import * as ConversationKey from './conversation-key.js';
import * as Door from './door.js';
import * as DoorWatch from './door-watch.js';
import { luisteraars } from './music/index.js';
import * as VideoChannel from './VideoChannel.js';

/**
 * Welke objectsoorten deze inbox in de tijdlijn opneemt.
 *
 * `Audio` staat erbij sinds de kanaalbeslissing (shaer-0nh): een Funkwhale-
 * kanaal stuurt Create(Audio), geen Note. Uitbreiden gebeurt HIER en in
 * timelineFields -- en uitdrukkelijk NIET door vreemde soorten tot Note om te
 * vormen. Een Audio is geen Note, en die soort willen we kunnen blijven zien.
 */
const TIJDLIJN_SOORTEN = new Set(['Note', 'Article', 'Question', 'Audio', 'Video']);

/**
 * De site achter een deur-uri, of null. Dezelfde strengheid als de
 * bibliotheek: ONZE basis, en een site die bestaat.
 */
function doorOwnerSlug(uri) {
  const u = String(uri || '');
  if (!u.endsWith('/door')) return null;
  return localSlugOf(u.slice(0, -'/door'.length));
}

// De werktuigen uit de dienstlaag; ActivityPubService vult ze onderaan.
let actorInfo, actorUriOf, backfillFromOutbox, backfillNewFollower,
  belongsInTimeline, contentWarning, emojiJsonOf, fetchNoteAP,
  findThreadTarget, fStmts, handleFollowApprovalInbox, handleMoveInbox,
  isBlockedAny, isRejectedObject, iStmts, libraryOwnerSlug, localMentionSlugs,
  localPostExists, localSlugOf, mediaFromNote, noteVisibility,
  postIdFromNoteUrl, pushEvent, pushLang, pushPostCtx, pushPrefix,
  resolveCard, resolveExternalEmbed, resolveQuote, rid, slugFromActorUrl,
  storeAuthorEmoji, timelineFields, wakeGuardian, refreshActorDisplay, ACTOR_TYPES, makersOf, storeOwnVideo;
export function wireInbox(deps) {
  ({ actorInfo, actorUriOf, backfillFromOutbox, backfillNewFollower,
    belongsInTimeline, contentWarning, emojiJsonOf, fetchNoteAP,
    findThreadTarget, fStmts, handleFollowApprovalInbox, handleMoveInbox,
    isBlockedAny, isRejectedObject, iStmts, libraryOwnerSlug,
    localMentionSlugs, localPostExists, localSlugOf, mediaFromNote,
    noteVisibility, postIdFromNoteUrl, pushEvent, pushLang, pushPostCtx,
    pushPrefix, resolveCard, resolveExternalEmbed, resolveQuote, rid,
    slugFromActorUrl, storeAuthorEmoji, timelineFields, wakeGuardian, makersOf, storeOwnVideo,
    refreshActorDisplay, ACTOR_TYPES } = deps);
}

export function plainModerationReason(content) {
  if (typeof content !== 'string') return '';
  const entities = { '&amp;': '&', '&lt;': '<', '&gt;': '>' };
  return HtmlSanitizerService.toPlainText(content.replace(/<br\s*\/?>/gi, ' '))
    .replace(/&(?:amp|lt|gt);/g, (entity) => entities[entity]).slice(0, 3000);
}

export function storeModerationReport(slug, reporterUri, reporter, reason, objectUris) {
  const info = actorInfo(reporter, reporterUri);
  db.prepare('INSERT INTO ap_reports (slug, actor_uri, actor_name, actor_handle, actor_icon, content, objects, created_at) VALUES (?,?,?,?,?,?,?,CURRENT_TIMESTAMP)')
    .run(slug, reporterUri || null, info.name, info.handle, info.icon,
      plainModerationReason(reason), JSON.stringify(objectUris.slice(0, 20)));
}

/**
 * Een DOORGESTUURDE activiteit alsnog verifiëren (shaer-s8k).
 *
 * Reageert iemand in een thread, dan stuurt de server van de oorspronkelijke
 * poster die reactie door naar de deelnemers -- en ondertekent met zijn EIGEN
 * sleutel. De handtekening klopt dan, maar de ondertekenaar is niet de auteur,
 * dus de gate hieronder wees hem af. Gevolg: reacties van derden kwamen niet
 * binnen, zonder dat iemand een fout zag.
 *
 * Mastodon lost dit op met een LD-Signature over de payload. Dat vraagt
 * JSON-LD-canonicalisatie; wij doen het lichter en strenger: we geloven de
 * bezorgde inhoud NIET en halen het object op bij de bron.
 *
 * Vier voorwaarden, en geen ervan is optioneel:
 *
 *  1. Alleen Create en Update. Een doorgestuurde Delete is per definitie niet te
 *     dereferencen -- het object is weg -- dus die blijft geweigerd.
 *  2. De host van de object-id MOET die van de geclaimde actor zijn. Zonder dit
 *     anker wijst een doorsturer je naar een host die hij zelf beheert, waar
 *     attributedTo alles kan beweren.
 *  3. Het OPGEHAALDE object wordt gebruikt, niet de bezorgde payload. Anders
 *     levert een doorsturer een echt id met verdraaide inhoud.
 *  4. Mislukt het ophalen, of wijst het object zichzelf niet toe aan de
 *     geclaimde actor, dan blijft het een weigering. Geen twijfelgeval opslaan.
 */
/** Kennen we deze note? Een eigen post, een eigen outbox-antwoord, een
 *  gecachete post in de tijdlijn, of een reactie die al in een thread van ons
 *  staat. Alle vier zijn een geldige reden dat iemand ons een antwoord daarop
 *  doorstuurt; iets anders is dat niet. */
function knownNoteUri(uri) {
  if (!uri || typeof uri !== 'string') return false;
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  try {
    if (base && uri.startsWith(`${base}/ap/notes/`)) {
      const seg = decodeURIComponent(uri.slice(`${base}/ap/notes/`.length).split(/[?#]/)[0]);
      if (db.prepare('SELECT 1 FROM ap_outbox WHERE id = ?').get(seg)) return true;
      if (db.prepare('SELECT 1 FROM posts WHERE id = ?').get(seg)) return true;
    }
    if (db.prepare('SELECT 1 FROM ap_timeline WHERE id = ? LIMIT 1').get(uri)) return true;
    if (db.prepare('SELECT 1 FROM ap_interactions WHERE object_uri = ? LIMIT 1').get(uri)) return true;
    // Een antwoord dat we al bezorgd kregen van iemand die we volgen (shaer-e9g).
    if (db.prepare('SELECT 1 FROM ap_seen_notes WHERE uri = ? LIMIT 1').get(uri)) return true;
  } catch { /* bij twijfel niet ophalen */ }
  return false;
}

/**
 * Onthoud dat we dit bericht al eens bezorgd kregen.
 *
 * Alleen de URI. Geen inhoud, niets op het scherm, geen tweede weergave -- dit
 * beantwoordt uitsluitend de vraag "kennen wij dit bericht?" die knownNoteUri
 * stelt voordat er iets bij de bron wordt opgehaald.
 *
 * De beller bepaalt WIE er onthouden wordt, en dat is de hele veiligheidsvraag:
 * onthouden we zomaar alles wat iemand aflevert, dan kan een vreemde eerst een
 * bericht neerleggen en daarna met een doorgestuurd antwoord dáárop ons naar een
 * adres van zijn keuze sturen. Vandaar dat handleInbox dit alleen doet voor
 * schrijvers die je zelf volgt.
 */
const SEEN_NOTES_DAYS = 30;
let _seenSinceSnoei = 0;
function rememberNoteUri(uri) {
  if (!uri || typeof uri !== 'string') return;
  try {
    db.prepare('INSERT OR IGNORE INTO ap_seen_notes (uri) VALUES (?)').run(uri);
    // Af en toe opruimen, niet bij het opstarten: een server die weken doorloopt
    // zou anders nooit snoeien. Doorsturen gebeurt kort na het antwoord, dus wat
    // ouder is dan een maand beantwoordt geen enkele vraag meer.
    if (++_seenSinceSnoei >= 500) {
      _seenSinceSnoei = 0;
      const r = db.prepare(`DELETE FROM ap_seen_notes WHERE datetime(created_at) < datetime('now', '-${SEEN_NOTES_DAYS} days')`).run();
      if (r.changes) console.log(`[AP] seen notes: ${r.changes} pruned`);
    }
  } catch { /* niet fataal */ }
}
const isFollowedActor = (uri) => {
  try { return !!db.prepare('SELECT 1 FROM ap_following WHERE actor_uri = ? LIMIT 1').get(uri); } catch { return false; }
};

/**
 * De hulpvraag zoals WIJ hem opsloegen (shaer-gt70).
 *
 * Een markering wijst naar een note-URI, en die komt van de afzender. Welke
 * ward erbij hoort mag daarom niet uit die markering komen maar uit onze eigen
 * rij: de hulpvraag kwam hier binnen als directe vermelding met help_request=1,
 * en `actor_uri` daarvan IS de ward.
 *
 * Geen rij, geen markering. Dat sluit meteen de aardigste variant af: iemand
 * die markeringen stuurt voor hulpvragen die hij ergens anders zag.
 *
 * GEVOLG DAT JE MOET KENNEN: een markering gaat naar [ward, ...guardians] (zie
 * routes/guardian.js), en op de instantie van de WARD staat zijn eigen
 * hulpvraag niet hier maar in ap_outbox. Daar wordt een markering dus
 * geweigerd. Dat kost vandaag niets, en dat is aan BEIDE kanten nagelopen: de
 * enige lezer op de server is het guardian-paneel (queues.helpItemsFor), dat
 * juist deze tabel leest, en de app leest diezelfde queue -- op het account van
 * een kind levert die alleen zijn INKOMENDE hulpvragen op. Een scherm waarop
 * het kind zijn eigen vraag met status ziet bestaat niet: HomeBase filtert de
 * eigen hulpvraag uit de feed en kan hem verder alleen versturen.
 *
 * Komt dat scherm er ooit -- "er is iemand mee bezig", en dat is een goed idee
 * voor een kind dat wacht -- dan is dit de plek: die moet dan ook de eigen
 * uitgaande hulpvraag (ap_outbox) als bron erkennen.
 */
function helpRequestRow(noteUri) {
  if (!noteUri || typeof noteUri !== 'string') return null;
  try {
    return db.prepare('SELECT slug, actor_uri FROM ap_mentions WHERE object_uri = ? AND help_request = 1 LIMIT 1').get(noteUri) || null;
  } catch { return null; }
}

/**
 * Is deze actor guardian van deze ward?
 *
 * De WARD is de bron van waarheid over zijn eigen guardians -- onze tabel kent
 * alleen onze eigen relatie. existingGuardiansOf stelt de vraag op de goede
 * plek: hosten wij de ward, dan is het een databaselezing; woont hij elders,
 * dan komt het uit shaer:guardians op zijn actor.
 *
 * MET EEN CACHE, want dat tweede geval is een netwerkaanroep in het inbox-pad.
 * Zonder zou een vreemde onze inbox kunnen laten wachten door markeringen te
 * blijven sturen. De lokale tak raakt de cache ook, en dat kost daar niets.
 *
 * Vijf minuten is kort genoeg dat een verse guardian niet lang buiten staat, en
 * lang genoeg om herhaald bevragen te dempen. Een geweigerde markering is niet
 * verloren: de andere kant levert opnieuw af, en dan is de cache ververst.
 */
const _guardiansOfWard = new Map();   // ward-uri -> { at, set }
const GUARDIAN_CACHE_MS = 5 * 60 * 1000;
async function isGuardianOfWard(actorUri, wardUri) {
  if (!actorUri || !wardUri) return false;
  const nu = Date.now();
  const gecached = _guardiansOfWard.get(wardUri);
  if (gecached && nu - gecached.at < GUARDIAN_CACHE_MS) return gecached.set.has(actorUri);
  let lijst = [];
  try { lijst = await Guardianship.existingGuardiansOf(wardUri); } catch { lijst = []; }
  // Een MISLUKTE ophaal niet als lege lijst wegschrijven: dan zou een tijdelijk
  // onbereikbare server vijf minuten lang elke markering weigeren. Bij twijfel
  // niets onthouden en de volgende keer opnieuw kijken.
  if (Array.isArray(lijst) && lijst.length) {
    if (_guardiansOfWard.size > 500) _guardiansOfWard.clear();   // simpele begrenzing
    _guardiansOfWard.set(wardUri, { at: nu, set: new Set(lijst) });
  }
  return Array.isArray(lijst) && lijst.includes(actorUri);
}

// Mislukte dereferences kort onthouden. Mastodon herhaalt een bezorging
// dagenlang; zonder dit doet elke herhaling de fetch opnieuw, ook als die de
// vorige twintig keer niets opleverde. Dempt meteen de scherpte van misbruik.
//
// DE SLEUTEL IS DE HELE BESCHERMING (shaer-qawr). Er zijn twee soorten
// mislukking en ze zeggen iets heel verschillends:
//
//   TRANSPORTFOUT -- de note is niet op te halen. Dat is een eigenschap van de
//   note zelf en geldt voor iedereen die hem doorstuurt, dus de objId alleen is
//   de goede sleutel.
//
//   attributedTo-MISMATCH -- de bron zegt dat iemand ANDERS de auteur is. Dat
//   zegt alles over de doorstuurder en niets over de note, dus die onthouden we
//   per (note, beweerde actor).
//
// Met een enkele sleutel voor allebei was dit een censuurknop: neem de echte
// note-URI van je slachtoffer, zet er je eigen actor op dezelfde host bij en
// wijs naar een van onze publieke notes. De fetch slaagt, de mismatch volgt, en
// die note-URI stond dertig minuten op de zwarte lijst -- waarna het ECHTE
// doorgestuurde antwoord erop stukliep. Elke dertig minuten herhalen gaf
// onbeperkte, gerichte onderdrukking van een specifiek antwoord, voor een
// verzoek per keer. Nu raakt de leugenaar alleen zijn eigen ingang.
//
// Query en fragment tellen niet mee. Ze horen zelden bij de identiteit van een
// note, en met een kale URL als sleutel waren ?x=1, ?x=2 enzovoort losse
// ingangen: dan is de rem geen rem, want varieren kost niets. Zelfde reden dat
// de host in kleine letters gaat.
//
// GEEN rem per HOST, hoe verleidelijk ook: wie een handvol niet-bestaande
// URL's op een host laat mislukken zou daarmee die HELE host het zwijgen
// opleggen. Dat is een grotere versie van precies de fout die hier gerepareerd
// wordt.
const _derefMiss = new Map();
const DEREF_MISS_MS = 30 * 60 * 1000;
const derefKey = (uri, claimedActor) => {
  let basis = String(uri || '');
  try { const u = new URL(basis); basis = `${u.protocol}//${u.host.toLowerCase()}${u.pathname}`; }
  catch { /* onparseerbaar: de kale string is dan de sleutel */ }
  // Een NUL-teken als scheiding, als escape geschreven en niet als byte: het
  // kan in geen enkele URL staan, dus een actor-sleutel is nooit per ongeluk
  // als note-sleutel te lezen.
  return claimedActor ? `${basis}\u0000${claimedActor}` : basis;
};
function derefRecentlyFailed(uri, claimedActor) {
  for (const k of [derefKey(uri), derefKey(uri, claimedActor)]) {
    const t = _derefMiss.get(k);
    if (t === undefined) continue;
    if (Date.now() - t > DEREF_MISS_MS) { _derefMiss.delete(k); continue; }
    return true;
  }
  return false;
}
function noteDerefFailure(uri, claimedActor) {
  if (_derefMiss.size > 500) {   // simpele begrenzing: oudste helft eruit
    const oud = [..._derefMiss.entries()].sort((a, b) => a[1] - b[1]).slice(0, 250);
    for (const [k] of oud) _derefMiss.delete(k);
  }
  _derefMiss.set(derefKey(uri, claimedActor), Date.now());
}
// Alleen voor de toets: de aanval speelt zich af in deze twee functies, en de
// weg erheen (dereferenceForwarded) eist https en een echte fetch. De
// dienstlaag exporteert ze niet, dus het uitvoeroppervlak blijft gelijk.
export const _derefCacheForTests = { derefRecentlyFailed, noteDerefFailure };

// Een BUDGET voor dereferences die een vreemde kan uitlokken (shaer-hdyx).
// Elke ondertekende actor kan ons een doorgestuurde Create sturen, en dan halen
// wij de bron op -- zonder rem een scanner die een ander op afstand bedient.
//
// Per RIJSTROOK, niet per host: (host van de doorstuurder) naar (host van de
// bron). Om dezelfde reden als hierboven geen rem per host staat: een budget
// per bron-host kan een aanvaller opmaken, en dan zwijgen de echte
// doorgestuurde antwoorden van die hele host mee. Zo maakt een vloed alleen
// zijn eigen strook op; mastodon.social -> X merkt niets van evil.example -> X.
// Wie over zijn budget gaat krijgt een 429, en een nette server probeert het
// later opnieuw.
const DEREF_BUDGET = { perMs: 10 * 60 * 1000, max: 30 };
const DEREF_OVER_BUDGET = Symbol('deref-over-budget');
const _derefLanes = new Map();
function derefBudgetLeft(signerId, objId) {
  let lane;
  try { lane = `${new URL(signerId).host.toLowerCase()}>${new URL(objId).host.toLowerCase()}`; }
  catch { return false; }
  const nu = Date.now();
  let b = _derefLanes.get(lane);
  if (!b || nu - b.start > DEREF_BUDGET.perMs) {
    if (_derefLanes.size > 1000) {
      for (const [k, v] of _derefLanes) if (nu - v.start > DEREF_BUDGET.perMs) _derefLanes.delete(k);
    }
    b = { start: nu, n: 0 };
    _derefLanes.set(lane, b);
  }
  if (b.n >= DEREF_BUDGET.max) return false;
  b.n++;
  return true;
}
export const _derefBudgetForTests = { reset: () => _derefLanes.clear(), max: DEREF_BUDGET.max };

async function dereferenceForwarded(act, claimedActor, type, slugParam, signerId) {
  // Every exit states its reason. Five of the six used to return silently, so a
  // rejection count could not be told apart from a narrowing that closed too far
  // — and that is exactly the measurement shaer-drf is waiting for. Bounded by
  // the signer-mismatch rate (tens per hour), so this is not a noisy log.
  const skipped = (reason, detail) => {
    console.log(`[AP] inbox forwarded, skipped (${reason}):`, claimedActor, detail || '');
    return null;
  };
  if (type !== 'Create' && type !== 'Update') return skipped('not Create/Update', type);
  const o = act && act.object;
  const objId = typeof o === 'string' ? o : (o && o.id);
  if (!objId || typeof objId !== 'string' || !/^https:\/\//i.test(objId)) return skipped('no https object id', objId || '(none)');
  try {
    if (new URL(objId).host !== new URL(claimedActor).host) return skipped('host anchor', objId);   // ankereis
  } catch { return skipped('unparsable id', objId); }
  // Alleen dereferencen als het object beweert een antwoord te zijn op iets van
  // ONS (shaer-drf). Zonder die eis zijn claimedActor en object.id allebei door
  // de aanvaller gekozen en eist het host-anker alleen dat ze aan elkaar gelijk
  // zijn -- dan kan iedereen met een werkende actor ons naar elke URL sturen.
  // Doorsturen bestaat juist omdát wij in de thread zitten, dus deze eis kost
  // niets aan legitiem verkeer waarvan we de ouder kennen.
  const parent = typeof o === 'object' && o
    ? (typeof o.inReplyTo === 'string' ? o.inReplyTo : (o.inReplyTo && o.inReplyTo.id))
    : null;
  if (!knownNoteUri(parent)) return skipped('unknown inReplyTo', parent || '(none)');
  if (derefRecentlyFailed(objId, claimedActor)) return skipped('recent failure', objId);
  if (!derefBudgetLeft(signerId, objId)) {
    console.log('[AP] inbox forwarded, over budget:', signerId, '->', objId);
    return DEREF_OVER_BUDGET;
  }
  // Onbetekend eerst; tekenen alleen als terugval. Anders kan een ander ons een
  // ONDERTEKEND verzoek naar een adres van zijn keuze laten sturen -- dezelfde
  // reden als bij fetchActor sinds efe5633. En die terugval alleen als de bron
  // erom VRAAGT met een 401 of 403 (shaer-hdyx): een 404 of een document met een
  // ander id wordt door tekenen niet beter, en tekenden we dan toch, dan koos
  // de afzender nog steeds waarheen ons ondertekende verzoek ging.
  let status = 0;
  let fetched = await apGetJson(objId, (st) => { status = st; }).catch(() => null);
  let viaSigned = null;
  if (!fetched && asksForSignature(status)) {
    // NAMENS WIE (shaer-94pb). Eerst was dat slugParam, en die is null op de
    // gedeelde inbox -- precies waar doorgestuurd verkeer landt. Daarna "elke
    // lokale actor", en op PAP is dat een willekeurige gebruiker die zijn naam
    // zet onder iets wat hij niet deed. Nu: de eigen inbox, anders de eigenaar
    // van de ouderpost -- het is zijn thread -- of wie hem in zijn feed heeft.
    // Niemand? Dan op PAP niet tekenen; op een gewone Klonkt de eigenaar.
    let signers = [...new Set([slugParam, ...noteOwners(parent)].filter(Boolean))].slice(0, MAX_SIGNERS);
    if (!signers.length && !papEnabled()) signers = [anySigningSlug()].filter(Boolean);
    for (const slug of signers) {
      let st = 0;
      logSigned(slug, 'doorgestuurd antwoord', objId);
      fetched = await actingAs([slug], 'doorgestuurd antwoord', () => signedGetJson(slug, objId, (x) => { st = x; })).catch(() => null);
      if (fetched) { viaSigned = slug; break; }
      if (!asksForSignature(st)) break;
    }
  }
  const attributed = fetched && (typeof fetched.attributedTo === 'string'
    ? fetched.attributedTo
    : (fetched.attributedTo && fetched.attributedTo.id));
  if (!fetched || fetched.id !== objId) {
    noteDerefFailure(objId);
    return skipped('fetch failed', objId);
  }
  if (attributed !== claimedActor) {
    // Not a transport hiccup: the source itself says someone else wrote this.
    // Per (note, beweerde actor), nooit op de note alleen: dit zegt iets over
    // DEZE doorstuurder, en op de note alleen was het een censuurknop op de
    // note van een ander (shaer-qawr).
    noteDerefFailure(objId, claimedActor);
    return skipped('attributedTo mismatch', `${objId} claims ${attributed || '(none)'}`);
  }
  // De poort hierboven keurde de BEWERING van de afzender goed: een antwoord op
  // iets van ons. Wat de bron teruggeeft moet dat ook zijn (shaer-hdyx), anders
  // verwerken we als doorgestuurd antwoord iets dat nooit een antwoord op ons
  // was. Per (note, beweerde actor), net als hierboven: dit zegt iets over deze
  // doorstuurder, niet over de note.
  const echteOuder = typeof fetched.inReplyTo === 'string'
    ? fetched.inReplyTo
    : (fetched.inReplyTo && fetched.inReplyTo.id);
  if (echteOuder !== parent) {
    noteDerefFailure(objId, claimedActor);
    return skipped('inReplyTo mismatch', `${objId} replies to ${echteOuder || '(none)'}, claimed ${parent}`);
  }
  // Wat we ONDERTEKEND ophaalden, verwerken we alleen als de ondertekenaar
  // volgens het object zelf bij het publiek hoort (shaer-94pb) -- en dan net
  // als een aflevering: de adressering bepaalt wie het ziet. Een gemist direct
  // bericht of een antwoord voor volgers krijgt zo alsnog zijn kans.
  if (viaSigned && !signerInAudience(fetched, viaSigned)) {
    return skipped('signer not in audience', `${objId} (${noteVisibility(fetched)}, as ${viaSigned})`);
  }
  return fetched;
}

// Handle an incoming inbox POST. slugParam = null for the shared /ap/inbox.
// Waar een bewerkte note als kopie kan staan, met de sleutel van zijn rij.
// De tabelnamen komen alleen hiervandaan, nooit van de draad.
const CARD_ROWS = {
  ap_timeline: 'id = ? AND author_uri = ?',
  ap_interactions: 'object_uri = ? AND actor_uri = ?',
  // Berichten en vermeldingen (shaer-gr8l). Geen hulpvraag: die blijft bij de
  // guardian staan zoals hij gesteld is.
  ap_mentions: 'object_uri = ? AND actor_uri = ? AND IFNULL(help_request, 0) = 0',
};

/**
 * Na een bewerking de kaart opnieuw: een post kan nu naar iets anders linken.
 *
 * De kaart (linkvoorbeeld of quote) werd alleen bij binnenkomst opgehaald. Wie
 * daarna een andere YouTube-video in dezelfde post zette, zag in de Krant de
 * nieuwe video onder de titel en het plaatje van de oude (Robins melding,
 * 9-12-2026). Buiten de band, net als bij een Create: een inbox-antwoord wacht
 * nooit op een derde partij.
 *
 * Komt er geen kaart, dan verdwijnt alleen een kaart waarvan de link niet meer
 * in de post staat. Een tijdelijke hapering bij de bron mag een kaart die nog
 * klopt niet wissen.
 */
function refreshCardAfterEdit(o, author, html, tables) {
  const plain = html.replace(/&amp;/g, '&');
  resolveCard(o).then((card) => {
    for (const table of tables) {
      const where = CARD_ROWS[table];
      if (card) {
        const embed = card.column === 'embed_json' ? card.json : null;
        const quote = card.column === 'quote_json' ? card.json : null;
        db.prepare(`UPDATE ${table} SET embed_json = ?, quote_json = ? WHERE ${where}`).run(embed, quote, o.id, author);
        continue;
      }
      for (const row of db.prepare(`SELECT rowid AS rid, embed_json FROM ${table} WHERE ${where}`).all(o.id, author)) {
        let url = null;
        try { url = JSON.parse(row.embed_json || 'null')?.url || null; } catch { /* kapotte kaart: laten */ }
        if (url && !plain.includes(url)) db.prepare(`UPDATE ${table} SET embed_json = NULL WHERE rowid = ?`).run(row.rid);
      }
    }
  }).catch(() => { /* best-effort: de tekst is al bijgewerkt */ });
}

// Noemt deze post iemand van ons: als geadresseerde, in een vermelding of met een
// citaat? Dan kan hij daarom bezorgd zijn, en niet omdat wij de schrijver volgen.
function namesUs(act, o, base) {
  const ids = [act.to, act.cc, o.to, o.cc, o.tag].flat()
    .flatMap((x) => (x && typeof x === 'object' ? [x.id, x.href] : [x]));
  return [...ids, quoteHrefOf(o)].some((u) => typeof u === 'string' && (u === base || u.startsWith(`${base}/`)));
}

// De eigen inbox van een gebruiker: om hem gaat het (shaer-94pb, deel B). De
// gedeelde inbox heeft niemand; daar zet elke afleiding zijn eigen grant.
export function handleInbox(req, slugParam, preVerified = null) {
  return actingAs(slugParam ? [slugParam] : [], slugParam ? 'eigen inbox' : 'gedeelde inbox',
    () => handleInboxInner(req, slugParam, preVerified));
}
async function handleInboxInner(req, slugParam, preVerified = null) {
  const act = req.body || {};
  const type = act.type;
  // Real client IP (behind the proxy via `trust proxy`) — logged on dropped/rejected/
  // ignored inbox hits so an operator can see who is probing their fediverse inbox.
  const ip = req.ip || (req.connection && req.connection.remoteAddress) || '?';
  const base = (process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, '');
  // preVerified is ALLEEN NOG VOOR TOETSEN. De interne lus gebruikte het: tussen
  // twee actors op deze machine was er geen handtekening. Sinds 16-12 tekent de
  // lus ook (shaer-3pa), dus productie komt hier altijd met een echte.
  const verified = preVerified || await verifyRequest(req, slugParam).catch(() => null);

  // ENFORCE HTTP signatures: a data-affecting activity must be signed by the very
  // actor it claims to be. No valid signature, or signer ≠ actor → reject (no
  // forged replies/likes/follows/timeline posts). GET/discovery stays open.
  const claimedActor = typeof act.actor === 'string' ? act.actor : (act.actor && act.actor.id);
  // Wie vertrekt ontvangt niets meer, maar zijn Move en zijn Delete tellen nog.
  if (papSiteSuspended(slugParam) || papActorMuted(claimedActor)) return 404;
  // Blocked actor/domain → silently drop (202, don't reveal the block).
  if (claimedActor && isBlockedAny(claimedActor)) { console.log('[AP] inbox dropped (blocked)', claimedActor, 'from', ip); return 202; }
  const GATED = ['Create', 'Like', 'Announce', 'Follow', 'Delete', 'Undo', 'Accept', 'Reject', 'Add', 'Remove', 'Update', 'Flag', 'Offer', 'Move'];
  if (GATED.includes(type)) {
    // Een geldige handtekening van iemand anders dan de auteur is doorsturen,
    // geen vervalsing. Haal het object dan bij de bron op in plaats van het af
    // te wijzen; lukt dat niet, dan valt het door naar de weigering hieronder.
    let forwarded = null;
    if (verified && claimedActor && verified.id !== claimedActor) {
      forwarded = await dereferenceForwarded(act, claimedActor, type, slugParam, verified.id).catch(() => null);
      if (forwarded === DEREF_OVER_BUDGET) return 429;
      if (forwarded) {
        act.object = forwarded;   // de OPGEHAALDE inhoud, niet de bezorgde
        console.log('[AP] inbox forwarded, verified at the source:', type, claimedActor, 'via', verified.id);
      }
    }
    if (!forwarded && (!verified || !claimedActor || verified.id !== claimedActor)) {
      // Drie verschillende oorzaken, die eerder allemaal "unsigned/invalid"
      // heetten: geen handtekening meegestuurd, wel een handtekening maar niet
      // te verifiëren (meestal een opgeheven account waarvan de sleutel weg is),
      // of geldig ondertekend door iemand anders.
      const reden = verified ? '(signer mismatch)'
        : (req.headers && req.headers.signature) ? '(signature present, unverifiable)'
        : '(no signature)';
      console.warn('[AP] inbox REJECTED (signature)', type, claimedActor || '?', 'from', ip, reden);
      return 401;
    }
    // One answer restores everything (FEP-633c 3.6): any VERIFIED activity
    // from an actor that guards someone here restores it to active for those
    // wards and cancels any lapse running against it, before the activity is
    // even looked at. Signature-gated on purpose: an unverified claim of
    // being gran must not wake gran up.
    try {
      const ev = Guardianship.availability.oneAnswer(claimedActor, Date.now());
      if (ev.restored.length) console.log('[AP] guardian restored (one answer, 3.6):', claimedActor, '→', ev.restored.join(', '));
      for (const c of ev.cancelledLapses) console.log('[AP] lapse cancelled by an answer from its target:', c.id);
    } catch { /* availability is never load-bearing for delivery */ }
  }

  // De sleutelcache (shaer-94pb) vergeet een actor die over ZICHZELF een nieuw
  // profiel stuurt, verdwijnt of verhuist: daar kan een nieuwe sleutel bij
  // horen. Vergeten kost hooguit één ophaalactie, dus hier geen fijnere toets.
  if ((type === 'Update' || type === 'Delete' || type === 'Move') && claimedActor) {
    const oid = typeof act.object === 'string' ? act.object : (act.object && act.object.id);
    if (oid === claimedActor) forgetActorKey(claimedActor);
  }

  // De deuren die WIJ volgen (shaer-3dwr). Vóór alle andere Accept/Reject-takken:
  // een Reject van een deurabonnement is geen 'ontvolg deze actor', en een
  // Accept ervan mag geen wachtende gewone Follow openzetten.
  if ((type === 'Accept' || type === 'Reject') && DoorWatch.handleAnswer(act, claimedActor)) {
    console.log('[AP] door follow', type === 'Accept' ? 'accepted' : 'rejected', 'by', claimedActor);
    return 202;
  }
  if (type === 'Update' && act.object && typeof act.object === 'object' && act.object.type === 'shaer:Door') {
    DoorWatch.handleUpdate(act, claimedActor);
    return 202;
  }
  // Een actor die zijn eigen profiel bijwerkt (shaer-xc4g): naam en avatar in
  // onze volgers- en gevolgdlijst mee. Werd genegeerd, en zo bleef een avatar
  // staan die zijn server allang had weggegooid. Alleen over ZICHZELF: wie een
  // ander profiel aanlevert, verandert hier niets.
  if (type === 'Update' && act.object && typeof act.object === 'object' && ACTOR_TYPES.has(act.object.type)) {
    if (act.object.id === claimedActor && refreshActorDisplay(claimedActor, act.object)) {
      console.log('[AP] profiel bijgewerkt:', claimedActor);
    }
    return 202;
  }

  // FEP-633c §5.3 (modelled on the adoption offer): a gated follow forwarded to
  // the guardians as an Offer(Follow), their Accept/Reject back to the ward.
  if ((type === 'Offer' || type === 'Accept' || type === 'Reject') && act['shaer:followApproval'] === true) {
    if (await handleFollowApprovalInbox(act, slugParam)) { console.log('[AP] follow-approval', type, 'from', claimedActor); return 202; }
  }

  // FEP-633c: the adoption handshake. An Offer lands at the local ward; an
  // Accept/Reject answers an offer a local guardian sent. Anything the
  // guardianship module does not recognize falls through to the old paths.
  // An Undo of the guardianship Relationship (§3.2) is handled here too, and it
  // must be seen BEFORE the generic Undo branch below, which only knows about
  // Follow/Like/Announce and would swallow it with a 202.
  if (type === 'Offer' || type === 'Accept' || type === 'Reject' || (type === 'Undo' && Guardianship.parseUndoRelationship(act))) {
    // Every LOCAL party this activity is addressed to gets its own copy of the
    // handshake (a ward and a co-guardian may both live here). Gather candidate
    // local slugs from the inbox owner, the `to` list, and the ward.
    // MET localSlugOf en niet met slugFromActorUrl. Dat laatste knipt alleen de
    // staart van een pad af, zonder naar de HOST te kijken -- en deze uri's
    // komen uit `to` en uit de relatie, dus van de afzender. Een Offer gericht
    // aan https://elders.example/ap/users/dev leverde zo de slug "dev" op, en
    // die bestaat hier. Dan draait onze dev de afhandeling van een activiteit
    // die nooit aan hem geadresseerd was. localSlugOf eist dat de uri met onze
    // eigen basis begint en dat de site echt bestaat.
    const cand = new Set();
    if (slugParam) cand.add(slugParam);
    for (const t of (Array.isArray(act.to) ? act.to : (act.to ? [act.to] : []))) {
      if (typeof t === 'string') { const s = localSlugOf(t); if (s) cand.add(s); }
    }
    if (type === 'Offer' || type === 'Undo') {
      const rel = type === 'Undo' ? Guardianship.parseUndoRelationship(act) : Guardianship.parseRelationship(act.object);
      if (rel) { const s = localSlugOf(rel.ward); if (s) cand.add(s); }
    }
    let consumed = false;
    for (const slug of cand) {
      const gsite = db.prepare('SELECT * FROM sites WHERE slug = ?').get(slug);
      if (gsite && await Guardianship.handleGuardianshipInbox(gsite, act).catch(() => false)) consumed = true;
    }
    if (consumed) { console.log('[AP] guardianship', type, 'from', claimedActor); return 202; }
  }

  // A moderation report (Flag) about our content — store it for the targeted site's owner
  // (each Klonkt site is moderated by its own owner). Signature is enforced (GATED).
  if (type === 'Flag') {
    const objs = Array.isArray(act.object) ? act.object : (act.object ? [act.object] : []);
    const objectUris = objs.map((o) => (typeof o === 'string' ? o : (o && o.id))).filter(Boolean);
    let targetSlug = null;
    const noteIds = [];
    for (const u of objectUris) {
      const s = localSlugOf(u);             // one of OURS -- host meegewogen
      if (s) { targetSlug = targetSlug || s; continue; }
      const pid = postIdFromNoteUrl(u, base); // one of our notes?
      if (pid) noteIds.push(pid);
    }
    if (!targetSlug && noteIds.length) {
      try { const r = db.prepare('SELECT s.slug FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = ? LIMIT 1').get(noteIds[0]); if (r) targetSlug = r.slug; } catch { /* ignore */ }
    }
    if (!targetSlug) return 202; // not about us / can't tell → drop
    // Flag is GATED, so `verified` is the signer's (reporter's) actor doc already.
    try {
      storeModerationReport(targetSlug, claimedActor, verified, act.content, objectUris);
      console.log('[AP] report received for', targetSlug, 'from', claimedActor);
    } catch { /* ignore */ }
    return 202;
  }

  // FEP-7628 (DRAFT): an account moved house. Handled before Follow on purpose:
  // a Move often arrives seconds before the new actor's re-Follow wave, and the
  // swap below must not race our own outgoing Follow of the target.
  if (type === 'Move') {
    return handleMoveInbox(act, { verifiedActor: claimedActor });
  }

  if (type === 'Follow') {
    const who = typeof act.actor === 'string' ? act.actor : (act.actor && act.actor.id);
    // EERST: volgt iemand onze BIBLIOTHEEK in plaats van onze actor? (shaer-0nh)
    //
    // Een luisteraar krijgt de muziek en NIET de gewone posts -- wie zich
    // abonneert op een platenkast heeft niet om de Krant gevraagd. Vandaar een
    // eigen tabel: zolang ze daar staan kan een postbezorging ze niet per
    // ongeluk meenemen.
    //
    // De bibliotheek is openbaar (alles erin is fedi_open), dus dit accepteert
    // meteen. Er valt niets goed te keuren, en dan is wachten oneerlijk.
    // De DEUR van Playtime (shaer-ivi4): wie hierop abonneert, hoort wanneer
    // hij online komt. Alleen uit de lucht van de eigenaar (wie hem volgt of
    // wie hij volgt); de rest krijgt een Reject, zodat een opening nooit post
    // naar vreemden stuurt.
    const doorSlug = doorOwnerSlug(typeof act.object === 'string' ? act.object : (act.object && act.object.id));
    if (who && doorSlug) {
      const remote = await fetchActor(who);
      if (!remote || !remote.inbox) return 202;
      const me = actorId(base, doorSlug);
      const keys = getOrCreateKeys(doorSlug);
      const welkom = Door.inSky(doorSlug, who);
      if (welkom) {
        Door.subscribe(doorSlug, {
          actorUri: who, inbox: remote.inbox,
          sharedInbox: (remote.endpoints && remote.endpoints.sharedInbox) || null,
        });
      }
      const antwoord = {
        '@context': AP_CONTEXT,
        id: `${me}#${welkom ? 'accept' : 'reject'}-door-${Date.now()}-${rid()}`,
        type: welkom ? 'Accept' : 'Reject', actor: me, object: act,
      };
      deliver(remote.inbox, antwoord, `${me}#main-key`, keys.private_pem)
        .catch(() => { /* het abonnement staat (of niet); een mislukt antwoord verandert dat niet */ });
      console.log('[AP] door subscription from', who, '->', doorSlug, welkom ? '(in the sky)' : '(refused: not in the sky)');
      return 202;
    }
    // Het videokanaal (shaer-3y5a.4): PeerTube volgt daar, en krijgt video's en
    // geen gewone posts. Alles erin is openbaar, dus er valt niets goed te keuren.
    // Een dicht kanaal (een ward) geeft 404 en valt NIET door: dan zou dit een
    // volgverzoek aan de site zelf worden.
    const videoSite = VideoChannel.siteOfChannel(typeof act.object === 'string' ? act.object : (act.object && act.object.id));
    if (who && videoSite) {
      if (!VideoChannel.hasChannel(videoSite)) return 404;
      const remote = await fetchActor(who);
      if (!remote || !remote.inbox) return 202;
      VideoChannel.follow(videoSite.slug, { actorUri: who, inbox: remote.inbox, sharedInbox: remote.endpoints?.sharedInbox, handle: actorInfo(remote, who).handle });
      const channel = videoChannelId(base, videoSite.slug);
      VideoChannel.send(videoSite.slug, remote.inbox, { '@context': AP_CONTEXT, id: `${channel}#accept-${Date.now()}-${rid()}`, type: 'Accept', actor: channel, object: act })
        .catch((e) => console.warn('[AP] video channel Accept failed:', e.message));
      console.log('[AP] video channel follow from', who, '->', videoSite.slug);
      return 202;
    }
    const libSlug = libraryOwnerSlug(typeof act.object === 'string' ? act.object : (act.object && act.object.id));
    if (who && libSlug) {
      const remote = await fetchActor(who);
      if (!remote || !remote.inbox) return 202;
      const fi = actorInfo(remote, who);
      luisteraars.voegToe(libSlug, {
        actorUri: who, inbox: remote.inbox,
        sharedInbox: (remote.endpoints && remote.endpoints.sharedInbox) || null,
        name: fi.name, handle: fi.handle, icon: fi.icon,
      });
      const keys = getOrCreateKeys(libSlug);
      const accept = {
        '@context': AP_CONTEXT,
        id: `${actorId(base, libSlug)}#accept-library-${Date.now()}-${rid()}`,
        type: 'Accept', actor: actorId(base, libSlug), object: act,
      };
      // De volger staat er; een mislukte Accept mag dat niet omgooien. Wel
      // hardop: hier stond `keys.privatePem` (de rij heet private_pem), en een
      // stille catch verborg dat geen enkele Accept vertrok.
      deliver(remote.inbox, accept, `${actorId(base, libSlug)}#main-key`, keys.private_pem)
        .catch((e) => console.warn('[AP] library Accept delivery failed:', e.message));
      console.log('[AP] library follow from', who, '->', libSlug);
      return 202;
    }
    // slugParam is de eigenaar van een per-actor inbox; op de GEDEELDE inbox is
    // die er niet en werd de slug uit act.object geraden. Zonder hostcontrole
    // kon een Follow op andermans actor met dezelfde padstaart hier een volger
    // opleveren.
    const slug = slugParam || localSlugOf(typeof act.object === 'string' ? act.object : (act.object && act.object.id));
    if (!who || !slug) return 400;
    if (papSiteSuspended(slug)) return 404;
    const remote = await fetchActor(who);
    if (!remote || !remote.inbox) return 202; // can't reach them → drop quietly
    if (papSiteSuspended(slug)) return 404;
    const sharedInbox = (remote.endpoints && remote.endpoints.sharedInbox) || null;
    const fi = actorInfo(remote, who);   // cache display for the friends list (shaer-aa3)
    // FEP-633c §5.3: if the followed actor is a WARD (has guardians), the
    // follow is gated. A committed guardian's own Follow is auto-accepted
    // (it needs no gate); anyone else is held pending for guardian approval.
    // Free actors / normal sites have no guardians → fall through, unchanged.
    const wardGuardians = Guardianship.listGuardians(slug).map((g) => g.other_uri);
    if (wardGuardians.length && !wardGuardians.includes(who)) {
      if (act.id && Guardianship.follows.repeatPending(slug, who, act)) { console.log('[AP] Follow', who, '→ ward', slug, '(again, already with the guardians)'); return 202; }
      const followId = (typeof act.id === 'string' && act.id) || `${who}#follow-${Date.now()}-${rid()}`;
      Guardianship.follows.recordPending(slug, {
        id: followId, follower: who, inbox: remote.inbox, sharedInbox,
        name: fi.name, handle: fi.handle, icon: fi.icon, activity: act,
      });
      // FEP-633c §5.3, modelled on the guardian offer: the ward forwards the
      // gated follow to its guardians for approval. A LOCAL guardian gets a
      // push and reads /guardian directly; a REMOTE guardian gets an
      // Offer(Follow) delivered so its instance stores a copy (same distributed
      // pattern as the adoption offer). On quorum the ward returns Accept(Follow).
      const wardActor = actorId(base, slug);
      const wardKeys = getOrCreateKeys(slug);
      const followObj = { id: followId, type: 'Follow', actor: who, object: wardActor };
      // Dormancy evidence (FEP-633c 3.6.2): this decision directly addresses
      // every guardian. The ONLY admissible evidence is a request like this
      // one going unanswered; recordRequest itself skips a declared absence.
      for (const g of wardGuardians) {
        try { Guardianship.availability.recordRequest(slug, g, followId, Date.now()); } catch { /* never load-bearing */ }
      }
      for (const g of wardGuardians) {
        // Local ONLY when the guardian lives on THIS instance: slugFromActorUrl
        // ignores the host (an /ap/users/x path on a remote host is someone
        // else's actor), so also require our base + an existing local site.
        const gslug = g.startsWith(`${base}/`) ? slugFromActorUrl(g) : null;
        const isLocal = gslug && db.prepare('SELECT 1 FROM sites WHERE slug = ?').get(gslug);
        if (isLocal) {
          const L = pushLang(gslug);
          // Een volgverzoek is geen mede-voogdij. Deze push leende de tekst van
          // offer_for_ward en meldde dus een adoptie die niet gebeurde -- met de
          // volger als onderwerp. Eigen woorden, en allebei de namen erin: wie
          // er vraagt, en om wie het gaat (shaer-p729).
          pushEvent(gslug, { type: 'guardian', title: i18nT(L, 'push.n_guard_folin_t'), body: i18nT(L, 'push.n_guard_folin_b', { who: fi.name || fi.handle || i18nT(L, 'notif.someone'), ward: slug }), url: `${pushPrefix(gslug)}/guardian` });
        } else {
          fetchActor(g).then((ga) => {
            const inbox = ga && ((ga.endpoints && ga.endpoints.sharedInbox) || ga.inbox);
            if (!inbox) return;
            // wardGuardians, niet `guardians`: die naam bestaat alleen in de
            // uitgaande variant in de dienst. Hier gooide dat, en de stille catch
            // eronder hield elke Offer naar een remote guardian tegen (shaer-yn3l).
            const beslissend2 = Guardianship.gated.isDecisive(0, Guardianship.follows.followThreshold(wardGuardians.length));
            const offer = { '@context': AP_CONTEXT, id: `${wardActor}#followoffer-${Date.now()}-${rid()}`, type: 'Offer', actor: wardActor, to: [g], object: followObj, 'shaer:followApproval': true, 'shaer:decisive': beslissend2 };
            deliverWithRetry(slug, inbox, offer, `${wardActor}#main-key`, wardKeys.private_pem).catch(() => {});
          }).catch((e) => console.warn('[AP] follow offer to guardian failed:', g, e.message));
        }
      }
      console.log('[AP] Follow', who, '→ ward', slug, '(gated, awaiting guardians)');
      return 202;
    }
    // De eigenaarspoort (Robins wens, 18-8): met approve_followers aan wordt
    // een Follow niet automatisch geaccepteerd — hij wacht in dezelfde
    // wachtrij als een ward-follow, maar hier beslist de EIGENAAR, op
    // /connect. Zo kan niemand een klonkt zomaar aan een hub of ander
    // verzamelplatform hangen zonder dat de eigenaar ja heeft gezegd.
    // Wards vallen hier nooit: de guardianpoort hierboven gaat vóór.
    const ownerGate = db.prepare('SELECT approve_followers FROM sites WHERE slug = ?').get(slug);
    // Behalve als de eigenaar dat ja al gaf: [Add to HUB] op /connect geldt
    // een dag als toestemming voor een Follow van de hub. Alleen als de hub
    // hem ZELF ondertekende. Zie services/hub-invite.js.
    const alGoedgekeurd = !!(verified && verified.id === who && HubInvite.isInvited(slug, who));
    if (alGoedgekeurd) console.log('[AP] Follow', who, '→', slug, '(pre-approved via Add to HUB)');
    if (ownerGate && ownerGate.approve_followers && !alGoedgekeurd) {
      if (act.id && Guardianship.follows.repeatPending(slug, who, act, { owner: true })) { console.log('[AP] Follow', who, '→', slug, '(again, already awaiting owner approval)'); return 202; }
      const followId = (typeof act.id === 'string' && act.id) || `${who}#follow-${Date.now()}-${rid()}`;
      Guardianship.follows.recordPending(slug, {
        id: followId, follower: who, inbox: remote.inbox, sharedInbox,
        name: fi.name, handle: fi.handle, icon: fi.icon, activity: act, quorum: 'owner',
      });
      const L = pushLang(slug);
      pushEvent(slug, {
        type: 'follow',
        title: i18nT(L, 'push.n_folreq_t'),
        body: i18nT(L, 'push.n_folreq_b', { who: fi.name || fi.handle || i18nT(L, 'notif.someone') }),
        url: `${pushPrefix(slug)}/connect`,
      });
      console.log('[AP] Follow', who, '→', slug, '(awaiting owner approval)');
      return 202;
    }
    fStmts().ins.run(slug, who, remote.inbox, sharedInbox, fi.name, fi.handle, fi.icon);
    try { fStmts().updDisp.run(fi.name, fi.handle, fi.icon, slug, who); } catch { /* best effort */ }
    { const L = pushLang(slug); pushEvent(slug, { type: 'follow', title: i18nT(L, 'push.n_follow_t'), body: i18nT(L, 'push.n_follow_b', { who: fi.name || fi.handle || i18nT(L, 'notif.someone') }), url: `${pushPrefix(slug)}/connect` }); }
    const me = actorId(base, slug);
    const keys = getOrCreateKeys(slug);
    const accept = { '@context': AP_CONTEXT, id: `${me}#accept-${Date.now()}-${rid()}`, type: 'Accept', actor: me, object: act };
    deliver(remote.inbox, accept, `${me}#main-key`, keys.private_pem).catch((e) => console.warn('[AP] Accept delivery failed:', e.message));
    // Auto-backfill: send our recent posts as Create so the instance has our history
    // (Mastodon doesn't fetch history on follow). ONCE PER REMOTE INSTANCE only —
    // Mastodon dedupes notes per-instance, so re-filling an instance that already has
    // a follower of ours is wasted work (and won't re-populate the new follower's
    // timeline anyway). Deliver to the shared inbox (instance-level) when present.
    // Sync insert+check (no await between) → no interleave race with concurrent Follows.
    const instanceFilled = sharedInbox &&
      db.prepare('SELECT 1 FROM ap_followers WHERE slug = ? AND shared_inbox = ? AND actor_uri != ? LIMIT 1')
        .get(slug, sharedInbox, who);
    if (!instanceFilled) {
      backfillNewFollower(base, slug, sharedInbox || remote.inbox).catch(() => { /* best-effort */ });
    }
    console.log('[AP] Follow', who, '→', slug, verified ? '(sig ok)' : '(sig unverified)');
    return 202;
  }
  // Een luisteraar die weggaat, hoort meteen weg te zijn.
  if (type === 'Undo' && act.object && act.object.type === 'Follow') {
    const doel = typeof act.object.object === 'string' ? act.object.object : (act.object.object && act.object.object.id);
    const libSlug = libraryOwnerSlug(doel);
    const wie = typeof act.actor === 'string' ? act.actor : (act.actor && act.actor.id);
    const deurSlug = doorOwnerSlug(doel);
    if (deurSlug && wie) {
      if (Door.unsubscribe(deurSlug, wie)) console.log('[AP] door unsubscribe from', wie, '->', deurSlug);
      return 202;
    }
    const videoSite = VideoChannel.siteOfChannel(doel);
    if (videoSite && wie) {
      if (VideoChannel.unfollow(videoSite.slug, wie)) console.log('[AP] video channel unfollow from', wie, '->', videoSite.slug);
      return 202;
    }
    if (libSlug && wie && luisteraars.verwijder(libSlug, wie)) {
      console.log('[AP] library unfollow from', wie, '->', libSlug);
      return 202;
    }
  }

  if (type === 'Undo' && act.object) {
    const who = typeof act.actor === 'string' ? act.actor : (act.actor && act.actor.id);
    const ot = act.object.type;
    if (ot === 'Follow') {
      const obj = act.object.object;
      const target = typeof obj === 'string' ? obj : obj?.id;
      const slug = slugFromActorUrl(target);
      const originalActor = typeof act.object.actor === 'string' ? act.object.actor : act.object.actor?.id;
      if (!who || !slug || target !== actorId(base, slug) || (slugParam && slugParam !== slug) || (originalActor && originalActor !== who)) return 202;
      if (typeof act.object.id === 'string' && Guardianship.follows.withdrawPendingFollow(act.object.id, slug, who)) {
        console.log('[AP] Follow retracted', who, '→', slug);
      } else {
        fStmts().del.run(slug, who);
        console.log('[AP] Unfollow', who, '→', slug);
      }
      return 202;
    }
    if (ot === 'Like' || ot === 'Announce') {
      const tgt = act.object.object;
      const tgtId = typeof tgt === 'string' ? tgt : (tgt && tgt.id);
      const pid = postIdFromNoteUrl(tgtId, base);
      if (who && pid) { iStmts().delLA.run(ot.toLowerCase(), pid, who); console.log('[AP] Undo', ot, who, '→', pid); }
      // Een boost van iemand die we volgen, van een bericht van elders (shaer-ql9n):
      // die bleef in de Krant staan nadat hij hem had ingetrokken.
      if (who && ot === 'Announce' && tgtId) {
        // Zijn naam zoals we die bij het opslaan van de boost ook bepaalden, en
        // zoals hij in de volglijst staat; meestal zijn die gelijk.
        const handles = new Set([actorInfo(verified, who).handle,
          ...db.prepare('SELECT handle FROM ap_following WHERE actor_uri = ? AND handle IS NOT NULL').pluck().all(who)]);
        const n = [...handles].reduce((sum, handle) => sum + dropBoosts(handle, tgtId), 0);
        if (n) console.log('[AP] boost ingetrokken', who, '→', tgtId);
      }
      return 202;
    }
    return 202;
  }

  const actorUri = typeof act.actor === 'string' ? act.actor : (act.actor && act.actor.id);
  const resolveActor = async (uri) => ((verified && verified.id === uri) ? verified : await fetchActor(uri).catch(() => null));
  // Our OWN activity is already stored via ap_outbox: don't store it twice.
  // "Our own" means THIS inbox's owner, not "anyone who happens to live on this
  // machine". The old reading dropped every activity between two sites on one
  // instance, so a note from a co-located guardian to its ward was accepted
  // with a 202 and then quietly thrown away: no mention, no away, no help
  // request. Neighbours are not us (Robins regel, 29-7: on this machine
  // everything behaves as if every Klonkt were somewhere else).
  const isLocalActor = !!(actorUri && slugParam && actorUri === actorId(base, slugParam));

  // Inbound reply: a Create whose object replies to one of our notes (post OR comment).
  if (type === 'Create' && act.object && TIJDLIJN_SOORTEN.has(act.object.type)) {
    const o = act.object;
    // A poll ballot: a Note carrying a `name` (the chosen option) inReplyTo one of OUR poll
    // posts. Record it (deduped per actor) BEFORE the reply logic so a vote is never stored
    // as a comment. recordPollBallot returns handled=false only if the target isn't a poll.
    if (o.name && o.inReplyTo && actorUri && !isLocalActor) {
      const seg = postIdFromNoteUrl(o.inReplyTo, base);
      if (seg && localPostExists(seg)) {
        const rec = recordPollBallot(seg, actorUri, o.name);
        if (rec.handled) { console.log('[AP] poll vote', actorUri, '→', seg); return 202; }
      }
    }
    const tgt = findThreadTarget(o.inReplyTo, base);
    // Van wie de post is. Op een server met meer mensen is "een antwoord bij ons"
    // niet hetzelfde als "een antwoord aan jou" (shaer-wy1c): wie er verder in
    // genoemd wordt hoort het hieronder ook nog.
    const postOwner = tgt ? db.prepare('SELECT s.slug FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = ?').get(tgt.post_id)?.slug : null;
    const ownPost = !!postOwner && postOwner === localSlugOf(actorUri);   // staat al in ap_outbox
    if (tgt && actorUri && !isLocalActor && !ownPost) {
      const ai = actorInfo(await resolveActor(actorUri), actorUri);
      const html = HtmlSanitizerService.sanitize(o.content || '');
      if (isRejectedObject(o.id)) { console.log('[AP] reply skipped (tombstoned)', o.id); return 202; }
      iStmts().ins.run('reply', tgt.post_id, o.id || '', actorUri, ai.name, ai.handle, ai.url, ai.icon, html, o.published || null, tgt.parent_uri, noteVisibility(o), extractEmojiTags(o.tag), emojiJsonOf(ai.emojis));
      console.log('[AP] reply', actorUri, '→', tgt.post_id);
      // A reply is a post too: Berichten renders it the way de Krant renders a
      // timeline row, so it needs the same media and the same quote/preview card.
      {
        const where = 'kind = ? AND post_id = ? AND actor_uri = ? AND object_uri = ?';
        const key = ['reply', tgt.post_id, actorUri, o.id || ''];
        const mj = mediaFromNote(o);
        if (mj && mj !== '[]') { try { db.prepare(`UPDATE ap_interactions SET media_json = ? WHERE ${where}`).run(mj, ...key); } catch { /* ignore */ } }
        resolveCard(o).then((c) => {
          if (!c) return;
          const col = c.column === 'quote_json' ? 'quote_json' : 'embed_json';   // never a value from the wire
          try { db.prepare(`UPDATE ap_interactions SET ${col} = ? WHERE ${where}`).run(c.json, ...key); } catch { /* ignore */ }
        }).catch(() => { /* best-effort */ });
      }
      {
        // Private (followers/direct) replies push as a DM ping WITHOUT content
        // (the push service should never carry private text, design decision);
        // public replies carry a short snippet.
        const ctx = pushPostCtx(tgt.post_id);
        const vis = noteVisibility(o);
        const priv = vis === 'direct' || vis === 'followers';
        if (ctx) {
          const L = pushLang(ctx.site);
          const who = ai.name || ai.handle || i18nT(L, 'notif.someone');
          if (priv) pushEvent(ctx.site, { type: 'dm', title: i18nT(L, 'push.n_dm_t'), body: i18nT(L, 'push.n_dm_b', { who }), url: `${pushPrefix(ctx.site)}/messages` });
          else pushEvent(ctx.site, { type: 'reply', title: i18nT(L, 'push.n_reply_t', { title: ctx.title }), body: `${who}: ${HtmlSanitizerService.toPlainText(html).slice(0, 90)}`, url: ctx.url });
        }
      }
    }
    // Home timeline (client): a top-level post from an account we follow.
    if (!tgt && actorUri && !isLocalActor && belongsInTimeline(o)) {
      let subs = []; try { subs = db.prepare(`SELECT slug, auto_boost, status FROM ap_following f WHERE actor_uri = ? AND ${papSiteVisible('f.slug')}`).all(actorUri); } catch { /* table may not exist yet */ }
      // Staat ons verzoek bij hem nog open, dan zegt deze bezorging dat het is
      // aangenomen (shaer-jyon). Alleen als het niet anders kan: door hemzelf
      // bezorgd, zonder ons te noemen, en zeker voor wie van ons. Op de gedeelde
      // inbox kan een buurman die hem wel volgt de reden zijn.
      if (verified?.id === actorUri && !namesUs(act, o, base)) {
        const wie = slugParam ? subs.find((s) => s.slug === slugParam) : (subs.length === 1 ? subs[0] : null);
        if (wie?.status === 'pending') acceptByDelivery(wie.slug, actorUri);
      }
      if (subs.length) {
        const ai = actorInfo(await resolveActor(actorUri), actorUri);
        const { html, atts: _atts, url: _url } = timelineFields(o);
        const media = JSON.stringify(_atts);
        const poll = parsePoll(o); // a Question (fediverse poll) → cache its options/counts
        // "Feature" = show in the Cirkel (local only). We do NOT auto-Announce
        // incoming posts to the fediverse — that flooded followers. Boosting to the
        // fediverse is only ever a deliberate, manual per-post action (the 🔁 on
        // the timeline).
        for (const s of subs) {
          tlStmts().ins.run(o.id, s.slug, actorUri, ai.name, ai.handle, ai.icon, ai.url, html, _url, o.published || null, media, o.sensitive ? 1 : 0, contentWarning(o), noteVisibility(o));
          // FEP-633c §2.2: register the ward hint on the stored object (no action yet).
          if (Guardianship.objectHasGuardians(o)) { try { db.prepare('UPDATE ap_timeline SET has_guardians = 1 WHERE id = ? AND slug = ?').run(o.id, s.slug); } catch { /* ignore */ } }
          // FEP-9098: keep the note's custom-emoji tags so the C2S inbox read can serve them.
          { const ej = extractEmojiTags(o.tag); if (ej) { try { db.prepare('UPDATE ap_timeline SET emoji_json = ? WHERE id = ? AND slug = ?').run(ej, o.id, s.slug); } catch { /* ignore */ } } }
          storeAuthorEmoji(o.id, s.slug, ai);   // custom-emoji display name for the byline

          // FEP-e232 + FEP-044f: keep the note's object-link/quote tags for the same read.
          { const lj = extractLinkJson(o); if (lj) { try { db.prepare('UPDATE ap_timeline SET link_json = ? WHERE id = ? AND slug = ?').run(lj, o.id, s.slug); } catch { /* ignore */ } } }
          if (poll) { try { db.prepare('UPDATE ap_timeline SET poll_json = ? WHERE id = ? AND slug = ?').run(JSON.stringify(poll), o.id, s.slug); } catch { /* ignore */ } }
        }
        // FEP-044f embedded quote card: resolve the quoted post out of band so
        // the inbox response is not blocked on a remote fetch. Best-effort.
        if (quoteHrefOf(o)) {
          const slugs = subs.map((s) => s.slug);
          resolveQuote(o).then((qj) => {
            if (!qj) return;
            for (const sl of slugs) { try { db.prepare('UPDATE ap_timeline SET quote_json = ? WHERE id = ? AND slug = ?').run(qj, o.id, sl); } catch { /* ignore */ } }
          }).catch(() => { /* best-effort */ });
        } else if (o.type !== 'Video') {   // de links onder een video zijn niet waar hij over gaat
          // No fediverse quote: try an EXTERNAL embed (oEmbed / known provider),
          // thumbnail-only. Also out of band, and stored for everyone; the gate
          // that decides who may SEE it is applied at serve time (§5.3-style
          // gated feature, see the inbox read).
          const slugs = subs.map((s) => s.slug);
          resolveExternalEmbed(o.content).then((ej) => {
            if (!ej) return;
            for (const sl of slugs) { try { db.prepare('UPDATE ap_timeline SET embed_json = ? WHERE id = ? AND slug = ?').run(ej, o.id, sl); } catch { /* ignore */ } }
          }).catch(() => { /* best-effort */ });
        }
        console.log('[AP] timeline +', actorUri, 'x' + subs.length);
      }
    }
    // Een ANTWOORD van iemand die we volgen: bewaar de URI (shaer-e9g). Zo'n
    // bericht komt hier gewoon binnen, ondertekend door de schrijver zelf, maar
    // belongsInTimeline houdt het uit de Krant en daarna raakten we het kwijt.
    // Kwam er later een doorgestuurd antwoord OP dat bericht, dan kenden we de
    // ouder niet en wezen we het af -- terwijl we hem wel degelijk hadden gehad.
    // Er verandert niets aan wat we tonen of van vreemden aannemen: de schrijver
    // moet iemand zijn die je zelf bent gaan volgen.
    if (!tgt && actorUri && !isLocalActor && o.id && o.inReplyTo && noteVisibility(o) !== 'direct' && isFollowedActor(actorUri)) {
      rememberNoteUri(o.id);
    }
    // Mentioned: store a mention notification for each of our actors named in the Mention
    // tags, except the owner of the post this replies to -- they got it above, as a reply.
    // Requires our own base prefix on the tag href — /ap/users/<slug> on a REMOTE host is
    // someone else's actor, not ours.
    // Een markering op een hulpvraag (shaer-lgo): een mede-guardian laat weten
    // dat hij ernaar kijkt, of dat het is afgehandeld. Gewone directe note met
    // een shaer:-markering, net als de zwaai -- dus die komt hier langs. VOOR de
    // mention-opslag, want dit is staat en geen bericht om te bewaren; de ward
    // krijgt hem wel als bericht te lezen, en dat gebeurt hieronder.
    if (!tgt && actorUri && !isLocalActor) {
      const mark = Guardianship.help.parseMarker(o);
      if (mark) {
        // WIE MAG DIT (shaer-gt70). Hier stond alleen "de actor is niet lokaal",
        // en dat is geen poort: elke ondertekende actor die de URI van een
        // hulpvraag kende kon hem op 'handled' zetten. Afgehandeld kent geen
        // terugdraai en de vraag verdwijnt daarna uit de teller van ELKE
        // guardian -- een vreemde kon dus de noodknop van een kind uitzetten.
        //
        // Ondertekening zegt WIE, niet OF HET MAG. Die tweede laag stond er niet.
        //
        // DE WARD IS DE BRON VAN WAARHEID over wie zijn guardians zijn; onze
        // eigen tabel kent alleen ONZE relatie. existingGuardiansOf stelt die
        // vraag op de goede plek: lokaal opzoeken als wij de ward hosten,
        // anders shaer:guardians van zijn actor.
        //
        // En WELKE ward dat is komt uit onze EIGEN administratie -- de
        // hulpvraag zoals wij hem opsloegen -- nooit uit wat de afzender
        // beweert. Kennen we die hulpvraag niet, dan is er niets te markeren.
        const vraag = helpRequestRow(mark.noteUri);
        if (!vraag) {
          console.warn('[AP] help-markering voor een onbekende hulpvraag, genegeerd:', actorUri, '→', mark.noteUri);
        } else if (!(await isGuardianOfWard(actorUri, vraag.actor_uri))) {
          console.warn('[AP] help-markering van iemand die geen guardian van deze ward is, geweigerd:', actorUri, '→', mark.noteUri);
        } else {
          const ai = actorInfo(await resolveActor(actorUri).catch(() => null), actorUri);
          Guardianship.help.record(mark.noteUri, actorUri, mark.kind, ai && ai.handle);
          // Het paneel dat de hulpvraag HOUDT wordt gewekt, en dat is
          // `vraag.slug`. Hier stond `slug`, en die bestaat in deze scope niet:
          // de markering werd vastgelegd en daarna gooide de handler een
          // ReferenceError, dus het paneel hoorde het nooit en de rest van de
          // verwerking van deze activiteit viel weg. Gemeten, niet geredeneerd.
          // slugParam zou hier ook fout zijn: op de gedeelde inbox is die null.
          wakeGuardian(vraag.slug);   // een mede-guardian pakte iets op: het paneel hoort het meteen
          console.log('[AP] help', mark.kind, actorUri, '→', mark.noteUri);
        }
      }
    }
    if (actorUri && !isLocalActor && o.id) {
      const slugs = localMentionSlugs(o.tag, base).filter((s) => s !== postOwner && s !== localSlugOf(actorUri));
      if (slugs.length) {
        const ai = actorInfo(await resolveActor(actorUri), actorUri);
        const html = HtmlSanitizerService.sanitize(o.content || '');
        // FEP-633c 5.2.1: a ward's call for help rides a direct mention; the
        // flag is stored so the Guardian PWA's message centre can list it.
        const help = Guardianship.isHelpRequest(o);
        const wave = Guardianship.isWave(o);
        const hasG = Guardianship.objectHasGuardians(o);   // §2.2 hint, register-only
        // FEP-633c 3.6.1: a guardian declares itself away to its ward, on the
        // same direct note the mention below stores (so the kid also reads it
        // as an ordinary message). Recorded only from an actual guardian of
        // the addressed ward, and only with an end: an absence without an end
        // is logged and dropped, never guessed.
        if (Guardianship.availability.isAway(o)) {
          const until = Guardianship.availability.parseEndTime(o.endTime);
          for (const slug of slugs) {
            const isG = (() => { try { return Guardianship.listGuardians(slug).some((g) => g.other_uri === actorUri); } catch { return false; } })();
            if (!isG) continue;
            if (!until || until <= Date.now()) { console.warn('[AP] away without a (future) end ignored (3.6.1):', actorUri, '→', slug); continue; }
            Guardianship.availability.declareAway(slug, actorUri, until);
            console.log('[AP] guardian declared away (3.6.1):', actorUri, '→', slug, 'until', new Date(until).toISOString());
          }
        }
        // Een kind dat zelf om een poort vraagt (shaer-8ru). Zelfde weg als de
        // afwezigheidsmelding: een gewone directe note met een shaer:-markering,
        // per genoemde ontvanger afgehandeld.
        //
        // ALLEEN VAN EEN EIGEN WARD. Een verzoek van een vreemde is geen vraag
        // maar een onbekende die iets over jouw instellingen wil zeggen -- dat
        // hoort in geen enkele lijst te belanden waar een guardian op afgaat.
        {
          const req = Guardianship.gatereq.parseRequest(o);
          if (req) {
            for (const slug of slugs) {
              const mijn = (() => { try { return Guardianship.listWards(slug).some((w) => w.other_uri === actorUri); } catch { return false; } })();
              if (!mijn) { console.warn('[AP] gate request from someone who is not our ward, ignored:', actorUri, '→', slug); continue; }
              Guardianship.gatereq.record(slug, actorUri, req.feature, o.id);
              wakeGuardian(slug);   // het kind vroeg om een poort
              console.log('[AP] gate request', req.feature, actorUri, '→', slug);
            }
          }
        }
        for (const slug of slugs) {
          try {
            // De OUDER gaat mee (Robins melding, 26-8). Hij stond nergens in
            // deze rij, dus een antwoord binnen een gesprek kwam bij de client
            // aan alsof het een gesprek begon: de app kan een keten alleen
            // teruglopen langs inReplyTo, en die was leeg.
            //
            // Alleen een http(s)-adres, langs dezelfde poort als `url`: een
            // inReplyTo komt van een vreemde en mag geen ander schema
            // binnensmokkelen. AS2 staat een string of een object toe, dus
            // allebei uitpakken -- alleen de string erkennen zou hetzelfde gat
            // laten voor iedereen die de objectvorm stuurt.
            const ouder = safeUrl(typeof o.inReplyTo === 'string' ? o.inReplyTo : (o.inReplyTo && o.inReplyTo.id)) || null;
            // WIE ER NOG MEER BIJ WAS (shaer-mbji). De afzender plus iedere
            // persoon in to/cc, zonder ons. Zonder dit wist een bericht van
            // Anna aan jou en Ben niet meer dat Ben erbij was, en kwam het
            // alleen in het gesprek met Anna terecht.
            //
            // ALLEEN VOOR EEN DIRECT BERICHT. Deze tabel draagt ook publieke
            // posts die ons noemen, en een openbare post aan jou en Ben is geen
            // besloten gesprek met z'n drieën -- dat zou een groep verzinnen
            // die niemand begon. Die blijft bij zijn afzender, zoals altijd.
            const vis = noteVisibility(o);
            const ander = vis === 'direct'
              ? ConversationKey.participantsOf(o, actorUri, actorId(base, slug))
              : [actorUri];
            const conv = ConversationKey.conversationKey(ander) || actorUri;
            const r = db.prepare(`INSERT OR IGNORE INTO ap_mentions (slug, object_uri, note_url, actor_uri, actor_name, actor_handle, actor_icon, actor_url, content, published, in_reply_to, help_request, wave, has_guardians, emoji_json, actor_emoji_json, media_json, conv, participants, context, visibility, created_at)
                                  VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,${NU_ISO})`)
              .run(slug, o.id, safeUrl(o.url) || null, actorUri, ai.name, ai.handle, ai.icon, ai.url, html, o.published || null, ouder, help ? 1 : 0, wave ? 1 : 0, hasG ? 1 : 0,
                extractEmojiTags(o.tag), emojiJsonOf(ai.emojis), mediaFromNote(o),
                conv, JSON.stringify(ander), ConversationKey.contextOf(o), vis);
            if (r.changes) {
              // The quote / link-preview card resolves out of band (a remote
              // fetch), exactly as it does for a timeline post, so the inbox
              // answer is never blocked on it.
              resolveCard(o).then((c) => {
                if (!c) return;
                const col = c.column === 'quote_json' ? 'quote_json' : 'embed_json';   // never a value from the wire
                try { db.prepare(`UPDATE ap_mentions SET ${col} = ? WHERE slug = ? AND object_uri = ?`).run(c.json, slug, o.id); } catch { /* ignore */ }
              }).catch(() => { /* best-effort */ });
              console.log('[AP] mention', actorUri, '→', slug, help ? '(help request)' : '');
              const priv = vis === 'direct' || vis === 'followers';
              const L = pushLang(slug);
              const who = ai.name || ai.handle || i18nT(L, 'notif.someone');
              // Same privacy rule as replies: private mentions push without content.
              // A help request pushes as its own alert type, aimed at the
              // Guardian PWA's message centre.
              if (help) pushEvent(slug, { type: 'help', title: i18nT(L, 'push.n_help_t'), body: i18nT(L, 'push.n_help_b', { who }), url: '/guardian' });
              else if (priv) pushEvent(slug, { type: 'dm', title: i18nT(L, 'push.n_dm_t'), body: i18nT(L, 'push.n_dm_b', { who }), url: `${pushPrefix(slug)}/messages` });
              else pushEvent(slug, { type: 'reply', title: i18nT(L, 'push.n_mention_t'), body: `${who}: ${HtmlSanitizerService.toPlainText(html).slice(0, 90)}`, url: `${pushPrefix(slug)}/messages` });
            }
          } catch { /* ignore */ }
        }
      }
    }
    return 202;
  }
  // A remote post we cached was edited upstream → refresh our cached copy. This is the
  // push-based edit-sync that keeps the Cirkel/timeline fresh without polling (selfHeal
  // does it on a version bump; this does it live). Scope to the SIGNING actor so B can't
  // edit A's note (the signature gate guarantees claimedActor == the verified signer).
  // Een PeerTube-video (shaer-t5o8). Het account tekent, ook als wij hem onder het
  // kanaal tonen (also_by). PeerTube stuurt dit bij elke paar kijkers, honderden
  // keren per week: alleen schrijven als er iets te zien valt.
  if (type === 'Update' && act.object?.type === 'Video' && typeof act.object.id === 'string') {
    const o = act.object;
    const { html, atts, url } = timelineFields(o);
    const row = [html, JSON.stringify(atts), o.sensitive ? 1 : 0, contentWarning(o), url];
    const changed = db.prepare(`UPDATE ap_timeline SET content = ?, media_json = ?, nsfw = ?, cw = ?, url = COALESCE(?, url)
      WHERE id = ? AND (author_uri = ? OR also_by = ?) AND (content IS NOT ? OR media_json IS NOT ? OR COALESCE(nsfw, 0) IS NOT ? OR cw IS NOT ?)`)
      .run(...row, o.id, claimedActor, claimedActor, ...row.slice(0, 4)).changes;
    if (changed) console.log('[AP] timeline update', claimedActor, '→', o.id);
    return 202;
  }
  if (type === 'Update' && act.object && (act.object.type === 'Note' || act.object.type === 'Article' || act.object.type === 'Question')) {
    const o = act.object;
    if (o.id && claimedActor) {
      const html = HtmlSanitizerService.sanitize(o.content || '');
      const media = mediaFromNote(o);
      // De tekst van VOOR deze Update, om te weten of hij veranderde. Een
      // peiling stuurt een Update bij elke stem, en dan hoeft de kaart niet
      // opnieuw over het netwerk.
      const before = {};
      for (const table of Object.keys(CARD_ROWS)) {
        try { before[table] = db.prepare(`SELECT content FROM ${table} WHERE ${CARD_ROWS[table]} LIMIT 1`).get(o.id, claimedActor)?.content; } catch { /* ignore */ }
      }
      try {
        // Refresh url too (COALESCE keeps the old one if the Update omits it): a remote slug
        // rename keeps the same AP id but changes the human url, so without this the cached
        // post would keep linking to the old, now-dead URL.
        const r = db.prepare('UPDATE ap_timeline SET content = ?, media_json = ?, nsfw = ?, cw = ?, url = COALESCE(?, url) WHERE id = ? AND author_uri = ?')
          .run(html, media, o.sensitive ? 1 : 0, contentWarning(o), o.url || null, o.id, claimedActor);
        if (r.changes) console.log('[AP] timeline update', claimedActor, '→', o.id);
        // A poll's Update carries the fresh vote counts / closed state. Refresh per-row so each
        // site keeps its own `voted` state while the counts/closed update to the new totals.
        const poll = parsePoll(o);
        if (poll) {
          const rows = db.prepare('SELECT rowid AS rid, poll_json FROM ap_timeline WHERE id = ? AND author_uri = ?').all(o.id, claimedActor);
          const upd = db.prepare('UPDATE ap_timeline SET poll_json = ? WHERE rowid = ?');
          for (const rw of rows) {
            let voted = null; try { voted = rw.poll_json ? (JSON.parse(rw.poll_json).voted || null) : null; } catch { /* ignore */ }
            upd.run(JSON.stringify({ ...poll, voted }), rw.rid);
          }
        }
      } catch { /* ignore */ }
      // If this note is a cached fediverse reply on one of our posts, refresh its text too.
      try { db.prepare('UPDATE ap_interactions SET content = ? WHERE object_uri = ? AND actor_uri = ?').run(html, o.id, claimedActor); } catch { /* ignore */ }
      // En een bericht of vermelding aan ons (shaer-gr8l): die bleef de oude
      // tekst houden, dus een bewerkt bericht was alleen bij de schrijver bewerkt.
      try {
        db.prepare(`UPDATE ap_mentions SET content = ?, media_json = ?, emoji_json = ? WHERE ${CARD_ROWS.ap_mentions}`)
          .run(html, media, extractEmojiTags(o.tag), o.id, claimedActor);
      } catch { /* ignore */ }
      const edited = Object.keys(CARD_ROWS).filter((table) => before[table] !== undefined && before[table] !== html);
      if (edited.length) refreshCardAfterEdit(o, claimedActor, html, edited);
    }
    return 202;
  }
  if (type === 'Like' || type === 'Announce') {
    const tgt = act.object;
    const objUrl = typeof tgt === 'string' ? tgt : (tgt && tgt.id);
    const pid = postIdFromNoteUrl(objUrl, base);
    if (pid && actorUri && !isLocalActor && localPostExists(pid)) {
      // A boost/like of a non-public post is dropped, not stored: nobody
      // outside the audience should even hold it (shaer-tqc hardening).
      const vp = db.prepare('SELECT fan_only, ap_visibility FROM posts WHERE id = ?').get(pid);
      if (vp && (vp.fan_only || vp.ap_visibility === 'direct' || vp.ap_visibility === 'friends')) {
        console.log('[AP] dropped', type, 'on non-public post', pid);
        return;
      }
      const ai = actorInfo(await resolveActor(actorUri), actorUri);
      iStmts().ins.run(type.toLowerCase(), pid, '', actorUri, ai.name, ai.handle, ai.url, ai.icon, null, null, null, noteVisibility(act), null, emojiJsonOf(ai.emojis));
      console.log('[AP]', type === 'Like' ? 'like' : 'boost', actorUri, '→', pid);
      {
        const ctx = pushPostCtx(pid);
        if (ctx) {
          const L = pushLang(ctx.site);
          const who = ai.name || ai.handle || i18nT(L, 'notif.someone');
          if (type === 'Like') pushEvent(ctx.site, { type: 'like', title: i18nT(L, 'push.n_like_t'), body: i18nT(L, 'push.n_like_b', { who, title: ctx.title }), url: ctx.url });
          else pushEvent(ctx.site, { type: 'boost', title: i18nT(L, 'push.n_boost_t'), body: i18nT(L, 'push.n_boost_b', { who, title: ctx.title }), url: ctx.url });
        }
      }
    } else if (type === 'Announce' && objUrl && actorUri && !isLocalActor) {
      // A boost FROM an account we follow, of a REMOTE post → show it in the News feed.
      // We only STORE it for display; we NEVER auto-Announce it onward (anti-feedback-loop:
      // re-announcing an incoming Announce would cascade boosts across the network).
      let subs = []; try { subs = db.prepare(`SELECT slug FROM ap_following f WHERE actor_uri = ? AND ${papSiteVisible('f.slug')}`).all(actorUri); } catch { /* table may not exist */ }
      if (subs.length) {
        const volgers = subs.map((x) => x.slug);
        const bn = await fetchNoteAP(objUrl, { signers: volgers, reden: 'boost' });
        // Een PeerTube-KANAAL plaatst niet, het kondigt zijn eigen video aan
        // (shaer-t5o8). Dat is geen boost: het is zijn nieuwe video.
        if (bn && bn !== 404 && bn.type === 'Video' && makersOf(bn).includes(actorUri)) {
          if (storeOwnVideo(bn, actorUri, actorInfo(await resolveActor(actorUri), actorUri), volgers)) console.log('[AP] timeline +', actorUri, 'x' + subs.length);
          return 202;
        }
        if (bn && bn !== 404 && ['Note', 'Article', 'Video'].includes(bn.type) && bn.id) {
          const origUri = actorUriOf(bn.attributedTo);
          if (papActorSuspended(origUri)) return 202;
          // Block completeness: even if you follow the booster, drop a boost whose ORIGINAL
          // author is blocked — otherwise a block is bypassed via someone else's boost.
          if (origUri && isBlockedAny(origUri)) { console.log('[AP] timeline boost dropped (blocked origin)', origUri, 'via', actorUri); return 202; }
          // De auteur van de geboostte post kennen we vaak niet; ook die haalt
          // de volger op als zijn server om een handtekening vraagt (shaer-94pb).
          const oai = actorInfo((verified && verified.id === origUri)
            ? verified
            : await actingAs(volgers, 'boost-auteur', () => fetchActor(origUri, { asSlug: volgers, reason: 'boost-auteur' })).catch(() => null), origUri);
          const video = bn.type === 'Video' ? timelineFields(bn) : null;
          const html = video ? video.html : HtmlSanitizerService.sanitize(bn.content || '');
          const media = video ? JSON.stringify(video.atts) : mediaFromNote(bn);
          const booster = actorInfo(await resolveActor(actorUri), actorUri);
          for (const s of subs) {
            // published = now → the boost shows as fresh activity at the top (Mastodon shows
            // reblogs at reblog-time, not the original's date). INSERT OR IGNORE: if we already
            // have the note (e.g. we also follow the author), keep it and DON'T relabel it.
            let inserted = false;
            try { const r = tlStmts().ins.run(bn.id, s.slug, origUri || '', oai.name, oai.handle, oai.icon, oai.url, html, video ? video.url : bn.url || null, new Date().toISOString(), media, bn.sensitive ? 1 : 0, contentWarning(bn), noteVisibility(bn)); inserted = r.changes > 0; } catch { /* ignore */ }
            if (inserted) { try { db.prepare('UPDATE ap_timeline SET reblog_name = ?, reblog_handle = ?, reblog_icon = ?, reblog_emoji_json = ? WHERE slug = ? AND id = ?').run(booster.name, booster.handle, booster.icon, (booster.emojis && Object.keys(booster.emojis).length) ? JSON.stringify(booster.emojis) : null, s.slug, bn.id); } catch { /* ignore */ } }
            storeAuthorEmoji(bn.id, s.slug, oai);   // custom-emoji display name for the byline
            // A boost carries the same renderable tags as a Create: capture the
            // note's content emojis (FEP-9098) and object links / quote (FEP-e232/
            // 044f) so boosted posts render like any other, not as raw shortcodes.
            { const ej = extractEmojiTags(bn.tag); if (ej) { try { db.prepare('UPDATE ap_timeline SET emoji_json = ? WHERE id = ? AND slug = ?').run(ej, bn.id, s.slug); } catch { /* ignore */ } } }
            { const lj = extractLinkJson(bn); if (lj) { try { db.prepare('UPDATE ap_timeline SET link_json = ? WHERE id = ? AND slug = ?').run(lj, bn.id, s.slug); } catch { /* ignore */ } } }
          }
          // FEP-044f: resolve the embedded quote card for a boosted post too
          // (out of band, best-effort, so it does not block the inbox response).
          if (quoteHrefOf(bn)) {
            const slugs = subs.map((s) => s.slug);
            resolveQuote(bn).then((qj) => {
              if (!qj) return;
              for (const sl of slugs) { try { db.prepare('UPDATE ap_timeline SET quote_json = ? WHERE id = ? AND slug = ?').run(qj, bn.id, sl); } catch { /* ignore */ } }
            }).catch(() => { /* best-effort */ });
          }
          console.log('[AP] timeline boost +', actorUri, 'x' + subs.length);
        }
      }
    }
    return 202;
  }
  if (type === 'Delete') {
    // A remote note was deleted upstream → drop it from replies AND the timeline.
    // Scope to the SIGNING actor so actor B can't delete actor A's content (the
    // signature gate guarantees claimedActor == the verified signer here).
    const oid = typeof act.object === 'string' ? act.object : (act.object && act.object.id);
    // Niet één bericht maar het hele account (shaer-5k8g). Hier stond niets voor:
    // wie elders zijn account ophief, bleef hier met alles staan.
    if (oid && oid === claimedActor) {
      console.log('[AP] actor opgeheven:', claimedActor, forgetActor(claimedActor), 'rijen weg');
      return 202;
    }
    if (oid && claimedActor) {
      try { db.prepare('DELETE FROM ap_interactions WHERE object_uri = ? AND actor_uri = ?').run(oid, claimedActor); } catch { /* ignore */ }
      try { db.prepare('DELETE FROM ap_timeline WHERE id = ? AND (author_uri = ? OR also_by = ?)').run(oid, claimedActor, claimedActor); } catch { /* ignore */ }
      // Een verwijderd bericht is ook uit Berichten weg (shaer-gr8l). Een
      // hulpvraag niet: wie een kind onder druk zet kan hem laten wissen, en dan
      // zou juist de guardian hem niet meer zien.
      try { db.prepare(`DELETE FROM ap_mentions WHERE ${CARD_ROWS.ap_mentions}`).run(oid, claimedActor); } catch { /* ignore */ }
      // Also clear a boost/like YOU made of this now-deleted remote post (the interact-page
      // ap_my_reactions state), so it can't stay stuck as "boosted" on a post that's gone.
      // Guard: only when the deleter owns the note's domain (B mustn't clear your reactions
      // to A's posts).
      try {
        let sameHost = false;
        try { sameHost = new URL(oid).host === new URL(claimedActor).host; } catch { sameHost = false; }
        if (sameHost) db.prepare('DELETE FROM ap_my_reactions WHERE target_uri = ?').run(oid);
      } catch { /* ignore */ }
    }
    return 202;
  }
  // Accept/Reject of a Follow WE sent (client side).
  if (type === 'Accept' && act.object) {
    const fid = typeof act.object === 'string' ? act.object : (act.object && act.object.id);
    let raak = 0;
    if (fid) { try { raak = fwStmts().acc.run(fid).changes; } catch { /* ignore */ } }
    if (!raak && typeof fid === 'string' && actorUri) { try { raak = fwStmts().accEarlier.run({ fid, actor: actorUri }).changes; } catch { /* ignore */ } }
    // TERUGVAL, en die is nodig gebleken tegen Funkwhale. Een Accept hoort de
    // Follow terug te geven die hij beantwoordt, maar Funkwhale verzint er een
    // EIGEN id voor, in ONZE namespace:
    //
    //   wij stuurden   .../ap/users/dev#follow-1786161977286-bb2de32f
    //   Funkwhale zegt .../ap/users/dev#follows/19fd8b00-8f66-...
    //
    // Matchen op follow_id raakt dan niets, en de volgrelatie bleef eeuwig op
    // 'pending' staan terwijl de logregel 'accepted' riep -- een stille no-op
    // die pas opviel toen er nooit iets binnenkwam.
    //
    // Het paar dat we WEL zeker weten is (deze site, deze actor): de Accept is
    // handtekening-geverifieerd, en actorUri is de ondertekenaar. Alleen een
    // rij die nog op pending staat wordt geraakt, dus dit kan niets anders
    // openzetten dan een follow die wij zelf hebben verstuurd.
    //
    // En de slug mag NIET van slugParam afhangen: Funkwhale bezorgt op de
    // GEDEELDE inbox, en dan is die leeg. Wie wij zijn staat in de ingesloten
    // Follow -- die hebben wij immers zelf verstuurd, dus `object.actor` is
    // onze eigen actor-URI.
    let mij = slugParam;
    if (!mij && act.object && typeof act.object === 'object') mij = slugFromActorUrl(act.object.actor);
    // Een antwoord op een eerder ingetrokken Follow mag geen nieuw verzoek openen.
    const klonktFollowId = mij && typeof fid === 'string' && fid.startsWith(`${actorId(base, mij)}#follow-`);
    if (!raak && mij && actorUri && !klonktFollowId) {
      try { raak = fwStmts().accByActor.run(mij, actorUri).changes; } catch { /* ignore */ }
    }
    // Eerlijk loggen: zonder treffer is er niets geaccepteerd, en dat hoort te
    // zien te zijn in plaats van als succes voorbij te komen.
    console.log('[AP] follow', raak ? 'accepted' : 'accept UNMATCHED', actorUri, fid ? '(' + fid + ')' : '');
    // The moment a friendship exists is the moment the history comes along
    // (Robins besluit, 30-7): delivery cannot reach into the past, so the
    // fresh follower pulls the outbox, signed, and the other side now serves
    // the friends-only posts too.
    if (raak && mij && actorUri) backfillFromOutbox(mij, actorUri).catch(() => { /* best-effort */ });
    return 202;
  }
  if (type === 'Reject' && act.object) {
    const fid = typeof act.object === 'string' ? act.object : (typeof act.object.id === 'string' ? act.object.id : null);
    const originalActor = typeof act.object.actor === 'string' ? act.object.actor : act.object.actor?.id;
    const slug = slugParam || (originalActor && slugFromActorUrl(originalActor));
    if (actorUri && slug) {
      const current = fwStmts().one.get(slug, actorUri);
      if (current && (!fid || !fid.startsWith(`${actorId(base, slug)}#follow-`) || current.follow_id === fid || earlierFollowIds(current).includes(fid))) {
        fwStmts().del.run(slug, actorUri);
      }
    }
    return 202;
  }

  // Zeg ook WAT er viel. Een kale "Create (ignored)" verbergt het verschil
  // tussen een soort die we bewust overslaan en een die we niet kennen -- en
  // dat verschil was precies de vraag bij Funkwhale, dat Create(Audio) stuurt
  // waar deze inbox alleen Note, Article en Question aanneemt.
  const objType = act.object && typeof act.object === 'object' ? act.object.type : (typeof act.object === 'string' ? '<uri>' : null);
  console.log('[AP] inbox', type || 'unknown', objType ? '(' + objType + ')' : '', '→', slugParam || 'shared',
    'from', ip, 'by', claimedActor || '?', '(ignored)');
  return 202;
}

