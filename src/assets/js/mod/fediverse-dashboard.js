const desktop = matchMedia('(min-width: 1000px)');
const wired = new WeakSet();
let refreshWidths;
let refreshSection;

function storedWidths(key) {
  try {
    const value = JSON.parse(localStorage.getItem(key));
    if (value && ['left', 'right'].every(side => Number.isFinite(value[side]) && value[side] > 0 && value[side] < 1)) return value;
  } catch { /* De standaardbreedtes werken ook zonder opslag. */ }
  return null;
}

function wireColumns(layout) {
  const isHub = layout.hasAttribute('data-fd-hub-page');
  const storageKey = isHub ? 'klonkt.hub.columns' : 'klonkt.fediverse.columns';
  const columns = isHub
    ? { left: layout.querySelector('#hub-channels'), right: layout.querySelector('#speler') }
    : { left: layout.querySelector('#connect'), right: layout.querySelector('#berichten') };
  const dividers = layout.querySelectorAll('[data-fd-divider]');
  if (!columns.left || !columns.right) return;
  let preferences = storedWidths(storageKey);
  let drag = null;
  const widths = () => Object.fromEntries(Object.entries(columns).map(([side, el]) => [side, el.getBoundingClientRect().width]));
  const clamp = (value, min, max) => Math.min(max, Math.max(min, value));

  function space() {
    const css = getComputedStyle(layout);
    const number = name => parseFloat(css.getPropertyValue('--fd-' + name));
    return {
      total: layout.clientWidth - 2 * number('divider-size'),
      left: number('left-min'),
      right: number('right-min'),
      center: number('center-min'),
    };
  }

  function fit() {
    if (!layout.isConnected || !desktop.matches || drag) return;
    const { total, left, right, center } = space();
    if (!Number.isFinite(total)) return;
    if (preferences) {
      const desiredLeft = Math.max(left, preferences.left * total);
      const desiredRight = Math.max(right, preferences.right * total);
      const required = desiredLeft - left + desiredRight - right;
      const share = required ? Math.min(1, (total - left - right - center) / required) : 1;
      layout.style.setProperty('--fd-left', left + (desiredLeft - left) * share + 'px');
      layout.style.setProperty('--fd-right', right + (desiredRight - right) * share + 'px');
    }
    updateLabels();
    window.pcmsAudioPlayer?.syncStage?.();
  }

  function bounds(side) {
    const limits = space();
    const other = side === 'left' ? 'right' : 'left';
    const current = widths();
    return [limits[side], Math.max(limits[side], limits.total - limits.center - current[other])];
  }

  function updateLabels() {
    const current = widths();
    for (const handle of dividers) {
      const side = handle.dataset.fdDivider;
      const [min, max] = bounds(side);
      for (const [name, value] of Object.entries({ min, max, now: current[side] })) {
        handle.setAttribute('aria-value' + name, Math.round(value));
      }
    }
  }

  function apply(side, value) {
    const [min, max] = bounds(side);
    const other = side === 'left' ? 'right' : 'left';
    layout.style.setProperty('--fd-' + other, widths()[other] + 'px');
    layout.style.setProperty('--fd-' + side, clamp(value, min, max) + 'px');
    updateLabels();
    window.pcmsAudioPlayer?.syncStage?.();
  }

  function save() {
    const { total } = space();
    const { left, right } = widths();
    preferences = { left: left / total, right: right / total };
    try { localStorage.setItem(storageKey, JSON.stringify(preferences)); } catch { /* Geen opslagtoegang. */ }
  }

  for (const handle of dividers) {
    const side = handle.dataset.fdDivider;
    const direction = side === 'left' ? 1 : -1;
    handle.addEventListener('pointerdown', event => {
      if (!desktop.matches || drag || event.button !== 0) return;
      drag = { id: event.pointerId, x: event.clientX, start: widths()[side] };
      handle.setPointerCapture(event.pointerId);
      layout.classList.add('is-resizing');
      handle.classList.add('is-dragging');
    });
    handle.addEventListener('pointermove', event => {
      if (drag?.id === event.pointerId && handle.hasPointerCapture(event.pointerId)) {
        apply(side, drag.start + (event.clientX - drag.x) * direction);
      }
    });
    function finish(event, persist) {
      if (drag?.id !== event.pointerId || !handle.classList.contains('is-dragging')) return;
      drag = null;
      layout.classList.remove('is-resizing');
      handle.classList.remove('is-dragging');
      if (persist && desktop.matches) save();
      else if (!preferences) {
        layout.style.removeProperty('--fd-left');
        layout.style.removeProperty('--fd-right');
      }
      fit();
    }
    handle.addEventListener('pointerup', event => finish(event, true));
    handle.addEventListener('lostpointercapture', event => finish(event, false));
    handle.addEventListener('keydown', event => {
      if (!desktop.matches || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      event.preventDefault();
      const [min, max] = bounds(side);
      const delta = (event.key === 'ArrowLeft' ? -1 : 1) * direction * (event.shiftKey ? 40 : 16);
      apply(side, event.key === 'Home' ? min : event.key === 'End' ? max : widths()[side] + delta);
      save();
    });
  }
  fit();
  refreshWidths = fit;
}

function fmtTime(s) {
  if (!s || isNaN(s) || !isFinite(s)) return '0:00';
  const m = Math.floor(s / 60), sec = Math.floor(s % 60);
  return m + ':' + (sec < 10 ? '0' : '') + sec;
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
  const coverEl = syncRoot.querySelector('#hub-sync-cover');
  const titleEl = syncRoot.querySelector('#hub-sync-title');
  const artistEl = syncRoot.querySelector('#hub-sync-artist');
  const controlsEl = syncRoot.querySelector('#hub-sync-controls');
  const playBtn = syncRoot.querySelector('[data-hub-ctrl="play"]');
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
    const showSlot = !!(curTrack && st.isEmbed && (st.isVideo || (stage && !stage.classList.contains('is-audio-only'))));

    if (slot) {
      const changed = slot.hidden === showSlot;
      slot.hidden = !showSlot;
      if (changed) window.pcmsAudioPlayer?.syncStage?.();
    }

    const isAudio = !!curTrack && !st.isVideo;
    if (card) card.classList.toggle('is-audio-large', !!curTrack && !showSlot);

    if (!curTrack) {
      if (coverEl) { coverEl.style.backgroundImage = ''; coverEl.hidden = true; }
      if (titleEl) titleEl.textContent = emptyTitle;
      if (artistEl) artistEl.textContent = '';
      if (controlsEl) controlsEl.hidden = true;
      if (seekEl) seekEl.hidden = true;
      if (queueWrap) queueWrap.hidden = true;
      return;
    }

    if (titleEl) titleEl.textContent = st.tapeMode ? (st.albumName || curTrack.title || 'Mixtape') : (curTrack.title || 'Untitled');
    if (artistEl) artistEl.textContent = st.tapeMode ? (curTrack.title || curTrack.artist || '') : (curTrack.artist || st.albumName || '');
    if (coverEl) {
      coverEl.style.backgroundImage = curTrack.cover ? `url("${curTrack.cover}")` : '';
      coverEl.hidden = !curTrack.cover || showSlot;
    }
    if (controlsEl) controlsEl.hidden = isAudio;
    if (seekEl) seekEl.hidden = isAudio;
    if (!isAudio) {
      if (playBtn) playBtn.innerHTML = st.isPlaying ? ICONS.pause : ICONS.play;
      if (prevBtn) prevBtn.innerHTML = st.tapeMode ? ICONS.rew : ICONS.prev;
      if (nextBtn) nextBtn.innerHTML = st.tapeMode ? ICONS.ff : ICONS.next;
      if (timeEl) timeEl.textContent = `${fmtTime(st.cur)} / ${fmtTime(st.dur)}`;
      if (seekFill) seekFill.style.width = (st.dur > 0 ? Math.max(0, Math.min(100, (st.cur / st.dur) * 100)) : 0) + '%';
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
          name.textContent = item.title || 'Untitled';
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
      window.pcmsAudioPlayer.setQueue(data.tracks, startIdx, {
        albumName: data.albumName || '',
        asTape: !!data.asTape,
      });
    } catch { /* Ongeldige queue-metadata negeren. */ }
  });

  syncRoot.addEventListener('click', event => {
    const ctrl = event.target.closest('[data-hub-ctrl]');
    const p = window.pcmsAudioPlayer;
    if (ctrl && p) {
      const act = ctrl.dataset.hubCtrl;
      if (act === 'play') { p.isPlaying() ? p.pause() : p.play(); }
      else if (act === 'prev') { p.isTape() ? p.seekBy(-5) : p.prev(); }
      else if (act === 'next') { p.isTape() ? p.seekBy(5) : p.next(); }
      return;
    }
    const li = event.target.closest('#hub-sync-queue li[data-idx]');
    if (li && p && !p.isTape()) {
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

function wireSections(layout) {
  const nav = layout.parentElement.querySelector('.fd-jumps');
  const links = [...nav.querySelectorAll('a[href^="#"]')];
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

  nav.addEventListener('click', event => {
    const link = event.target.closest('a');
    if (!links.includes(link) || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    open(link.hash.slice(1));
  });

  wireHubSyncPlayer(layout);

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

  const syncBtn = () => {};
  void syncBtn;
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
