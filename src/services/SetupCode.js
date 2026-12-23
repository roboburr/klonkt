/**
 * De instelcode: wie de server beheert maakt het eerste account (shaer-jrnb).
 *
 * Op een verse Klonkt werd de eerste die /auth/register invulde eigenaar. Een
 * nieuw certificaat staat binnen seconden in de openbare CT-logs, en daar lezen
 * bots mee: twee sites op een VPS waren zo al van een formulierbot voordat de
 * eigenaar eraan toe kwam. Nu vraagt de pagina om een code die alleen te zien is
 * voor wie bij de server kan: in het log, en in .setup-code naast de database.
 *
 * De code geldt zolang er geen enkel account is, en verdwijnt daarna. Met
 * KLONKT_SETUP_CODE kies je hem zelf, voor een onbemande installatie.
 */
import crypto from 'crypto';
import fs from 'fs';
import path from 'path';
import db from '../config/database.js';

// Zonder I, L, O en U: niet te verwarren bij het overtikken. 32 tekens, dus
// twaalf stuks is 60 bits; de route laat vijf pogingen per uur toe.
const TEKENS = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';
const LENGTE = 12;
const MINIMUM = 8;

const kaal = (v) => (typeof v === 'string' ? v.toUpperCase().replace(/[^0-9A-Z]/g, '') : '');
const mooi = (v) => v.match(/.{1,4}/g).join('-');
const bestand = () => path.join(path.dirname(process.env.DATABASE_PATH || './storage/database.sqlite'), '.setup-code');

let onthouden = null;

/** Nog geen enkel account: alleen dan bestaat er een instelcode. */
export function isSetupMode() {
  return db.prepare('SELECT COUNT(*) AS c FROM users').get().c === 0;
}

/** De geldige code, of null als er al een account is. */
export function setupCode() {
  if (!isSetupMode()) return null;
  const eigen = kaal(process.env.KLONKT_SETUP_CODE);
  if (eigen.length >= MINIMUM) return process.env.KLONKT_SETUP_CODE.trim();
  if (onthouden) return onthouden;
  try {
    const bewaard = kaal(fs.readFileSync(bestand(), 'utf8'));
    if (bewaard.length === LENGTE) return (onthouden = mooi(bewaard));
  } catch { /* nog niet gemaakt */ }
  onthouden = mooi(Array.from(crypto.randomBytes(LENGTE), (b) => TEKENS[b & 31]).join(''));
  try {
    fs.mkdirSync(path.dirname(bestand()), { recursive: true });
    fs.writeFileSync(bestand(), onthouden + '\n', { mode: 0o600 });
  } catch (e) {
    // Een alleen-lezen map: de code staat nog in het log, en is na een herstart
    // een andere. Nooit een reden om de pagina dan maar open te zetten.
    console.warn('[setup-code] niet bewaard:', e.message);
  }
  return onthouden;
}

/** Klopt deze code? Hoofdletters, streepjes en spaties maken niet uit. */
export function checkSetupCode(invoer) {
  const goed = kaal(setupCode());
  const gegeven = kaal(invoer);
  if (!goed || !gegeven) return false;
  const h = (v) => crypto.createHash('sha256').update(v).digest();
  return crypto.timingSafeEqual(h(goed), h(gegeven));
}

/** Het eerste account bestaat: de code is op. */
export function clearSetupCode() {
  onthouden = null;
  try { fs.rmSync(bestand(), { force: true }); } catch { /* hij opent toch niets meer */ }
}

/** Bij het opstarten: toon de link zolang er niemand is, ruim anders op. */
export function announceSetupCode(baseUrl) {
  const code = setupCode();
  if (!code) return clearSetupCode();
  if (process.env.KLONKT_SETUP_CODE && kaal(process.env.KLONKT_SETUP_CODE).length < MINIMUM) {
    console.warn(`⚠️  KLONKT_SETUP_CODE is shorter than ${MINIMUM} characters and is ignored.`);
  }
  console.log('🔐 No account yet. Create the administrator with this link:');
  console.log(`   ${baseUrl}/auth/register?code=${encodeURIComponent(code)}`);
  if (onthouden) console.log(`   (the code is also in ${path.resolve(bestand())})`);
  console.log('');
}
