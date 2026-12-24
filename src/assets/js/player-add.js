/**
 * Een nummer, album of bandje in de wachtrij zetten (shaer-z8fl.1).
 *
 * Naast elke afspeelknop komt een knop erbij. Die staan op een stuk of tien
 * plekken, in posts, het Nieuws en de Hub; hier komt hij er in een keer bij, zodat
 * een nieuwe plek hem vanzelf krijgt. De speler zelf staat in audio-player.js.
 */
(function () {
  const TEXT = {
    nl: { add: 'In de wachtrij', added: 'In de wachtrij gezet', first: 'Als eerste' },
    de: { add: 'In die Warteschlange', added: 'Zur Warteschlange hinzugefügt', first: 'Als Nächstes' },
    en: { add: 'Add to queue', added: 'Added to queue', first: 'Play next' },
  };
  const text = TEXT[(document.documentElement.lang || 'en').toLowerCase().slice(0, 2)] || TEXT.en;
  const ICON = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M4 7h16M4 12h10M4 17h7M18 13v8M14 17h8"/></svg>';
  const PLACES = '.post-audio-track:not(.post-audio-track--static), .post-album-track-compact:not(.post-album-track-compact--static), .post-album-header, .post-tape[data-pcms-album] .tape-readout-row';

  const parse = (json) => { try { return JSON.parse(json); } catch { return null; } };
  const from = location.pathname + location.search;

  /** Wat hoort er bij deze plek: { tracks, albumName, asTape }. */
  function at(place) {
    const whole = place.matches('.post-album-header, .tape-readout-row');
    const card = place.closest('[data-hub-queue]');
    if (card) {
      const q = parse(card.dataset.hubQueue);
      if (!q || !Array.isArray(q.tracks)) return null;
      const one = whole ? null : place.querySelector('[data-hub-play]');
      const tracks = one ? q.tracks.filter((t) => t.index === Number(one.dataset.hubPlay)) : q.tracks;
      return { tracks, albumName: q.albumName, asTape: !!q.asTape };
    }
    if (place.dataset.pcmsTrack) {
      const t = parse(place.dataset.pcmsTrack);
      return t && { tracks: [{ ...t, postUrl: from }] };
    }
    const album = place.closest('[data-pcms-album]');
    const all = album && parse(album.dataset.pcmsAlbum);
    if (!Array.isArray(all)) return null;
    const url = whole ? '' : (place.dataset.pcmsTrackUrl || place.querySelector('[data-pcms-track-url]')?.dataset.pcmsTrackUrl);
    const tracks = (url ? all.filter((t) => t.url === url).slice(0, 1) : all).map((t) => ({ ...t, postUrl: from }));
    return { tracks, albumName: album.dataset.pcmsAlbumTitle || '', asTape: album.dataset.pcmsAlbumKind === 'mixtape' };
  }

  function place(scope) {
    for (const el of scope.querySelectorAll(PLACES)) {
      if (el.querySelector(':scope > .queue-add')) continue;
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'queue-add';
      b.title = text.add;
      b.setAttribute('aria-label', text.add);
      b.innerHTML = ICON;
      el.append(b);
    }
  }

  const note = document.createElement('div');
  note.className = 'queue-note';
  note.setAttribute('role', 'status');
  note.hidden = true;
  const words = document.createElement('span');
  const first = document.createElement('button');
  first.type = 'button';
  note.append(words, first);
  document.body.append(note);
  let run = null;
  let timer = 0;
  const hide = () => { note.hidden = true; run = null; };
  function say(message, button, then) {
    words.textContent = message;
    first.textContent = button;
    run = then;
    note.hidden = false;
    clearTimeout(timer);
    timer = setTimeout(hide, 5000);
  }
  // Ook voor de speler zelf, als die iets te melden heeft (player-visit.js).
  window.addEventListener('pcms:player-note', (e) => say(e.detail.text, e.detail.button, e.detail.run));

  document.addEventListener('click', (e) => {
    const button = e.target.closest?.('.queue-add');
    const player = window.pcmsAudioPlayer;
    if (!button || !player) return;
    e.preventDefault();
    e.stopPropagation();
    const what = at(button.parentElement);
    if (!what || !what.tracks.length) return;
    player.enqueue(what.tracks, what);
    say(text.added, text.first, () => window.pcmsAudioPlayer?.enqueue(what.tracks, { ...what, first: true }));
  }, true);
  first.addEventListener('click', () => {
    const then = run;
    hide();
    if (then) then();
  });

  place(document);
  // Wat er later bij komt: een andere pagina, de rest van de lijst, live nieuws.
  let planned = 0;
  new MutationObserver(() => {
    if (!planned) planned = requestAnimationFrame(() => { planned = 0; place(document); });
  }).observe(document.body, { childList: true, subtree: true });
})();
