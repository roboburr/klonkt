import db from '../config/database.js';

/**
 * Overal uitloggen na een nieuw wachtwoord (shaer-az0y).
 *
 * Een wachtwoord zetten deed alleen een UPDATE van password_hash; sessies en
 * tokens bleven staan. Maar wie zijn wachtwoord reset doet dat juist omdat hij
 * denkt dat een ander binnen is -- en precies die ander bleef binnen.
 *
 * Wat er weg gaat:
 * - de websessies van deze gebruiker. De user staat alleen in het JSON-blob
 *   van de sessie, dus zoeken we daarop, net als het schorsen in PapAccounts;
 * - zijn OAuth-tokens. Die verlopen nooit, dus een app die een indringer met
 *   een gestolen sessie koppelde, bleef anders voorgoed binnen. Shaer vangt
 *   de 401 die dat oplevert op met "Sign in again";
 * - OAuth-codes die nog niet zijn ingewisseld, om dezelfde reden.
 *
 * `keepSid` spaart de sessie waarmee je het zelf doet: wie in /account zijn
 * wachtwoord wijzigt, hoeft daarna niet zelf opnieuw in te loggen.
 */
export const endSessionsOf = db.transaction((userId, { keepSid = null } = {}) => ({
  sessions: db.prepare(`DELETE FROM sessions WHERE json_valid(data)
    AND json_extract(data, '$.user.id') = ? AND sid IS NOT ?`).run(userId, keepSid).changes,
  tokens: db.prepare('DELETE FROM oauth_tokens WHERE user_id = ?').run(userId).changes,
  codes: db.prepare('DELETE FROM oauth_codes WHERE user_id = ?').run(userId).changes,
}));
