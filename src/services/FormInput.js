/**
 * Een formulierveld als tekst (shaer-oeru, uit de Rust-port: shaer-hu66).
 *
 * `email=a&email=b` maakt van req.body.email een lijst, `{"email":5}` een
 * getal. `(req.body.email || '').trim()` gooit dan, en in een async route liet
 * Express 4 het verzoek daarop hangen tot de time-out. Wat geen tekst is, telt
 * als leeg: dan zegt de route gewoon "ongeldig".
 */
export function formText(value) {
  return typeof value === 'string' ? value : '';
}
