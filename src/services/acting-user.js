/**
 * De handelende gebruiker (shaer-94pb, deel B).
 *
 * Deel A koos per ophaalactie namens wie er getekend wordt. Dit bewaakt het:
 * aan de rand van elk verzoek -- een websessie, een app-token, de eigen inbox --
 * of aan het begin van een taak die bewust namens iemand werkt, leggen we vast
 * om WIE het gaat. signedGetHeaders tekent daarna alleen als die gebruiker.
 * Een vergissing diep in de code (een verkeerde slug, een nieuwe aanroep met
 * "de eerste site") valt zo op, in plaats van stil te ondertekenen.
 *
 * Standen (KLONKT_SIGNER_GUARD):
 *  - log (standaard): tekenen zoals voorheen, maar elke afwijking loggen. Zo
 *    zien we eerst welke paden nog geen handelende gebruiker zetten.
 *  - enforce: weigeren. signedGetJson valt dan terug op een onbetekend verzoek.
 *  - off: niets.
 *
 * Een context is ADDITIEF: binnen het verzoek van Ann mag een taak die bewust
 * namens de ward werkt (een goedgekeurde follow) die ward erbij zetten. Wie hem
 * zet, moet dat dus ook echt bedoelen; daarom staat bij elke grant een reden.
 */

import { AsyncLocalStorage } from 'node:async_hooks';

const store = new AsyncLocalStorage();

export function guardMode() {
  const m = String(process.env.KLONKT_SIGNER_GUARD || 'log').toLowerCase();
  return m === 'enforce' || m === 'off' ? m : 'log';
}

/** Voer `fn` uit met deze gebruikers erbij als handelend. */
export function actingAs(slugs, reden, fn) {
  const ouder = store.getStore();
  const nieuw = [].concat(slugs || []).filter(Boolean);
  const ctx = {
    slugs: new Set([...(ouder ? ouder.slugs : []), ...nieuw]),
    redenen: [...(ouder ? ouder.redenen : []), reden],
  };
  return store.run(ctx, fn);
}

/** De huidige context, of null buiten elk verzoek en elke taak. */
export function actingContext() {
  return store.getStore() || null;
}

// Eén regel per (ondertekenaar, context, host) per uur: genoeg om te tellen
// en te vinden, zonder het log te laten vollopen bij een drukke federatie.
const _gemeld = new Map();
function meldEens(sleutel, regel) {
  const nu = Date.now();
  const t = _gemeld.get(sleutel);
  if (t && nu - t < 60 * 60 * 1000) return;
  if (_gemeld.size > 2000) _gemeld.clear();
  _gemeld.set(sleutel, nu);
  console.warn(regel);
}

/**
 * Mag er als `slug` getekend worden? true = ja (of: alleen loggen).
 * false alleen in de stand enforce.
 */
export function mayActAs(slug, url) {
  const mode = guardMode();
  if (mode === 'off') return true;
  const ctx = store.getStore();
  if (ctx && ctx.slugs.has(slug)) return true;
  let host = '?';
  try { host = new URL(url).host; } catch { /* laat staan */ }
  const waar = ctx ? `binnen ${[...ctx.slugs].join(',') || '(niemand)'} [${ctx.redenen.join(' > ')}]` : 'zonder handelende gebruiker';
  meldEens(`${slug}|${waar}|${host}`,
    `[AP] bewaking${mode === 'enforce' ? ' (geweigerd)' : ''}: ondertekenen als ${slug} ${waar} -> ${host}`);
  return mode !== 'enforce';
}

/**
 * De rand van een webverzoek. Wie ingelogd is handelt als zijn eigen site(s);
 * een app-token als de site van dat token. Zonder een van beide is er wel een
 * context ("verzoek"), maar zonder gebruiker: zo is in het log het verschil te
 * zien met een taak die helemaal geen context zette.
 */
export function actingUserMiddleware({ sitesOfUser, siteOfBearer }) {
  return (req, res, next) => {
    const slugs = [];
    const uid = req.session && req.session.user && req.session.user.id;
    if (uid) { try { slugs.push(...sitesOfUser(uid)); } catch { /* geen sites */ } }
    const tokenSlug = siteOfBearer(req.headers && req.headers.authorization);
    if (tokenSlug) slugs.push(tokenSlug);
    actingAs(slugs, uid ? 'sessie' : (tokenSlug ? 'token' : 'verzoek'), next);
  };
}

export const _forTests = { reset: () => _gemeld.clear() };
