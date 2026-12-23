const desktop = matchMedia('(min-width: 1000px)');
const wired = new WeakSet();
let refreshWidths;
let refreshSection;
// De beschikbare breedte van het vorige bezoek, per soort dashboard, met de
// vensterbreedte van toen. Bij een paginawissel in een even breed venster zet
// fit() daarmee de kolommen voordat er iets is opgemeten; anders meet de
// browser de hele nieuwe pagina eerst met de standaardbreedtes en daarna nog
// eens. innerWidth lezen vraagt op de desktop geen layout.
const lastTotal = { hub: null, fedi: null };

function storedWidths(key, keys) {
  try {
    const value = JSON.parse(localStorage.getItem(key));
    if (value && keys.every(k => Number.isFinite(value[k]) && value[k] > 0 && value[k] < 1)) return value;
  } catch { /* De standaardbreedtes werken ook zonder opslag. */ }
  return null;
}

function wireColumns(layout) {
  const isHub = layout.hasAttribute('data-fd-hub-page');
  const colDefs = isHub
    ? [
        { key: 'left', el: layout.querySelector('#hub-channels') },
        { key: 'center', el: layout.querySelector('#hub-feed') },
        { key: 'right', el: layout.querySelector('#speler') },
      ]
    : [
        { key: 'left', el: layout.querySelector('#connect') },
        { key: 'center', el: layout.querySelector('#krant') },
        { key: 'player', el: layout.querySelector('#speler') },
        { key: 'right', el: layout.querySelector('#berichten') },
      ];
  if (colDefs.some(c => !c.el)) return;
  const colKeys = colDefs.map(c => c.key);
  const storageKey = isHub ? 'klonkt.hub.columns.v2' : 'klonkt.fediverse.columns.v2';
  const dividers = [...layout.querySelectorAll('[data-fd-divider]')];
  const dividerPairs = isHub
    ? { left: ['left', 'center'], right: ['center', 'right'] }
    : { left: ['left', 'center'], player: ['center', 'player'], right: ['player', 'right'] };
  let preferences = storedWidths(storageKey, colKeys);
  let drag = null;
  const widths = () => Object.fromEntries(colDefs.map(c => [c.key, c.el.getBoundingClientRect().width]));
  const clamp = (value, min, max) => Math.min(max, Math.max(min, value));

  // Alleen stijl, geen layout: de minima en de breedte van een scheider.
  function cssNumber(name) {
    return parseFloat(getComputedStyle(layout).getPropertyValue('--fd-' + name));
  }
  function minWidths() {
    return Object.fromEntries(colKeys.map(k => [k, cssNumber(k + '-min') || 180]));
  }

  function space() {
    const dividerSize = cssNumber('divider-size') || 14;
    return {
      total: layout.clientWidth - dividers.length * dividerSize,
      mins: minWidths(),
    };
  }

  function applyAll(pxMap) {
    for (const k of colKeys) {
      if (Number.isFinite(pxMap[k])) layout.style.setProperty('--fd-' + k, pxMap[k] + 'px');
    }
    updateLabels();
    window.pcmsAudioPlayer?.syncStage?.();
  }

  function fit(remembered) {
    if (!layout.isConnected || !desktop.matches || drag) return;
    const { total, mins } = remembered > 0 ? { total: remembered, mins: minWidths() } : space();
    if (!Number.isFinite(total) || total <= 0) return;
    lastTotal[isHub ? 'hub' : 'fedi'] = { total, viewport: innerWidth };
    if (preferences) {
      const minSum = colKeys.reduce((s, k) => s + mins[k], 0);
      const avail = Math.max(0, total - minSum);
      const desired = Object.fromEntries(colKeys.map(k => [k, Math.max(mins[k], preferences[k] * total)]));
      const extraSum = colKeys.reduce((s, k) => s + (desired[k] - mins[k]), 0);
      const scale = extraSum > 0 ? Math.min(1, avail / extraSum) : 1;
      const out = Object.fromEntries(colKeys.map(k => [k, mins[k] + (desired[k] - mins[k]) * scale]));
      // Keep exact total by absorbing rounding into center.
      const sum = colKeys.reduce((s, k) => s + out[k], 0);
      out.center = Math.max(mins.center, out.center + (total - sum));
      applyAll(out);
      return;
    }
    updateLabels();
    window.pcmsAudioPlayer?.syncStage?.();
  }

  function bounds(side) {
    const pair = dividerPairs[side];
    if (!pair) return [180, 600];
    const [a, b] = pair;
    const { mins } = space();
    const cur = widths();
    const pairSum = cur[a] + cur[b];
    const minA = mins[a];
    const maxA = Math.max(minA, pairSum - mins[b]);
    return [minA, maxA];
  }

  function updateLabels() {
    const current = widths();
    for (const handle of dividers) {
      const side = handle.dataset.fdDivider;
      const pair = dividerPairs[side];
      if (!pair) continue;
      const [min, max] = bounds(side);
      for (const [name, value] of Object.entries({ min, max, now: current[pair[0]] })) {
        handle.setAttribute('aria-value' + name, Math.round(value));
      }
    }
  }

  function applyPair(side, newLeftWidth) {
    const pair = dividerPairs[side];
    if (!pair) return;
    const [a, b] = pair;
    const cur = widths();
    const pairSum = cur[a] + cur[b];
    const [minA, maxA] = bounds(side);
    const clampedA = clamp(newLeftWidth, minA, maxA);
    const next = { ...cur, [a]: clampedA, [b]: Math.max(0, pairSum - clampedA) };
    applyAll(next);
  }

  function save() {
    const { total } = space();
    if (!Number.isFinite(total) || total <= 0) return;
    const cur = widths();
    preferences = Object.fromEntries(colKeys.map(k => [k, cur[k] / total]));
    try { localStorage.setItem(storageKey, JSON.stringify(preferences)); } catch { /* Geen opslagtoegang. */ }
  }

  for (const handle of dividers) {
    const side = handle.dataset.fdDivider;
    const pair = dividerPairs[side];
    if (!pair) continue;
    handle.addEventListener('pointerdown', event => {
      if (!desktop.matches || drag || event.button !== 0) return;
      drag = { id: event.pointerId, x: event.clientX, start: widths()[pair[0]] };
      handle.setPointerCapture(event.pointerId);
      layout.classList.add('is-resizing');
      handle.classList.add('is-dragging');
    });
    handle.addEventListener('pointermove', event => {
      if (drag?.id === event.pointerId && handle.hasPointerCapture(event.pointerId)) {
        applyPair(side, drag.start + (event.clientX - drag.x));
      }
    });
    function finish(event, persist) {
      if (drag?.id !== event.pointerId || !handle.classList.contains('is-dragging')) return;
      drag = null;
      layout.classList.remove('is-resizing');
      handle.classList.remove('is-dragging');
      if (persist && desktop.matches) save();
      else if (!preferences) {
        for (const k of colKeys) layout.style.removeProperty('--fd-' + k);
      }
      fit();
    }
    handle.addEventListener('pointerup', event => finish(event, true));
    handle.addEventListener('lostpointercapture', event => finish(event, false));
    handle.addEventListener('keydown', event => {
      if (!desktop.matches || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      event.preventDefault();
      const [min, max] = bounds(side);
      const delta = (event.key === 'ArrowLeft' ? -1 : 1) * (event.shiftKey ? 40 : 16);
      applyPair(side, event.key === 'Home' ? min : event.key === 'End' ? max : widths()[pair[0]] + delta);
      save();
    });
  }
  const memo = lastTotal[isHub ? 'hub' : 'fedi'];
  const remembered = memo?.viewport === innerWidth ? memo.total : 0;
  fit(remembered);
  refreshWidths = () => fit();
  if (remembered > 0) {
    requestAnimationFrame(() => {
      // Vangnet, nog voor het tekenen: is de ruimte toch anders (bijvoorbeeld
      // een schuifbalk die erbij kwam), dan alsnog passen.
      if (layout.isConnected && Math.abs(space().total - remembered) >= 1) fit();
    });
  }
}

function fmtTime(s) {
  if (!s || isNaN(s) || !isFinite(s)) return '0:00';
  const m = Math.floor(s / 60), sec = Math.floor(s % 60);
  return m + ':' + (sec < 10 ? '0' : '') + sec;
}

function clipMediaLabel(raw, max = 80) {
  const s = String(raw || '').replace(/\s+/g, ' ').trim();
  if (s.length <= max) return s;
  const cut = s.slice(0, max - 1);
  const sp = cut.lastIndexOf(' ');
  return (sp > max * 0.55 ? cut.slice(0, sp) : cut).trimEnd() + '\u2026';
}

function wireHubSyncPlayer(layout) {
  const syncRoot = layout.querySelector('#fd-hub-player-sync');
  if (!syncRoot) return;
  const ICONS = {
    play: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 4l12 8-12 8z" fill="currentColor"/></svg>',
    pause: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 4h4v16H7zM13 4h4v16h-4z" fill="currentColor"/></svg>',
    prev: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 5v14M20 5l-11 7 11 7V5z" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    next: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M17 5v14M4 5l11 7-11 7V5z" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    rew: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M11 12l9-7v14zM2 12l9-7v14z" fill="currentColor"/></svg>',
    ff: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M13 12L4 5v14zM22 12l-9-7v14z" fill="currentColor"/></svg>',
  };
  const slot = syncRoot.querySelector('#hub-player-slot');
  const card = syncRoot.querySelector('#hub-sync-card');
  const tapeEl = syncRoot.querySelector('#hub-sync-tape');
  const tapeTitleEl = syncRoot.querySelector('#hub-sync-tape-title');
  const tapeArtistEl = syncRoot.querySelector('#hub-sync-tape-artist');
  const tapeSideEl = syncRoot.querySelector('#hub-sync-tape-side');
  const tapePackL = tapeEl?.querySelector('.tape-pack--left');
  const tapePackR = tapeEl?.querySelector('.tape-pack--right');
  const coverEl = syncRoot.querySelector('#hub-sync-cover');
  const titleEl = syncRoot.querySelector('#hub-sync-title');
  const artistEl = syncRoot.querySelector('#hub-sync-artist');
  const controlsEl = syncRoot.querySelector('#hub-sync-controls');
  const playBtn = syncRoot.querySelector('[data-hub-ctrl="play"]');
  const stopBtn = syncRoot.querySelector('[data-hub-ctrl="stop"]');
  const prevBtn = syncRoot.querySelector('[data-hub-ctrl="prev"]');
  const nextBtn = syncRoot.querySelector('[data-hub-ctrl="next"]');
  const timeEl = syncRoot.querySelector('#hub-sync-time');
  const seekEl = syncRoot.querySelector('#hub-sync-seek');
  const seekFill = syncRoot.querySelector('#hub-sync-seek-fill');
  const queueWrap = syncRoot.querySelector('#hub-sync-queue-wrap');
  const queueList = syncRoot.querySelector('#hub-sync-queue');
  const emptyTitle = titleEl?.textContent || '';
  let lastQueueSig = '';

  function renderState(st) {
    if (!syncRoot.isConnected || !st) return;
    const hasTrack = Array.isArray(st.queue) && st.queue.length > 0;
    const curTrack = hasTrack ? (st.queue[st.currentIndex] || st.queue[0]) : null;
    const stage = document.getElementById('pcms-embed-stage');
    const embedProvider = String(curTrack?.embed?.provider || st.embedProvider || '').toLowerCase();
    const showSlot = !!(curTrack && st.isEmbed && (st.isVideo || st.isVisualEmbed || (stage && !stage.classList.contains('is-audio-only'))));

    if (slot) {
      const isAudioEmbed = showSlot && !st.isVideo;
      const isKlonktEmbed = showSlot && embedProvider === 'klonkt';
      const changed = slot.hidden === showSlot
        || slot.classList.contains('is-audio-embed') !== isAudioEmbed
        || slot.classList.contains('is-klonkt-embed') !== isKlonktEmbed;
      slot.hidden = !showSlot;
      slot.classList.toggle('is-audio-embed', isAudioEmbed);
      slot.classList.toggle('is-klonkt-embed', isKlonktEmbed);
      if (changed) window.pcmsAudioPlayer?.syncStage?.();
    }

    const isAudio = !!curTrack && !st.isVideo;
    if (card) card.classList.toggle('is-audio-large', !!curTrack && !showSlot);

    const setPackR = (el, r) => {
      if (!el) return;
      const val = typeof r === 'number' ? r.toFixed(1) : String(r);
      el.setAttribute('r', val);
      el.style.r = val + 'px';
    };

    if (!curTrack) {
      if (tapeEl) {
        tapeEl.hidden = true;
        tapeEl.classList.remove('is-playing', 'is-winding', 'is-winding-back');
        setPackR(tapePackL, '33');
        setPackR(tapePackR, '19');
      }
      if (coverEl) { coverEl.style.backgroundImage = ''; coverEl.hidden = true; }
      if (titleEl) titleEl.textContent = emptyTitle;
      if (artistEl) artistEl.textContent = '';
      if (controlsEl) controlsEl.hidden = true;
      if (seekEl) seekEl.hidden = true;
      if (queueWrap) queueWrap.hidden = true;
      return;
    }

    const isTape = !!st.tapeMode && !showSlot;
    if (card) card.classList.toggle('is-tape-mode', isTape);
    if (tapeEl) {
      tapeEl.hidden = !isTape;
      tapeEl.classList.toggle('is-playing', isTape && !!st.isPlaying);
      const windDir = isTape ? (Number(st.windDir) || Number(window.pcmsAudioPlayer?.windDirection?.()) || 0) : 0;
      const windingNow = windDir !== 0 || (isTape && !!window.pcmsAudioPlayer?.isWinding?.());
      tapeEl.classList.toggle('is-winding', windingNow);
      tapeEl.classList.toggle('is-winding-back', windingNow && windDir < 0);
      if (prevBtn) prevBtn.classList.toggle('is-winding', windingNow && windDir < 0);
      if (nextBtn) nextBtn.classList.toggle('is-winding', windingNow && windDir > 0);
      if (isTape) {
        if (tapeTitleEl) tapeTitleEl.textContent = clipMediaLabel(st.albumName || curTrack.title || 'Mixtape', 54);
        if (tapeArtistEl) tapeArtistEl.textContent = clipMediaLabel(curTrack.title || curTrack.artist || '', 60);
        const tapeTotal = Number(st.tapeDur) || 0;
        if (tapeSideEl) tapeSideEl.textContent = tapeTotal > 0 ? `SIDE A · ${fmtTime(tapeTotal)}` : 'SIDE A';
        const ratio = typeof st.tapeRatio === 'number'
          ? Math.max(0, Math.min(1, st.tapeRatio))
          : (st.dur > 0 ? Math.max(0, Math.min(1, st.cur / st.dur)) : 0);
        setPackR(tapePackL, 33 - ratio * 14);
        setPackR(tapePackR, 19 + ratio * 14);
      } else {
        setPackR(tapePackL, '33');
        setPackR(tapePackR, '19');
      }
    }

    const displayTitle = clipMediaLabel(st.tapeMode ? (st.albumName || curTrack.title || 'Mixtape') : (curTrack.title || 'Untitled'), 80);
    const rawSub = st.tapeMode
      ? (curTrack.title || curTrack.artist || '')
      : (curTrack.artist || (st.albumName && st.albumName !== curTrack.title ? st.albumName : ''));
    if (titleEl) titleEl.textContent = displayTitle;
    if (artistEl) artistEl.textContent = clipMediaLabel(rawSub, 68);
    if (coverEl) {
      coverEl.style.backgroundImage = curTrack.cover ? `url("${curTrack.cover}")` : '';
      coverEl.hidden = !curTrack.cover || showSlot || isTape;
    }
    const isIframeVideo = embedProvider === 'youtube' || embedProvider === 'vimeo' || embedProvider === 'peertube';
    const showControls = (!isAudio || isTape) && !isIframeVideo;
    if (controlsEl) controlsEl.hidden = !showControls;
    if (seekEl) {
      seekEl.hidden = !showControls;
      seekEl.classList.remove('is-readonly');
    }
    if (showControls) {
      if (stopBtn) stopBtn.hidden = !st.tapeMode;
      if (playBtn) {
        playBtn.innerHTML = st.tapeMode ? ICONS.play : (st.isPlaying ? ICONS.pause : ICONS.play);
        playBtn.classList.toggle('is-pauze', !!(st.tapeMode && st.isPlaying));
        playBtn.setAttribute('aria-pressed', st.tapeMode ? (st.isPlaying ? 'true' : 'false') : '');
        playBtn.setAttribute('aria-label', st.tapeMode ? 'Afspelen' : (st.isPlaying ? 'Pauzeren' : 'Afspelen'));
      }
      if (prevBtn) prevBtn.innerHTML = st.tapeMode ? ICONS.rew : ICONS.prev;
      if (nextBtn) nextBtn.innerHTML = st.tapeMode ? ICONS.ff : ICONS.next;
      if (timeEl) timeEl.textContent = `${fmtTime(st.cur)} / ${fmtTime(st.dur)}`;
      // Een bandje vult over de hele band, met dezelfde weging als de spoelen.
      const fillRatio = (st.tapeMode && typeof st.tapeRatio === 'number')
        ? Math.max(0, Math.min(1, st.tapeRatio))
        : (st.dur > 0 ? Math.max(0, Math.min(1, st.cur / st.dur)) : 0);
      if (seekFill) seekFill.style.width = (fillRatio * 100) + '%';
    }

    if (queueWrap && queueList) {
      queueWrap.hidden = st.queue.length < 2;
      queueList.classList.toggle('is-tape', !!st.tapeMode);
      const sig = JSON.stringify([st.currentIndex, !!st.tapeMode, st.queue.map(q => q.title)]);
      if (sig !== lastQueueSig) {
        lastQueueSig = sig;
        queueList.replaceChildren();
        st.queue.forEach((item, idx) => {
          const li = document.createElement('li');
          if (idx === st.currentIndex) li.classList.add('is-current');
          li.dataset.idx = String(idx);
          const num = document.createElement('span');
          num.textContent = `${idx + 1}.`;
          const name = document.createElement('span');
          name.textContent = clipMediaLabel(item.title || 'Untitled', 72);
          li.append(num, name);
          queueList.appendChild(li);
        });
      }
    }
  }

  // Alle Hub-knoppen (feed + recent gespeeld) starten dezelfde pcmsAudioPlayer.
  layout.addEventListener('click', event => {
    const button = event.target.closest('[data-hub-play]');
    if (!button || !window.pcmsAudioPlayer) return;
    const item = button.closest('[data-hub-queue]');
    if (!item) return;
    try {
      const data = JSON.parse(item.dataset.hubQueue);
      if (!Array.isArray(data.tracks) || !data.tracks.length) return;
      const playIndex = Number(button.dataset.hubPlay);
      const startIdx = Math.max(0, data.tracks.findIndex(t => t.index === playIndex));
      const curState = window.pcmsAudioPlayer.getState?.();
      const sameTape = !!data.asTape && !!curState?.tapeMode
        && Array.isArray(curState.queue) && curState.queue.length === data.tracks.length
        && data.tracks.every((t, idx) => curState.queue[idx]?.url === t.url);
      if (sameTape && window.pcmsAudioPlayer.jumpTo) {
        window.pcmsAudioPlayer.jumpTo(startIdx);
        window.pcmsAudioPlayer.openSheet?.();
      } else {
        window.pcmsAudioPlayer.setQueue(data.tracks, startIdx, {
          albumName: data.albumName || '',
          asTape: !!data.asTape,
        });
      }
    } catch { /* Ongeldige queue-metadata negeren. */ }
  });

  let windActive = false;
  let windStartedAt = 0;
  let lastWindReleaseAt = 0;
  const stopHubWind = () => {
    if (!syncRoot.isConnected) {
      window.removeEventListener('pointerup', stopHubWind);
      window.removeEventListener('pointercancel', stopHubWind);
      window.removeEventListener('blur', stopHubWind);
      windActive = false;
      return;
    }
    if (!windActive) return;
    windActive = false;
    if (Date.now() - windStartedAt >= 140) lastWindReleaseAt = Date.now();
    window.pcmsAudioPlayer?.stopWind?.();
    if (tapeEl) tapeEl.classList.remove('is-winding', 'is-winding-back');
    if (prevBtn) prevBtn.classList.remove('is-winding');
    if (nextBtn) nextBtn.classList.remove('is-winding');
  };
  syncRoot.addEventListener('pointerdown', event => {
    const ctrl = event.target.closest('[data-hub-ctrl="prev"], [data-hub-ctrl="next"]');
    const p = window.pcmsAudioPlayer;
    if (!ctrl || !p || !p.isTape?.() || event.button !== 0) return;
    const dir = ctrl.dataset.hubCtrl === 'next' ? 1 : -1;
    windActive = true;
    windStartedAt = Date.now();
    p.startWind?.(dir);
    ctrl.classList.add('is-winding');
    if (tapeEl) {
      tapeEl.classList.add('is-winding');
      tapeEl.classList.toggle('is-winding-back', dir < 0);
    }
  });
  window.addEventListener('pointerup', stopHubWind);
  window.addEventListener('pointercancel', stopHubWind);
  window.addEventListener('blur', stopHubWind);

  syncRoot.addEventListener('click', event => {
    const ctrl = event.target.closest('[data-hub-ctrl]');
    const p = window.pcmsAudioPlayer;
    if (ctrl && p) {
      const act = ctrl.dataset.hubCtrl;
      if (act === 'play') {
        if (p.isTape?.()) { if (!p.isPlaying()) p.play(); }
        else { p.isPlaying() ? p.pause() : p.play(); }
      }
      else if (act === 'stop') {
        p.pause();
        if (playBtn) {
          playBtn.classList.remove('is-pauze');
          playBtn.setAttribute('aria-pressed', 'false');
        }
        if (tapeEl) tapeEl.classList.remove('is-playing', 'is-winding', 'is-winding-back');
      }
      else if (act === 'prev') {
        if (p.isTape()) { if (Date.now() - lastWindReleaseAt >= 260) p.seekBy(-5); }
        else p.prev();
      }
      else if (act === 'next') {
        if (p.isTape()) { if (Date.now() - lastWindReleaseAt >= 260) p.seekBy(5); }
        else p.next();
      }
      return;
    }
    if (event.target.closest('#hub-sync-tape') && p) {
      p.isPlaying() ? p.pause() : p.play();
      return;
    }
    const li = event.target.closest('#hub-sync-queue li[data-idx]');
    if (li && p && !p.isTape()) {   // op een bandje kies je geen nummer (shaer-tmyn)
      p.jumpTo(Number(li.dataset.idx));
    }
  });

  if (seekEl) {
    seekEl.addEventListener('click', event => {
      const p = window.pcmsAudioPlayer;
      if (!p?.seekToRatio) return;
      const rect = seekEl.getBoundingClientRect();
      if (rect.width > 0) p.seekToRatio((event.clientX - rect.left) / rect.width);
    });
    seekEl.addEventListener('keydown', event => {
      const p = window.pcmsAudioPlayer;
      if (!p?.seekBy) return;
      if (event.key === 'ArrowLeft') { event.preventDefault(); p.seekBy(-5); }
      else if (event.key === 'ArrowRight') { event.preventDefault(); p.seekBy(5); }
    });
  }

  const onUpdate = ({ detail }) => {
    if (!syncRoot.isConnected) {
      window.removeEventListener('pcms:player-update', onUpdate);
      return;
    }
    renderState(detail);
  };
  window.addEventListener('pcms:player-update', onUpdate);
  const onHubPlayed = () => {
    const curRecent = layout.querySelector('#hub-recent-plays');
    const url = curRecent?.dataset?.hubRecentUrl;
    if (!curRecent || !curRecent.isConnected || !url) {
      window.removeEventListener('pcms:hub-played', onHubPlayed);
      return;
    }
    fetch(url, { credentials: 'same-origin', cache: 'no-store' })
      .then(res => (res.ok ? res.text() : ''))
      .then(html => {
        if (!html) return;
        const tpl = document.createElement('template');
        tpl.innerHTML = html.trim();
        const nextSection = tpl.content.querySelector('#hub-recent-plays');
        const target = layout.querySelector('#hub-recent-plays');
        if (nextSection && target && target.isConnected) target.replaceWith(nextSection);
      })
      .catch(() => {});
  };
  window.addEventListener('pcms:hub-played', onHubPlayed);
  if (window.pcmsAudioPlayer?.getState) renderState(window.pcmsAudioPlayer.getState());
  return () => {
    window.removeEventListener('pcms:player-update', onUpdate);
    window.removeEventListener('pcms:hub-played', onHubPlayed);
  };
}

function wireFediRecentPlays(layout) {
  const section = layout.querySelector('#fedi-recent-plays');
  if (!section) return;
  const listEl = section.querySelector('[data-fedi-recent-list]');
  const emptyEl = section.querySelector('[data-fedi-recent-empty-el]');
  const playLabel = section.dataset.fediRecentPlay || 'Play';
  const readRecent = () => {
    try {
      const raw = JSON.parse(localStorage.getItem('klonkt.recent.plays') || '[]');
      return Array.isArray(raw) ? raw.filter((it) => it && it.embed?.provider !== 'klonkt') : [];
    } catch { return []; }
  };
  const render = () => {
    if (!section.isConnected) return;
    const items = readRecent();
    if (!items.length) {
      if (emptyEl) emptyEl.hidden = false;
      if (listEl) { listEl.hidden = true; listEl.replaceChildren(); }
      return;
    }
    if (emptyEl) emptyEl.hidden = true;
    if (!listEl) return;
    listEl.hidden = false;
    listEl.replaceChildren();
    items.slice(0, 12).forEach((item, idx) => {
      const li = document.createElement('li');
      li.className = 'hub-recent-item';
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'btn hub-recent-play';
      btn.setAttribute('aria-label', playLabel);
      btn.innerHTML = '<svg width="20" height="20" viewBox="0 0 24 24" aria-hidden="true"><path d="M8 4l12 8-12 8z" fill="currentColor"/></svg>';
      btn.addEventListener('click', () => {
        if (!window.pcmsAudioPlayer?.setQueue) return;
        const tracks = Array.isArray(item.tracks) && item.tracks.length ? item.tracks : [item];
        const startIdx = (!item.tape && Number.isInteger(item.startIndex) && item.startIndex >= 0 && item.startIndex < tracks.length) ? item.startIndex : 0;
        window.pcmsAudioPlayer.setQueue(tracks, startIdx, {
          albumName: item.tape ? (item.album || item.title || 'Mixtape') : (item.album || ''),
          asTape: !!item.tape,
        });
      });
      const meta = document.createElement('div');
      meta.className = 'hub-recent-meta';
      const titleText = clipMediaLabel(item.tape ? (item.album || item.title || 'Mixtape') : (item.title || item.artist || 'Audio'), 72);
      const title = document.createElement('span');
      title.className = 'hub-recent-title';
      title.textContent = titleText;
      meta.appendChild(title);
      const trackCountPart = (item.tape && Array.isArray(item.tracks) && item.tracks.length > 1)
        ? `${item.tracks.length} tracks` : '';
      const albumPart = (!item.tape && item.album && item.album !== item.title && item.album !== item.artist)
        ? clipMediaLabel(item.album, 48) : '';
      const artistPart = item.artist ? clipMediaLabel(item.artist, 48) : '';
      const subParts = [artistPart, trackCountPart || albumPart].filter(Boolean);
      if (subParts.length) {
        const sub = document.createElement('small');
        sub.className = 'fd-handle';
        sub.textContent = clipMediaLabel(subParts.join(' — '), 64);
        meta.appendChild(sub);
      }
      li.append(btn, meta);
      const aside = document.createElement('div');
      aside.className = 'hub-recent-aside';
      if (item.badge) {
        const badge = document.createElement('span');
        badge.className = 'hub-media-badge';
        badge.textContent = item.badge;
        aside.appendChild(badge);
      }
      const count = document.createElement('span');
      count.className = 'hub-recent-count';
      count.textContent = `${Number(item.playCount) || 1}\u00d7`;
      aside.appendChild(count);
      li.appendChild(aside);
      li.dataset.recentIdx = String(idx);
      listEl.appendChild(li);
    });
  };
  const onUpdate = () => {
    if (!section.isConnected) {
      window.removeEventListener('pcms:recent-plays', onUpdate);
      window.removeEventListener('storage', onStorage);
      return;
    }
    render();
  };
  const onStorage = (e) => { if (e.key === 'klonkt.recent.plays') onUpdate(); };
  window.addEventListener('pcms:recent-plays', onUpdate);
  window.addEventListener('storage', onStorage);
  render();
}

function wireViewState(layout) {
  const isHub = layout.hasAttribute('data-fd-hub-page');
  const key = isHub ? 'klonkt.viewstate.hub' : 'klonkt.viewstate.fedi';
  const paneIds = isHub ? ['hub-channels', 'hub-feed', 'speler'] : ['connect', 'krant', 'speler', 'berichten'];
  const read = () => {
    try { return JSON.parse(sessionStorage.getItem(key) || '{}') || {}; } catch { return {}; }
  };
  const save = () => {
    if (!layout.isConnected) return;
    const scrolls = {};
    for (const id of paneIds) {
      const el = layout.querySelector('#' + id);
      if (el) scrolls[id] = el.scrollTop;
    }
    const snap = { url: location.pathname + location.search + location.hash, scrolls, winY: window.scrollY };
    try { sessionStorage.setItem(key, JSON.stringify(snap)); } catch {}
  };
  const restore = () => {
    const snap = read();
    if (!snap.scrolls) return;
    requestAnimationFrame(() => {
      for (const id of paneIds) {
        const el = layout.querySelector('#' + id);
        if (el && Number.isFinite(snap.scrolls[id]) && snap.scrolls[id] > 0) el.scrollTop = snap.scrolls[id];
      }
      if (!desktop.matches && Number.isFinite(snap.winY) && snap.winY > 0) {
        window.scrollTo({ top: snap.winY, behavior: 'instant' });
      }
    });
  };
  let timer = 0;
  const scheduleSave = () => {
    if (timer) return;
    timer = setTimeout(() => { timer = 0; save(); }, 180);
  };
  for (const id of paneIds) {
    const el = layout.querySelector('#' + id);
    el?.addEventListener('scroll', scheduleSave, { passive: true });
  }
  window.addEventListener('scroll', scheduleSave, { passive: true });
  layout.addEventListener('htmx:afterSwap', save);
  save();
  restore();
}

function wireSections(layout) {
  const nav = layout.parentElement.querySelector('.fd-jumps');
  const subNav = layout.parentElement.querySelector('.fd-hub-mobile-subtabs');
  const links = [
    ...(nav ? [...nav.querySelectorAll('a[href^="#"]')] : []),
    ...(subNav ? [...subNav.querySelectorAll('a[href^="#"]')] : []),
  ];
  const sections = new Map(links.map(link => {
    const id = link.hash.slice(1);
    return [id, layout.querySelector('#' + id)];
  }));
  const positions = new Map();
  let current;

  function show(id, reset = false) {
    if (id === current && !reset) return;
    const previous = current;
    if (!desktop.matches && previous && previous !== id) positions.set(previous, window.scrollY);
    current = id;
    for (const [sectionId, section] of sections) section?.toggleAttribute('data-fd-inactive', sectionId !== id);
    for (const link of links) {
      if (link.hash === '#' + id) link.setAttribute('aria-current', 'location');
      else link.removeAttribute('aria-current');
    }
    layout.setAttribute('data-fd-ready', '');
    if (!desktop.matches) {
      if (previous || id !== layout.dataset.fdStart) window.scrollTo({ top: reset ? 0 : positions.get(id) || 0, behavior: 'instant' });
      layout.dispatchEvent(new Event('fd:section-changed', { bubbles: true }));
    }
    window.pcmsAudioPlayer?.syncStage?.();
  }

  function open(id, reset = false) {
    if (location.hash !== '#' + id) history.pushState(history.state, '', '#' + id);
    show(id, reset);
  }

  const onNavClick = event => {
    const link = event.target.closest('a');
    if (!links.includes(link) || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    open(link.hash.slice(1));
  };
  nav?.addEventListener('click', onNavClick);
  subNav?.addEventListener('click', onNavClick);

  wireHubSyncPlayer(layout);
  wireFediRecentPlays(layout);
  wireViewState(layout);

  const connectDetails = new WeakMap();
  layout.addEventListener('htmx:beforeSwap', ({ detail }) => {
    if (detail.target?.id !== 'fd-contacts' || !detail.shouldSwap) return;
    connectDetails.set(detail.xhr, new Set(
      [...detail.target.querySelectorAll('details[open]')].map(entry => entry.dataset.fdConnectKey),
    ));
  });
  layout.addEventListener('htmx:afterSwap', ({ detail }) => {
    if (detail.elt?.id === 'fd-contacts') {
      const open = connectDetails.get(detail.xhr);
      if (open) {
        for (const entry of detail.elt.querySelectorAll('[data-fd-connect-key]')) {
          entry.open = open.has(entry.dataset.fdConnectKey);
        }
      }
    }
    if (detail.elt?.id === 'fd-contacts' || detail.elt?.id === 'reader-feed') {
      const feed = layout.querySelector('#reader-feed');
      const actor = feed?.dataset.fdSelectedActor || '';
      for (const link of layout.querySelectorAll('a[data-fd-actor]')) {
        if (link.dataset.fdActor === actor) link.setAttribute('aria-current', 'true');
        else link.removeAttribute('aria-current');
      }
    }
    if (detail.elt?.id === 'fd-hub-channels' || detail.elt?.id === 'reader-feed') {
      const feed = layout.querySelector('#reader-feed');
      const actor = feed?.dataset.fdSelectedActor || '';
      for (const link of layout.querySelectorAll('a[data-fd-hub-actor]')) {
        if (link.dataset.fdHubActor === actor) link.setAttribute('aria-current', 'true');
        else link.removeAttribute('aria-current');
      }
    }
    if (!desktop.matches && detail.elt?.id === 'reader-feed') {
      if (current === 'connect' && detail.requestConfig?.elt?.closest('#fd-contacts')) {
        open('krant', true);
        sections.get('krant')?.focus({ preventScroll: true });
      }
      if (current === 'hub-channels' && detail.requestConfig?.elt?.closest('#fd-hub-channels')) {
        open('hub-feed', true);
        sections.get('hub-feed')?.focus({ preventScroll: true });
      }
    }
  });

  function sync() {
    if (!layout.isConnected) return;
    const hash = location.hash.slice(1);
    show(sections.has(hash) ? hash : layout.dataset.fdStart);
  }
  refreshSection = sync;
  sync();
}

function wireHubStatusLightbox(layout) {
  const dialog = document.getElementById('hub-status-dialog');
  if (!dialog) return;
  const statusUrl = dialog.dataset.hubStatusUrl || '/hub/status';
  const joinUrl = dialog.dataset.hubJoinUrl || '/hub/join';
  const leaveUrl = dialog.dataset.hubLeaveUrl || '/hub/leave';
  const hubBaseUrl = dialog.dataset.hubBaseUrl || '/hub';
  let strings = {};
  try { strings = JSON.parse(dialog.dataset.hubStrings || '{}'); } catch {}

  const hero = dialog.querySelector('[data-hub-hero]');
  const heroTitle = dialog.querySelector('[data-hub-hero-title]');
  const heroDesc = dialog.querySelector('[data-hub-hero-desc]');
  const noteEl = dialog.querySelector('[data-hub-note]');
  const channelCard = dialog.querySelector('[data-hub-channel-card]');
  const channelName = dialog.querySelector('[data-hub-channel-name]');
  const channelVerified = dialog.querySelector('[data-hub-channel-verified]');
  const channelTracks = dialog.querySelector('[data-hub-channel-tracks]');
  const joinBtn = dialog.querySelector('[data-hub-join-btn]');
  const refreshBtn = dialog.querySelector('[data-hub-refresh-btn]');
  const viewChannelBtn = dialog.querySelector('[data-hub-view-channel]');
  const extLink = dialog.querySelector('[data-hub-ext-link]');
  const settingsWrap = dialog.querySelector('[data-hub-settings]');
  const leaveOpenBtn = dialog.querySelector('[data-hub-leave-open]');
  const leaveConfirmBox = dialog.querySelector('[data-hub-leave-confirm]');
  const leaveDoBtn = dialog.querySelector('[data-hub-leave-do]');

  let pollTimer = null;
  let currentChannelActor = '';

  function stopPolling() {
    if (pollTimer) { clearTimeout(pollTimer); pollTimer = null; }
  }

  function stepState(state) {
    if (state === 'live') return { s1: 'done', s2: 'done', s3: 'done' };
    if (state === 'syncing') return { s1: 'done', s2: 'active', s3: 'active' };
    if (state === 'checking' || state === 'pending_guardian') return { s1: 'done', s2: 'active', s3: 'pending' };
    return { s1: 'active', s2: 'pending', s3: 'pending' };
  }

  function syncSidebarButton(snap) {
    const btn = layout.querySelector('[data-hub-status-open]');
    if (!btn || !snap) return;
    const isLive = snap.state === 'live' || snap.state === 'syncing';
    const isChecking = snap.state === 'checking' || snap.state === 'pending_guardian';
    btn.classList.toggle('is-live', isLive);
    btn.classList.toggle('is-checking', isChecking);
    const ico = btn.querySelector('.conn-hub-flashy-icon');
    if (ico) {
      ico.innerHTML = isLive
        ? '<span class="conn-hub-live-dot"></span>'
        : '<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2l2.1 5.9L20 10l-5.9 2.1L12 18l-2.1-5.9L4 10l5.9-2.1z"/></svg>';
    }
    const lbl = btn.querySelector('.conn-hub-flashy-label');
    if (lbl) {
      lbl.textContent = isLive ? (strings.onBtn || lbl.textContent) : (strings.addBtn || lbl.textContent);
    }
  }

  function applyStatus(snap, message) {
    if (!snap || !dialog.isConnected) return;
    const state = snap.state || 'idle';
    dialog.dataset.hubState = state;
    if (hero) hero.className = 'hub-status-hero is-' + state;
    const copy = strings.states?.[state] || strings.states?.idle || {};
    if (heroTitle && copy.title) heroTitle.textContent = copy.title;
    if (heroDesc && copy.desc) heroDesc.textContent = copy.desc;

    if (noteEl) {
      noteEl.textContent = message || '';
      noteEl.hidden = !message;
    }

    const steps = stepState(state);
    [1, 2, 3].forEach((n) => {
      const el = dialog.querySelector(`[data-hub-step="${n}"]`);
      if (!el) return;
      const st = steps['s' + n];
      el.classList.toggle('is-done', st === 'done');
      el.classList.toggle('is-active', st === 'active');
    });

    currentChannelActor = snap.channel?.actor || snap.actorUrl || '';
    if (channelCard && snap.channel) {
      channelCard.hidden = false;
      if (channelName) channelName.textContent = snap.channel.name || snap.handle || '';
      if (channelVerified) channelVerified.hidden = !snap.channel.verified;
      if (channelTracks) {
        const count = Number(snap.channel.trackCount) || 0;
        const tpl = count === 1 ? (strings.tracksOne || '{n} track') : (strings.tracksMany || '{n} tracks');
        channelTracks.textContent = tpl.replace('{n}', String(count));
        channelTracks.hidden = count <= 0;
      }
    } else if (channelCard) {
      channelCard.hidden = true;
    }

    if (joinBtn) {
      joinBtn.hidden = state !== 'idle';
      joinBtn.disabled = false;
      const sp = joinBtn.querySelector('span');
      if (sp && strings.addBtn) sp.textContent = strings.addBtn;
    }
    if (refreshBtn) {
      refreshBtn.hidden = state === 'idle';
      refreshBtn.disabled = false;
      refreshBtn.classList.remove('is-spinning');
    }
    if (viewChannelBtn) {
      viewChannelBtn.hidden = !snap.channel;
    }
    if (extLink) {
      extLink.hidden = state === 'idle';
      extLink.href = (snap.onHub || snap.channel) ? (snap.channelFormUrl || snap.addFormUrl || '#') : (snap.addFormUrl || '#');
    }
    if (settingsWrap) settingsWrap.hidden = state === 'idle';
    if (leaveOpenBtn) leaveOpenBtn.hidden = false;
    if (leaveConfirmBox) leaveConfirmBox.hidden = true;
    if (leaveDoBtn) {
      leaveDoBtn.disabled = false;
      if (leaveDoBtn.dataset.origLabel) leaveDoBtn.textContent = leaveDoBtn.dataset.origLabel;
    }

    syncSidebarButton(snap);
    stopPolling();
    if (dialog.open && (state === 'checking' || state === 'syncing')) {
      pollTimer = setTimeout(() => fetchStatus(false), 4000);
    }
  }

  async function fetchStatus(showSpinner) {
    if (showSpinner && refreshBtn) {
      refreshBtn.disabled = true;
      refreshBtn.classList.add('is-spinning');
    }
    try {
      const r = await fetch(statusUrl, { credentials: 'same-origin' });
      if (r.ok) applyStatus(await r.json());
    } catch {
      if (refreshBtn) {
        refreshBtn.disabled = false;
        refreshBtn.classList.remove('is-spinning');
      }
    }
  }

  layout.addEventListener('click', (event) => {
    const opener = event.target.closest('[data-hub-status-open]');
    if (!opener) return;
    if (!dialog.open) dialog.showModal();
    fetchStatus(false);
  });

  dialog.addEventListener('click', async (event) => {
    if (event.target === dialog || event.target.closest('[data-hub-status-close]')) {
      dialog.close();
      return;
    }
    if (event.target.closest('[data-hub-refresh-btn]')) {
      fetchStatus(true);
      return;
    }
    if (event.target.closest('[data-hub-view-channel]')) {
      dialog.close();
      if (currentChannelActor && window.htmx) {
        const targetUrl = `${hubBaseUrl}?actor=${encodeURIComponent(currentChannelActor)}`;
        window.htmx.ajax('GET', targetUrl, {
          target: '#reader-feed',
          swap: 'outerHTML scroll:#hub-feed:top show:#hub-feed:top',
        });
      }
      return;
    }
    if (event.target.closest('[data-hub-leave-open]')) {
      if (leaveOpenBtn) leaveOpenBtn.hidden = true;
      if (leaveConfirmBox) leaveConfirmBox.hidden = false;
      return;
    }
    if (event.target.closest('[data-hub-leave-cancel]')) {
      if (leaveConfirmBox) leaveConfirmBox.hidden = true;
      if (leaveOpenBtn) leaveOpenBtn.hidden = false;
      return;
    }
    const lb = event.target.closest('[data-hub-leave-do]');
    if (lb) {
      if (!lb.dataset.origLabel) lb.dataset.origLabel = lb.textContent;
      lb.disabled = true;
      lb.textContent = strings.leaving || lb.textContent;
      try {
        const r = await fetch(leaveUrl, {
          method: 'POST',
          credentials: 'same-origin',
          headers: { Accept: 'application/json' },
        });
        if (r.ok) {
          const data = await r.json();
          applyStatus(data.status || { state: 'idle' }, '');
        } else {
          fetchStatus(false);
        }
      } catch {
        fetchStatus(false);
      }
      return;
    }
    const jb = event.target.closest('[data-hub-join-btn]');
    if (!jb) return;
    jb.disabled = true;
    const sp = jb.querySelector('span');
    if (sp && strings.submitting) sp.textContent = strings.submitting;
    applyStatus({ state: 'checking' }, '');
    try {
      const r = await fetch(joinUrl, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { Accept: 'application/json' },
      });
      if (r.ok) {
        const data = await r.json();
        applyStatus(data.status || { state: 'checking' }, data.hubMessage || '');
        if (!data.submitted && extLink) extLink.hidden = false;
      } else {
        fetchStatus(false);
      }
    } catch {
      fetchStatus(false);
    }
  });

  dialog.addEventListener('close', stopPolling);
}

export function init() {
  const layout = document.querySelector('.fd-layout');
  if (!layout || wired.has(layout)) return;
  wired.add(layout);
  wireColumns(layout);
  wireSections(layout);
  if (layout.hasAttribute('data-fd-hub-page')) wireHubStatusLightbox(layout);
  const stylesheet = layout.previousElementSibling;
  if (stylesheet?.matches('link[rel="stylesheet"]') && !stylesheet.sheet) {
    stylesheet.addEventListener('load', refreshWidths, { once: true });
  }
}

document.addEventListener('htmx:afterSwap', ({ detail }) => {
  if (detail.target?.id === 'pcms-main') init();
});
window.addEventListener('resize', () => refreshWidths?.());
window.addEventListener('popstate', () => refreshSection?.());
window.addEventListener('hashchange', () => refreshSection?.());
desktop.addEventListener('change', () => {
  document.dispatchEvent(new Event('fd:section-changed'));
  window.pcmsAudioPlayer?.syncStage?.();
});
document.addEventListener('pcmsNav', () => {
  if (!document.querySelector('.fd-layout')) {
    refreshWidths = null;
    refreshSection = null;
  }
  window.pcmsAudioPlayer?.syncStage?.();
});
