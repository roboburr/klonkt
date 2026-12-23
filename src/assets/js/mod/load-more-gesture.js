// "Meer laden" als bewuste handeling, zonder knop te zoeken (shaer-1log, 21-12).
//
// Geen eindeloze scroller: die laadt omdat je toevallig onderaan bent. Dit laadt
// omdat je het VRAAGT, op twee manieren die je niet per ongeluk doet:
//
//   SPATIE     wie met de spatiebalk naar beneden bladert en onderaan staat,
//              stopt even en drukt dan drie keer kort achter elkaar (binnen
//              800 ms). Een ingehouden of doorgehamerde toets telt niet: het
//              drietal moet uit de stilte komen, ook na een keer laden.
//   TREKKEN    op een aanraakscherm: onderaan staan en nog verder omhoog trekken
//              tot de knop oplicht, dan loslaten. Een keer per trek.
//
// Beide drukken op dezelfde knop die er al stond (alles met data-load-more), dus
// htmx doet het laden en er is geen tweede weg naar de volgende pagina.

/**
 * De telling van de spatie, los van het document zodat hij te toetsen is.
 * press(tijd, { repeat, atEnd }) geeft true op precies de derde druk.
 *
 * BEGRENSD: een drietal telt alleen als het uit de stilte begint -- de eerste
 * druk komt minstens `within` na de vorige spatie, welke dan ook. Wie de toets
 * blijft hameren, of al bladerend tegen het eind aan doordrukt, laadt dus
 * nooit; wie onderaan even stopt en dan drie keer tikt, wel. Na een keer laden
 * geldt hetzelfde: eerst weer stilte.
 */
export function tripleSpace({ count = 3, within = 800 } = {}) {
  let presses = [];
  let lastAny = -Infinity;
  return function press(t, { repeat = false, atEnd = false } = {}) {
    const quiet = t - lastAny >= within;
    lastAny = t;
    if (repeat || !atEnd) { presses = []; return false; }
    if (presses.length && t - presses[0] < within) presses.push(t);
    else presses = quiet ? [t] : [];
    if (presses.length < count) return false;
    presses = [];
    return true;
  };
}

/** Hoe ver je voorbij het eind moet trekken voor het telt, in CSS-pixels. */
export const PULL_DISTANCE = 80;

function scroller(el) {
  for (let n = el.parentElement; n && n !== document.body; n = n.parentElement) {
    const oy = getComputedStyle(n).overflowY;
    if ((oy === 'auto' || oy === 'scroll') && n.scrollHeight > n.clientHeight + 1) return n;
  }
  return document.scrollingElement || document.documentElement;
}

/** De knop die nu bedoeld is: de laatste zichtbare die niet al bezig is. */
function currentButton() {
  const all = [...document.querySelectorAll('[data-load-more]')];
  for (let i = all.length - 1; i >= 0; i--) {
    const b = all[i];
    if (b.offsetParent !== null && !b.classList.contains('htmx-request') && !b.disabled) return b;
  }
  return null;
}

/** Staat de knop in beeld, en kan zijn lijst niet verder naar beneden? */
function atEnd(b) {
  if (!b) return false;
  const r = b.getBoundingClientRect();
  if (r.bottom <= 0 || r.top >= window.innerHeight) return false;
  const s = scroller(b);
  return s.scrollTop + s.clientHeight >= s.scrollHeight - 4;
}

function isTyping(t) {
  if (!t || t === document.body) return false;
  if (t.isContentEditable) return true;
  // Een knop of link met focus: daar IS de spatie al een klik.
  return !!t.closest('input, textarea, select, button, a[href], summary, [role="button"], [contenteditable=""], [contenteditable="true"]');
}

if (typeof document !== 'undefined' && !window.__loadMoreGesture) {
  window.__loadMoreGesture = true;

  const press = tripleSpace();
  document.addEventListener('keydown', (e) => {
    if (e.key !== ' ' || e.shiftKey || e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
    if (isTyping(e.target)) return;
    const b = currentButton();
    if (press(e.timeStamp || performance.now(), { repeat: e.repeat, atEnd: atEnd(b) })) b.click();
  });

  // Trekken: alleen een trek die ONDERAAN begint, en alleen een vinger.
  let start = null;
  let armed = null;
  const disarm = () => { if (armed) armed.classList.remove('is-armed'); armed = null; };
  document.addEventListener('touchstart', (e) => {
    disarm();
    const b = e.touches.length === 1 ? currentButton() : null;
    start = b && atEnd(b) ? { y: e.touches[0].clientY, b } : null;
  }, { passive: true });
  document.addEventListener('touchmove', (e) => {
    if (!start || e.touches.length !== 1) return;
    const pulled = start.y - e.touches[0].clientY;
    if (pulled >= PULL_DISTANCE && !armed) { armed = start.b; armed.classList.add('is-armed'); }
    else if (pulled < PULL_DISTANCE && armed) disarm();
  }, { passive: true });
  const release = () => {
    const b = armed;
    disarm();
    start = null;
    if (b && b.isConnected && atEnd(b)) b.click();
  };
  document.addEventListener('touchend', release, { passive: true });
  document.addEventListener('touchcancel', () => { disarm(); start = null; }, { passive: true });
}
