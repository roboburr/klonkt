/**
 * Op bezoek bij een andere Klonkt, met je eigen speler (shaer-z8fl.2).
 *
 * Staat je speler ergens open (een kamer, zie player-room.js) en ga je via de
 * Cirkel naar een andere Klonkt, dan gaat er een kaartje mee achter de # van de
 * link. Dat deel van een adres stuurt een browser nooit naar de server. De pagina
 * daar haalt het eruit en praat er rechtstreeks mee met jouw Klonkt: haar
 * afspeelknoppen bedienen dan jouw speler. De regels staan in
 * services/PlayerRooms.js.
 *
 * Dit bestand draait op allebei de plekken: het geeft het kaartje mee (lend), en
 * het onthoudt waar je vandaan kwam. Dat staat in localStorage, zodat elk venster
 * van deze site hetzelfde weet; het is van niemand anders en vervalt met de kamer.
 *
 *   { home: 'boiert.eu', ticket | key,      de weg naar huis
 *     tracks: [...],                        wat hier is gestart, om te herkennen
 *     last: { tracks, index, opts },        de laatste vraag
 *     note: { at, what } }                  en wat daarvan te melden is
 */
(function () {
  if (window.pcmsPlayerVisit || !window.pcmsPlayerRoom) return;
  const KEEP = 'klonkt-player-visit';
  const MARK = '#klonkt-player=';
  const HOST = /^[a-z0-9.-]+(:\d{1,5})?$/i;

  function read() {
    try {
      const v = JSON.parse(localStorage.getItem(KEEP) || 'null');
      return v && HOST.test(v.home) && (v.key || v.ticket) ? v : null;
    } catch { return null; }
  }
  function write(v) {
    try { if (v) localStorage.setItem(KEEP, JSON.stringify(v)); else localStorage.removeItem(KEEP); } catch { /* vol of dicht */ }
  }
  const change = (more) => { const v = read(); if (v) write({ ...v, ...more }); };

  let used = '';                       // dit kaartje hebben we al gebruikt

  // ── Aankomen ──
  if (location.hash.startsWith(MARK)) {
    const [home, ticket] = location.hash.slice(MARK.length).split('~');
    try { history.replaceState(history.state, '', location.pathname + location.search); } catch { /* dan blijft het staan */ }
    // Een link van een derde mag niet kiezen wiens speler hier de baas is.
    let from = '';
    try { from = document.referrer && new URL(document.referrer).host; } catch { /* onleesbaar */ }
    if (HOST.test(home) && home !== location.host && ticket && (!from || from === home || from === location.host)) {
      const known = read();
      write({ ...(known?.home === home ? known : {}), home, ticket, key: '' });
    }
  }

  /** De lijn naar huis. Zelfde vorm als die van player-room.js. */
  function line({ hear, down, gone }) {
    let home = '';
    return window.pcmsPlayerRoom.line({
      down,
      gone() { if (read()?.home === home) write(null); gone(); },
      to() {
        const v = read();
        if (!v) return null;
        home = v.home;
        used = v.ticket || '';
        // Een kaartje geldt een keer: kwam de sleutel niet aan, dan is het op.
        return { url: `${location.protocol === 'https:' ? 'wss' : 'ws'}://${home}/ws/player/visit`, first: v.key ? { key: v.key } : { ticket: v.ticket } };
      },
      hear(m) {
        if (m.t === 'key') { change({ key: String(m.key), ticket: '' }); return; }
        if (m.t === 'refused') { refuse(m.why); return; }
        if (m.t === 'room') hear({ t: 'room', id: m.id, name: home, you: false });
        else if (m.t === 'state' || m.t === 'place') hear({ t: m.t, s: m.s && familiar(m.s), name: home });
      },
    });
  }

  /**
   * Wat er thuis speelt, met alleen wat we zelf kunnen nagaan. De titel zoeken we
   * op bij wat hier is gestart; daar komen hoes en link vandaan, niet van buiten.
   */
  function familiar(s) {
    const n = (x) => Number(x) || 0;
    const place = { qid: String(s.qid), index: 0, own: true, playing: !!s.playing, tap: !!s.tap, tape: !!s.tape, wind: n(s.wind), cur: n(s.cur), dur: n(s.dur), bandCur: n(s.bandCur), bandDur: n(s.bandDur), ratio: n(s.ratio) };
    if (!Array.isArray(s.queue)) return place;
    const title = s.queue.length ? String(s.queue[0]?.title || '') : '';
    const known = title && read()?.tracks?.find((t) => sameTitle(t.title, title));
    return { ...place, album: String(s.album || ''), queue: s.queue.length ? [known || { title: title || text.yours }] : [] };
  }
  /** Een lange titel komt afgekort terug. */
  function sameTitle(full, shown) {
    const whole = String(full || '').replace(/\s+/g, ' ').trim();
    return whole === shown || (shown.endsWith('…') && whole.startsWith(shown.slice(0, -1)));
  }

  /** Onthoud wat we vroegen: om het te herkennen, en om het anders hier te spelen. */
  function asked(tracks, index, opts, add) {
    const old = (read()?.tracks || []).filter((t) => !tracks.some((x) => x.url === t.url));
    change({ tracks: [...tracks, ...old].slice(0, 200), last: { tracks, index, opts }, note: { at: Date.now(), what: add ? '' : 'sent' } });
    tell();
  }

  // ── Een melding: het klinkt daar, of het kan niet ──
  const TEXT = {
    nl: { sent: 'Speelt in je speler op {home}', nothing: '{home} kan dit niet afspelen', not_allowed: 'Op {home} mag muziek van elders niet', here: 'Hier luisteren', yours: 'Je eigen speler' },
    de: { sent: 'Läuft in deinem Player auf {home}', nothing: '{home} kann das nicht abspielen', not_allowed: 'Auf {home} ist Musik von anderswo nicht erlaubt', here: 'Hier hören', yours: 'Dein eigener Player' },
    en: { sent: 'Playing in your player on {home}', nothing: '{home} can’t play this', not_allowed: '{home} doesn’t allow music from elsewhere', here: 'Listen here', yours: 'Your own player' },
  };
  const text = TEXT[(document.documentElement.lang || 'en').toLowerCase().slice(0, 2)] || TEXT.en;
  function refuse(why) { change({ note: { at: Date.now(), what: why === 'not_allowed' ? why : 'nothing' } }); tell(); }
  /** In het venster waar je kijkt; dat hoeft niet het venster met de lijn te zijn. */
  function tell() {
    const v = read();
    if (!v?.note?.what || document.hidden || Date.now() - v.note.at > 5000) return;
    window.dispatchEvent(new CustomEvent('pcms:player-note', { detail: {
      text: text[v.note.what].replace('{home}', v.home), button: text.here,
      run: () => window.pcmsAudioPlayer?.listenHere(v.last && { ...v.last.opts, tracks: v.last.tracks, index: v.last.index }),
    } }));
  }

  let onChange = () => {};
  window.addEventListener('storage', (e) => {
    if (e.key !== KEEP && e.key !== null) return;
    onChange();
    let before = null;
    try { before = JSON.parse(e.oldValue || 'null'); } catch { /* onleesbaar */ }
    if (read()?.note?.at !== before?.note?.at) tell();
  });

  // ── Vertrekken ──
  /**
   * Links met data-klonkt gaan naar een andere Klonkt. De link krijgt het kaartje
   * pas bij de klik, en alleen voor die klik: kopieer je hem, dan staat het er
   * niet in. `mayLend` zegt of er een kamer is om mee te nemen.
   */
  function lend(mayLend) {
    function leaving(e) {
      if (e.type === 'auxclick' && e.button !== 1) return;
      const a = e.target.closest?.('a[data-klonkt]');
      if (!a || a.hash || !/^https?:$/.test(a.protocol) || a.origin === location.origin || !mayLend()) return;
      const ticket = [...crypto.getRandomValues(new Uint8Array(20))].map((b) => b.toString(16).padStart(2, '0')).join('');
      fetch('/player/lend', { method: 'POST', keepalive: true, body: new URLSearchParams({ site: a.origin, ticket }) }).catch(() => {});
      const plain = a.getAttribute('href');
      a.setAttribute('href', a.href + MARK + location.host + '~' + ticket);
      setTimeout(() => a.setAttribute('href', plain), 0);
    }
    document.addEventListener('click', leaving, true);
    document.addEventListener('auxclick', leaving, true);
  }

  window.pcmsPlayerVisit = {
    line, asked, lend, refuse,
    home: () => read()?.home || '',
    /** Er ligt een nieuw kaartje: iemand kwam net opnieuw binnen. */
    fresh: () => { const v = read(); return !!v?.ticket && v.ticket !== used; },
    forget: () => write(null),
    watch: (fn) => { onChange = fn; },
  };
})();
