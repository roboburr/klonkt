/**
 * Een tijd uit de database als Date (shaer-oeru, uit de Rust-port).
 *
 * SQLite's CURRENT_TIMESTAMP schrijft UTC zonder zone: '2026-12-22 00:19:16'.
 * new Date() en Date.parse() lezen zo'n tekst als LOKALE tijd. Op een server in
 * UTC valt dat niet op; koffieenraar draait in Europe/Amsterdam, en daar
 * verschoof elke zo gelezen tijd een of twee uur -- in de RSS, in `published`
 * van de actor en de tracks, in wat als ongelezen telt. Tekst met een zone
 * (Z, +01:00) en een kale datum blijven zoals JavaScript ze al goed las.
 */
const ZONDER_ZONE = /^(\d{4}-\d\d-\d\d)[ T](\d\d:\d\d(?::\d\d(?:\.\d+)?)?)$/;

export function dbDate(value) {
  if (value instanceof Date) return value;
  if (typeof value === 'number') return new Date(value);
  const s = String(value ?? '').trim();
  const m = ZONDER_ZONE.exec(s);
  return new Date(m ? `${m[1]}T${m[2]}Z` : s);
}

export function dbTime(value) {
  return dbDate(value).getTime();
}
