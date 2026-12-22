/**
 * JSON veilig binnen een <script> (shaer-oeru, uit de Rust-port: shaer-ti9c).
 *
 * JSON.stringify laat `</script>` staan zoals het is. Een tracktitel, posttitel
 * of de naam van een account elders met daarin `</script><img onerror=…>` sloot
 * dan het scriptblok en ging verder als HTML. `<` als \u003c is nog steeds
 * geldige JSON en geldig JavaScript, en de parser leest er gewoon `<` uit.
 * U+2028 en U+2029 erbij: geldig in JSON, maar in oudere JavaScript-motoren een
 * regeleinde midden in een string.
 */
export function jsonScript(value) {
  return JSON.stringify(value ?? null)
    .replace(/</g, '\\u003c')
    .replace(/\u2028/g, '\\u2028')
    .replace(/\u2029/g, '\\u2029');
}
