// De updateconsole van de Rust-updater (partials/admin-update-progress.html).
//
// htmx vervangt de voortgangskaart elke paar seconden door een vers fragment.
// Twee dingen gaan daarbij mis zonder hulp:
//
// 1. Elke CSS-animatie begint in het nieuwe fragment opnieuw, dus spinner, ring
//    en live-stip springen om de drie seconden terug. We zetten de starttijd van
//    elke animatie op nul van de documenttijdlijn: dan loopt een nieuwe kaart
//    precies in de pas met de vorige en zie je de wissel niet.
// 2. De tijden komen alleen met de poll mee en verspringen dus per drie seconden.
//    Tussen twee polls tellen we ze hier per seconde door, uitgaande van de
//    waarden die de server in data-base meegaf.
//
// De kaart wordt in zijn ouder vervangen; een MutationObserver op die ouder ziet
// de wissel nog voor de browser tekent, dus er komt geen beeld met een
// teruggesprongen animatie op het scherm.

let card = null;
let since = 0;
let timer = 0;
let observer = null;
// Laatst getoonde waarde per teller. De server rondt af op hele seconden, dus
// een verse kaart kan een tel achter lopen op wat hier al stond; zo telt de klok
// nooit terug.
let shown = new Map();

export function init() {
  const el = document.getElementById('upd-progress');
  if (!el || !el.parentNode) return;
  adopt(el);
  if (!observer) observer = new MutationObserver(watch);
  observer.disconnect();
  observer.observe(el.parentNode, { childList: true });
  if (!timer) timer = setInterval(tick, 250);
}

function watch() {
  const el = document.getElementById('upd-progress');
  if (!el) { stop(); return; }
  if (el !== card) adopt(el);
}

function stop() {
  if (observer) observer.disconnect();
  clearInterval(timer);
  timer = 0;
  card = null;
  shown = new Map();
}

function adopt(el) {
  card = el;
  since = performance.now();
  if (el.dataset.active !== 'true') shown = new Map();
  if (typeof el.getAnimations === 'function' && typeof CSSAnimation !== 'undefined') {
    for (const a of el.getAnimations({ subtree: true })) {
      if (a instanceof CSSAnimation) a.startTime = 0;
    }
  }
  tick();
}

function pad(n) { return n < 10 ? '0' + n : String(n); }

function plain(s) {
  const m = Math.floor(s / 60);
  return m ? m + 'm ' + pad(s % 60) + 's' : s + 's';
}

// Dezelfde opmaak als de clock-macro in het sjabloon: alleen cijfers, dus
// innerHTML is hier veilig.
function rich(s) {
  const m = Math.floor(s / 60);
  return (m ? m + '<small>m</small> ' + pad(s % 60) : String(s)) + '<small>s</small>';
}

// Houd een waarde per sleutel in één richting: oplopend nooit lager, aflopend
// nooit hoger, tenzij de server een duidelijk andere schatting geeft.
function steady(key, value, up) {
  const last = shown.get(key);
  if (last !== undefined) {
    if (up) value = Math.max(value, last);
    else if (Math.abs(value - last) <= 2) value = Math.min(value, last);
  }
  shown.set(key, value);
  return value;
}

function tick() {
  if (!card || !card.isConnected) { stop(); return; }
  if (card.dataset.active !== 'true') return;
  const passed = Math.floor((performance.now() - since) / 1000);
  for (const el of card.querySelectorAll('[data-tick]')) {
    const up = el.dataset.tick !== 'down';
    const base = Number(el.dataset.base) || 0;
    // Een aflopende schatting blijft op 1 seconde staan tot de volgende poll
    // zegt wat er werkelijk gebeurt.
    const value = steady(el.dataset.key || '', up ? base + passed : Math.max(1, base - passed), up);
    const html = el.hasAttribute('data-plain') ? plain(value) : rich(value);
    if (el.dataset.text !== html) {
      el.dataset.text = html;
      if (el.hasAttribute('data-plain')) el.textContent = html;
      else el.innerHTML = html;
    }
  }
  const ring = card.querySelector('[data-ring-remaining]');
  if (ring) {
    const spent = Number(ring.dataset.ringElapsed) + passed;
    const rest = Math.max(0, Number(ring.dataset.ringRemaining) - passed);
    const raw = Math.min(99, Math.max(1, Math.floor(spent * 100 / Math.max(1, spent + rest))));
    const percent = steady('ring', raw, true);
    const fill = ring.querySelector('.upc-ring-fill');
    const label = ring.querySelector('[data-ring-value]');
    if (fill) fill.style.strokeDashoffset = String(100 - percent);
    if (label && label.textContent !== String(percent)) label.textContent = String(percent);
  }
}
