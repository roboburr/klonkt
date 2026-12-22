/**
 * De host en origin van een adres, ook als Node het adres zelf niet leest
 * (shaer-21r2).
 *
 * Een emoji-domein staat als punycode in PUBLIC_BASE_URL. Zit er een ZWJ in
 * (U+200D, zoals in de staande vrouw van lia), dan weigert new URL() hem in
 * Node 20 en neemt Node 24 hem gewoon aan. Zelfde code, zelfde invoer, andere
 * uitkomst: op zo'n site kreeg elk formulier "Ongeldige origin", ging de
 * live-verbinding nooit open en gaf een OpenWebAuth-inlog een 500.
 *
 * new URL() blijft de baas. Alleen voor een http(s)-adres met een xn---label
 * lezen we host en poort zelf, en streng: letters, cijfers, punt en streepje.
 * Geen gebruikersnaam, geen spatie, geen los teken. Al het andere dat Node
 * weigert, blijft geweigerd: hier hangt de CSRF-controle aan.
 */
const PUNYCODE_ADRES = /^(https?):\/\/((?:[a-z0-9-]+\.)*[a-z0-9-]+)(?::(\d{1,5}))?(?:[/?#]|$)/i;
const STANDAARDPOORT = { http: '80', https: '443' };

function lees(adres) {
  const s = String(adres ?? '').trim();
  try {
    const u = new URL(s);
    return { host: u.host, origin: u.origin === 'null' ? '' : u.origin };
  } catch { /* misschien een domein dat deze Node niet kent */ }
  const m = PUNYCODE_ADRES.exec(s);
  if (!m) return { host: '', origin: '' };
  const [schema, naam] = [m[1].toLowerCase(), m[2].toLowerCase()];
  const poort = m[3] === undefined ? '' : String(Number(m[3]));
  if (!naam.split('.').some((label) => label.startsWith('xn--')) || Number(poort) > 65535) return { host: '', origin: '' };
  const host = poort && poort !== STANDAARDPOORT[schema] ? `${naam}:${poort}` : naam;
  return { host, origin: `${schema}://${host}` };
}

/** `example.org:3000`, of '' als het geen adres is. */
export const hostOf = (adres) => lees(adres).host;
/** `https://example.org:3000`, of '' als het geen webadres is. */
export const originOf = (adres) => lees(adres).origin;
