/**
 * Wie tekent een ophaalactie die niet door een gebruiker zelf werd gedaan
 * (shaer-94pb)?
 *
 * Tot nu toe: anySigningSlug(), de eerste zichtbare site. Op een PAP-instance
 * met meerdere gebruikers zette zo één echte gebruiker zijn naam -- en bij
 * authorized fetch zijn rechten -- onder verzoeken die hij niet deed. Besluit
 * Bart (14-12): op PAP tekent Klonkt alleen namens de gebruiker om wie het
 * gaat, en anders niet. Geen instance-account.
 *
 * Wie dat is, komt uit ONZE tabellen, niet uit wat een afzender beweert. Waar
 * het toch uit de body komt (het object van een Follow, een genoemde
 * gebruiker), is het niet anders dan aflevering in diens eigen inbox: dat had
 * de afzender ook rechtstreeks kunnen doen.
 *
 * Deze module kent geen terugval. Of er bij "niemand" toch iemand tekent, is
 * aan de aanroeper: op PAP nooit, op een gewone Klonkt de eigenaar.
 */

import db from '../config/database.js';
import { papSiteVisible } from './PapAccounts.js';
import { actorId } from './ap-core.js';

/** Hoeveel kandidaten we hooguit proberen: één, en bij een 401/403 nog één. */
export const MAX_SIGNERS = 2;

const base = () => (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');

function zichtbaar(slug) {
  if (!slug) return false;
  // Gekwalificeerd: papSiteVisible zet de kolom in een subquery, en een kale
  // `slug` zou daar naar de binnenste tabel wijzen.
  try { return !!db.prepare(`SELECT 1 FROM sites s0 WHERE s0.slug = ? AND ${papSiteVisible('s0.slug')}`).get(slug); }
  catch { return false; }
}

/** `${base}/ap/users/<slug>` → slug, anders null. */
export function localActorSlug(uri) {
  const b = base();
  if (!b || typeof uri !== 'string' || !uri.startsWith(`${b}/ap/users/`)) return null;
  const seg = uri.slice(`${b}/ap/users/`.length).split(/[/?#]/)[0];
  try { return decodeURIComponent(seg) || null; } catch { return null; }
}

/**
 * Van wie is deze note, vanuit ons gezien?
 *  - een eigen note: de site die hem plaatste;
 *  - een note van buiten: wie hem in zijn feed heeft (ap_timeline is per slug),
 *    en op wiens post hij als antwoord staat.
 * Alleen zichtbare sites; volgorde: eigenaar eerst.
 */
export function noteOwners(uri) {
  if (!uri || typeof uri !== 'string') return [];
  const uit = [];
  const voeg = (s) => { if (s && !uit.includes(s) && zichtbaar(s)) uit.push(s); };
  const b = base();
  try {
    if (b && uri.startsWith(`${b}/ap/notes/`)) {
      const seg = decodeURIComponent(uri.slice(`${b}/ap/notes/`.length).split(/[/?#]/)[0]);
      voeg(db.prepare('SELECT site_slug FROM ap_outbox WHERE id = ?').get(seg)?.site_slug);
      voeg(db.prepare('SELECT s.slug FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = ?').get(seg)?.slug);
      return uit;
    }
    for (const r of db.prepare('SELECT DISTINCT slug FROM ap_timeline WHERE id = ?').all(uri)) voeg(r.slug);
    for (const r of db.prepare(`SELECT DISTINCT s.slug FROM ap_interactions i
      JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id WHERE i.object_uri = ?`).all(uri)) voeg(r.slug);
  } catch { /* bij twijfel: niemand */ }
  return uit;
}

/** De lokale gebruikers die deze actor volgen, en door wie hij dus bij ons aflevert. */
export function localFollowersOf(actorUri) {
  if (!actorUri) return [];
  try {
    return db.prepare(`SELECT slug FROM ap_following f WHERE actor_uri = ? AND status = 'accepted' AND ${papSiteVisible('f.slug')} ORDER BY id`)
      .all(actorUri).map((r) => r.slug);
  } catch { return []; }
}

const idOf = (v) => (typeof v === 'string' ? v : (v && typeof v.id === 'string' ? v.id : null));
const lijst = (v) => (Array.isArray(v) ? v : (v ? [v] : []));

/** De lokale gebruikers om wie een activiteit gaat: geadresseerd, genoemd, het object, de ouder. */
function onderwerpen(body) {
  if (!body || typeof body !== 'object') return [];
  const o = body.object && typeof body.object === 'object' ? body.object : null;
  const uit = [];
  const voeg = (s) => { if (s && !uit.includes(s)) uit.push(s); };
  // Het object zelf: een Follow van ons, een Like/Announce/Undo van een eigen note.
  const obj = idOf(body.object);
  voeg(localActorSlug(obj));
  if (obj) for (const s of noteOwnersLocal(obj)) voeg(s);
  // De ouder van een antwoord, als die van ons is.
  const ouder = o && idOf(o.inReplyTo);
  if (ouder) for (const s of noteOwnersLocal(ouder)) voeg(s);
  // Geadresseerd of genoemd.
  for (const u of [...lijst(body.to), ...lijst(body.cc), ...lijst(o && o.to), ...lijst(o && o.cc)]) voeg(localActorSlug(idOf(u)));
  for (const t of lijst(o && o.tag)) if (t && t.type === 'Mention') voeg(localActorSlug(idOf(t.href)));
  return uit.filter(zichtbaar);
}
/** Alleen EIGEN notes: wie een note van buiten in zijn feed heeft, is daar niet het onderwerp van. */
function noteOwnersLocal(uri) {
  const b = base();
  return b && typeof uri === 'string' && uri.startsWith(`${b}/ap/notes/`) ? noteOwners(uri) : [];
}

const PUBLIC = new Set(['https://www.w3.org/ns/activitystreams#Public', 'as:Public', 'Public']);

/**
 * Hoort deze gebruiker volgens het object ZELF bij het publiek?
 *
 * Wat een ondertekende fetch oplevert, verwerken we alleen als de ondertekenaar
 * erbij hoort -- en dan precies alsof het bij hem was AFGELEVERD. Zo wordt het
 * nooit zichtbaar voor meer mensen dan een aflevering het had gemaakt, en
 * hoeft nergens te staan met wiens sleutel het binnenkwam.
 *
 * Eerst stond hier "alleen publiek", maar dan verloor een gemiste aflevering
 * van een direct bericht of een antwoord voor volgers zijn tweede kans (Barts
 * vraag, 14-12): een Klonkt die sliep kreeg het daarna alleen nog via een
 * doorgestuurde kopie, en die gooiden we weg.
 *
 * Bij het publiek horen: publiek of unlisted; geadresseerd of genoemd; of
 * geadresseerd aan volgers van de auteur, en hij volgt die auteur.
 */
export function signerInAudience(doc, slug) {
  if (!doc || typeof doc !== 'object' || !slug) return false;
  const adres = [...lijst(doc.to), ...lijst(doc.cc), ...lijst(doc.bto), ...lijst(doc.bcc)].map(idOf).filter(Boolean);
  if (adres.some((u) => PUBLIC.has(u))) return true;
  const ik = actorId(base(), slug);
  if (adres.includes(ik)) return true;
  if (lijst(doc.tag).some((t) => t && t.type === 'Mention' && idOf(t.href) === ik)) return true;
  const auteur = idOf(Array.isArray(doc.attributedTo) ? doc.attributedTo[0] : doc.attributedTo);
  return !!auteur && adres.some((u) => /\/followers\/?$/.test(u)) && localFollowersOf(auteur).includes(slug);
}

/** De eigenaar van wat er bij ons wordt opgevraagd: /ap/users/<slug>/… of /ap/notes/<id>. */
export function resourceOwners(req) {
  const pad = String((req && (req.originalUrl || req.url)) || '').split(/[?#]/)[0];
  const m = pad.match(/^\/ap\/users\/([^/]+)/);
  if (m) { try { const s = decodeURIComponent(m[1]); return zichtbaar(s) ? [s] : []; } catch { return []; } }
  const n = pad.match(/^\/ap\/notes\/([^/]+)/);
  if (n) return noteOwners(`${base()}/ap/notes/${n[1]}`);
  return [];
}

/**
 * Wie tekent de ophaal van de sleutel van een afzender, in deze volgorde:
 *  1. de aangewezen site (eigen inbox, of de eigenaar van de gevraagde resource);
 *  2. een lokale gebruiker die de afzender volgt: door hem komt de aflevering,
 *     en de server van de afzender heeft hem geaccepteerd -- hij komt dus
 *     langs authorized fetch en langs blokkades van individuele gebruikers;
 *  3. de gebruiker om wie de activiteit gaat.
 * Leeg = niemand. Hooguit MAX_SIGNERS.
 */
export function keyFetchSigners(req, asSlug, keyActor) {
  const uit = [];
  const voeg = (s) => { if (s && !uit.includes(s)) uit.push(s); };
  if (asSlug && zichtbaar(asSlug)) voeg(asSlug);
  for (const s of resourceOwners(req)) voeg(s);
  const body = req && req.body && typeof req.body === 'object' ? req.body : null;
  const afzender = (body && idOf(body.actor)) || keyActor;
  for (const s of localFollowersOf(afzender)) voeg(s);
  if (keyActor && keyActor !== afzender) for (const s of localFollowersOf(keyActor)) voeg(s);
  for (const s of onderwerpen(body)) voeg(s);
  return uit.slice(0, MAX_SIGNERS);
}
