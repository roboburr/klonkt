/**
 * Het bandje: een cassette die draait, en alleen vooruit en achteruit speelt.
 *
 * WAT DEZE MODULE WEL EN NIET DOET. Hij speelt niets af. De site heeft al een
 * speler (audio-player.js) met een wachtrij, een mini-speler onderin en een
 * sessie die een paginawissel overleeft. Een tweede speler ernaast bouwen om
 * een bandgevoel na te doen zou twee dingen tegelijk laten klinken en die hele
 * sessie weggooien. Dus: de afspeelknop draagt dezelfde data-attributen als een
 * albumhoes en wordt door die speler opgepakt.
 *
 * SPOELEN GAAT IN SECONDEN, over de nummergrenzen heen. Dat kan omdat die
 * speler een wachtrij in EEN doorlopende MediaSource-tijdlijn giet: "een
 * trackwissel is een positie, geen omschakeling". Een bandje is dus letterlijk
 * die tijdlijn. Vandaar seekBy() en niet next()/prev() -- springen per nummer
 * is een playlistgebaar, en dan is dit een lijst met een cassetteplaatje.
 *
 * DE SPOELLUS STAAT IN DE SPELER, niet hier: sinds de speler onderin dezelfde
 * spoelknoppen heeft zou dezelfde versnelling op twee plekken staan. Deze
 * module bedient hem en tekent het jasje.
 *
 * WAAROM ER GEPOLLD WORDT. audio-player.js zendt geen gebeurtenissen uit -- het
 * is een gesloten module met een klein oppervlak (setQueue, play, pause, next,
 * prev, isPlaying, currentTrack). Liever hier vijf keer per seconde kijken dan
 * daar een gebeurtenissenlaag inbouwen die de rest van de site niet vraagt. Het
 * polsen stopt zodra er geen bandje op de pagina staat.
 */

const TIK_MS = 200;
// Alleen echte ingesloten post-mixtapes met tracklijst; speler-spiegels
// (#hub-sync-tape en #audio-sheet-tape) hebben geen data-pcms-album en worden
// door hun eigen speler-updates bijgewerkt. Zonder dit filter overschreef
// tape.js elke 200ms hun is-playing en tape-pack radii.
const TAPE_SELECTOR = '.post-tape[data-pcms-album]';
let tikker = null;
let gebonden = null;   // de container waarop de klikafhandelaar hangt
let activeWindTape = null;
let navGebonden = false;

function fmtTime(s) {
  if (!Number.isFinite(s) || s < 0) return '0:00';
  const m = Math.floor(s / 60);
  const sec = Math.floor(s % 60);
  return `${m}:${sec < 10 ? '0' : ''}${sec}`;
}

/** De speler, of niets als hij (nog) niet geladen is. */
const speler = () => window.pcmsAudioPlayer || null;

/** De url's die op dit bandje staan, in volgorde. */
function bandUrls(tape) {
  try {
    return JSON.parse(tape.dataset.pcmsAlbum || '[]').map((t) => t.url);
  } catch { return []; }
}

/**
 * Speelt DIT bandje op dit moment? Vergelijken op url en niet op index: de
 * wachtrij kan ondertussen van een ander blok komen, en dan hoort deze cassette
 * gewoon stil te staan.
 */
function huidigeIndex(tape) {
  const p = speler();
  if (!p) return -1;
  if (p.isTape && !p.isTape()) return -1;
  const nu = p.currentTrack();
  if (!nu || !nu.url) return -1;
  const urls = bandUrls(tape);
  const st = p.getState ? p.getState() : null;
  if (st && Array.isArray(st.queue) && st.queue.length) {
    if (st.queue.length !== urls.length || !urls.every((u, idx) => st.queue[idx]?.url === u)) return -1;
    return st.currentIndex >= 0 && st.currentIndex < urls.length ? st.currentIndex : urls.indexOf(nu.url);
  }
  return urls.indexOf(nu.url);
}

function tekenBand(tape) {
  const i = huidigeIndex(tape);
  const p = speler();
  const draait = i >= 0 && !!p && p.isPlaying();

  tape.classList.toggle('is-playing', draait);
  tape.classList.toggle('is-loaded', i >= 0);
  // Spoelt de SPELER (bijvoorbeeld via zijn eigen knoppen onderin), dan hoort
  // deze cassette dat ook te laten zien.
  const windDir = (i >= 0 && p && p.windDirection) ? Number(p.windDirection()) || 0 : 0;
  const windt = i >= 0 && !!p && ((p.isWinding && p.isWinding()) || windDir !== 0);
  tape.classList.toggle('is-winding', windt);
  tape.classList.toggle('is-winding-back', windt && windDir < 0);

  const knop = tape.querySelector('[data-tape-play]');
  if (knop) {
    knop.classList.toggle('is-pauze', draait);
    knop.setAttribute('aria-pressed', draait ? 'true' : 'false');
    knop.setAttribute('aria-label', 'Afspelen');
  }

  // Welk nummer loopt er. Bij een bandje is dat de enige plek waar je het leest,
  // want de lijst is met opzet geen knoppenrij.
  const items = [...tape.querySelectorAll('.tape-track')];
  items.forEach((li, n) => li.classList.toggle('is-current', n === i));
  const nu = tape.querySelector('[data-tape-now]');
  if (nu) {
    const titel = i >= 0 && items[i] ? items[i].querySelector('.tape-track-title').textContent : '';
    nu.textContent = i >= 0 ? `${i + 1}. ${titel}` : '';
  }

  // Live trackteller, per-track voortgangsbalk en fysieke bandpakket-spoelen
  // (de spoelen volgen de positie over de hele mixtape).
  const counterEl = tape.querySelector('[data-tape-counter]');
  const fillEl = tape.querySelector('[data-tape-fill]');
  const packL = tape.querySelector('.tape-pack--left');
  const packR = tape.querySelector('.tape-pack--right');
  const totalAttr = Number(tape.dataset.tapeTotal) || 0;
  let barRatio = 0;
  let reelRatio = 0;
  if (i >= 0 && p && p.getState) {
    const st = p.getState();
    const cur = Number(st?.cur) || 0;
    const dur = Number(st?.dur) || 0;
    barRatio = dur > 0 ? Math.max(0, Math.min(1, cur / dur)) : 0;
    reelRatio = typeof st?.tapeRatio === 'number'
      ? Math.max(0, Math.min(1, st.tapeRatio))
      : barRatio;
    if (counterEl) counterEl.textContent = dur > 0 ? `${fmtTime(cur)} / ${fmtTime(dur)}` : fmtTime(cur);
  } else if (counterEl) {
    counterEl.textContent = totalAttr > 0 ? `0:00 / ${fmtTime(totalAttr)}` : '0:00';
  }
  if (fillEl) fillEl.style.width = `${(barRatio * 100).toFixed(1)}%`;
  if (packL && packR) {
    // Links loopt leeg (33 -> 19), rechts loopt vol (19 -> 33).
    const rL = (33 - reelRatio * 14).toFixed(1);
    const rR = (19 + reelRatio * 14).toFixed(1);
    packL.setAttribute('r', rL);
    packL.style.r = rL + 'px';
    packR.setAttribute('r', rR);
    packR.style.r = rR + 'px';
  }
}

function opruimen() {
  if (tikker) { clearInterval(tikker); tikker = null; }
  stopWinden(null);
  if (gebonden) {
    gebonden.removeEventListener('click', opKlik, true);
    gebonden.removeEventListener('pointerdown', opPointerDown, true);
    gebonden.removeEventListener('pointerup', opPointerUp, true);
    gebonden.removeEventListener('pointercancel', opPointerUp, true);
    gebonden = null;
  }
}

function tekenAlles() {
  const tapes = document.querySelectorAll(TAPE_SELECTOR);
  if (!tapes.length) { opruimen(); return; }
  for (const tape of tapes) tekenBand(tape);
}

/**
 * SPOELEN IS VASTHOUDEN, en dat is het verschil met een afspeellijst.
 *
 * Eerst deed vooruit en achteruit hier next()/prev(): een nummer verder. Dat is
 * een playlistgebaar. Op een cassette bestaat "volgend nummer" niet -- je houdt
 * de knop ingedrukt, de band loopt door, en je laat los waar je bent. Robin
 * wees daarop (21-8) en hij heeft gelijk: met knoppen die per nummer springen
 * is het een lijst met een cassetteplaatje erboven.
 *
 * Het versnelt terwijl je hem vasthoudt, zoals een echt bandje op gang komt.
 * Een korte TIK spoelt een klein stukje -- dat is er voor toetsenbord en
 * schermlezer, want vasthouden is met een spatiebalk geen gebaar.
 */
const TIK_STAP_S = 5;        // een losse klik

function stopWinden(tape) {
  const p = speler();
  if (p && p.stopWind) p.stopWind();
  const target = tape || activeWindTape;
  activeWindTape = null;
  if (target) target.classList.remove('is-winding', 'is-winding-back');
}

function startWinden(tape, richting) {
  const p = speler();
  if (!p || !p.startWind || huidigeIndex(tape) < 0) return;
  activeWindTape = tape;
  p.startWind(richting);
  tape.classList.add('is-winding');
  if (richting < 0) tape.classList.add('is-winding-back');
}

function opPointerDown(e) {
  const knop = e.target.closest && e.target.closest('[data-tape-go]');
  if (!knop) return;
  const tape = knop.closest(TAPE_SELECTOR);
  if (!tape) return;
  startWinden(tape, knop.dataset.tapeGo === 'fwd' ? 1 : -1);
}

function opPointerUp() {
  if (activeWindTape) stopWinden(activeWindTape);
}

function opKlik(e) {
  const tape = e.target.closest && e.target.closest(TAPE_SELECTOR);
  if (!tape) return;
  const p = speler();

  const spoel = e.target.closest('[data-tape-go]');
  if (spoel) {
    // Een tik spoelt een stukje. Vasthouden gaat via de pointer-afhandelaars
    // hierboven; die hebben dan al gespoeld en deze klik doet er nog een klein
    // beetje bovenop, wat niet stoort.
    if (!p || huidigeIndex(tape) < 0) return;
    p.seekBy(spoel.dataset.tapeGo === 'fwd' ? TIK_STAP_S : -TIK_STAP_S);
    setTimeout(() => tekenBand(tape), 60);
    return;
  }

  const stop = e.target.closest('[data-tape-stop]');
  if (stop && p) {
    e.preventDefault();
    e.stopPropagation();
    p.pause();
    const playKnop = tape.querySelector('[data-tape-play]');
    if (playKnop) {
      playKnop.classList.remove('is-pauze');
      playKnop.setAttribute('aria-pressed', 'false');
    }
    tape.classList.remove('is-playing', 'is-winding', 'is-winding-back');
    tekenAlles();
    return;
  }

  const meter = e.target.closest('.tape-meter');
  if (meter && p && huidigeIndex(tape) >= 0 && p.seekToRatio) {
    const rect = meter.getBoundingClientRect();
    if (rect.width > 0) {
      e.preventDefault();
      e.stopPropagation();
      p.seekToRatio((e.clientX - rect.left) / rect.width);
      tekenBand(tape);
    }
    return;
  }

  const trackBtn = e.target.closest('[data-tape-track]');
  if (trackBtn && p) {
    const idx = parseInt(trackBtn.dataset.tapeTrack, 10);
    if (!isNaN(idx) && huidigeIndex(tape) >= 0 && p.jumpTo) {
      e.preventDefault();
      e.stopPropagation();
      p.jumpTo(idx);
      tekenBand(tape);
      setTimeout(() => tekenBand(tape), 60);
    }
    return;
  }

  const play = e.target.closest('[data-tape-play]');
  if (play && p) {
    // Loopt dit bandje al, dan blijft de play-knop ingedrukt (stop laat hem los).
    // Staat hij gepauzeerd op dit bandje, dan hervat play vanaf de bewaarde positie.
    const i = huidigeIndex(tape);
    if (i >= 0) {
      e.preventDefault();
      e.stopPropagation();
      if (!p.isPlaying()) p.play();
      setTimeout(tekenAlles, 30);
    }
    // Staat een ander bandje of niets op, dan laten we de klik doorlopen zodat
    // audio-player.js de wachtrij van dit bandje laadt.
  }
}

export function init() {
  if (!navGebonden && document.body) {
    navGebonden = true;
    document.body.addEventListener('pcmsNav', () => {
      if (!document.querySelector(TAPE_SELECTOR)) opruimen();
    });
  }
  const tapes = document.querySelectorAll(TAPE_SELECTOR);

  // Altijd eerst opruimen, ook als er niets staat. Zonder dat blijft de tikker
  // lopen na een paginawissel naar een pagina zonder bandje -- dezelfde fout
  // die in de leesweergave een keer de hele site heeft vastgezet.
  opruimen();
  if (!tapes.length) return;

  // Vangen in de CAPTURE-fase, want de speler luistert zelf op document in de
  // bubbelfase. Alleen zo kan de pauzeknop zijn klik tegenhouden voordat de
  // wachtrij opnieuw wordt gezet.
  gebonden = document;
  gebonden.addEventListener('click', opKlik, true);
  gebonden.addEventListener('pointerdown', opPointerDown, true);
  // Loslaten telt ook als je BUITEN de knop loslaat, anders blijft de band
  // doorspoelen als je met je vinger wegglijdt.
  gebonden.addEventListener('pointerup', opPointerUp, true);
  gebonden.addEventListener('pointercancel', opPointerUp, true);

  tikker = setInterval(tekenAlles, TIK_MS);
  tekenAlles();
}
