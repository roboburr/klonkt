const desktop = matchMedia('(min-width: 1000px)');
const storageKey = 'klonkt.fediverse.columns';
const wired = new WeakSet();
let refreshWidths;
let refreshSection;

function storedWidths() {
  try {
    const value = JSON.parse(localStorage.getItem(storageKey));
    if (value && ['left', 'right'].every(side => Number.isFinite(value[side]) && value[side] > 0 && value[side] < 1)) return value;
  } catch { /* De standaardbreedtes werken ook zonder opslag. */ }
  return null;
}

function wireColumns(layout) {
  const columns = { left: layout.querySelector('#connect'), right: layout.querySelector('#berichten') };
  const dividers = layout.querySelectorAll('[data-fd-divider]');
  let preferences = storedWidths();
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

function wireHubPlayer(layout, nav, openPlayer) {
  const panel = layout.querySelector('#fd-hub-player');
  const slot = panel.querySelector('[data-hub-player-frame]');
  const note = panel.querySelector('[data-hub-player-note]');
  let frame;
  let ready = false;
  let pending;
  let playerUrl;

  function send() {
    if (!ready || !pending) return;
    frame.contentWindow.postMessage(pending, new URL(frame.src).origin);
    pending = null;
  }

  function sendAppearance() {
    if (!layout.isConnected) { appearanceObserver.disconnect(); return; }
    if (!ready) return;
    const root = document.documentElement;
    const theme = root.dataset.theme;
    const style = getComputedStyle(root);
    const colors = Object.fromEntries(Object.entries({
      bg: '--paper', text: '--ink', muted: '--ink-soft', line: '--rule', hover: '--paper-2', accent: '--accent',
    }).map(([name, token]) => [name, style.getPropertyValue(token).trim()]));
    frame.style.colorScheme = theme;
    frame.contentWindow.postMessage({ type: 'klonkt-hub:appearance', theme, colors }, new URL(frame.src).origin);
  }

  const appearanceObserver = new MutationObserver(sendAppearance);

  function mount(source) {
    if (source === playerUrl) return;
    appearanceObserver.disconnect();
    slot.replaceChildren();
    playerUrl = source;
    frame = null;
    ready = false;
    pending = null;
    if (!source) return;

    const url = new URL(source);
    url.searchParams.set('parent', location.origin);
    const theme = document.documentElement.dataset.theme ||
      (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
    url.searchParams.set('theme', theme);
    frame = document.createElement('iframe');
    frame.style.colorScheme = theme;
    frame.title = panel.querySelector('h2').textContent;
    frame.allow = 'autoplay; encrypted-media; fullscreen; picture-in-picture';
    frame.addEventListener('fd:hub-ready', () => {
      ready = true;
      sendAppearance();
      send();
    });
    appearanceObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-palette'] });
    const accent = document.getElementById('pcms-site-accent');
    if (accent) appearanceObserver.observe(accent, { childList: true, characterData: true, subtree: true });
    frame.src = url.href;
    slot.append(frame);
  }

  layout.addEventListener('click', event => {
    const button = event.target.closest('[data-hub-play]');
    if (!button || !frame) return;
    pending = { type: 'klonkt-hub:play', post: button.closest('[data-hub-post]').dataset.hubPost, index: Number(button.dataset.hubPlay) };
    openPlayer();
    send();
  });

  function sync() {
    const feed = layout.querySelector('[data-fd-hub-feed]');
    const source = feed?.dataset.hubPlayerUrl || '';
    mount(source);
    note.hidden = !!source;
    layout.toggleAttribute('data-fd-hub', !!feed);
    nav.toggleAttribute('data-fd-hub', !!feed);
    layout.querySelector('#berichten').setAttribute('aria-labelledby', feed ? 'fd-hub-player-title' : 'fd-message-title');
    const label = nav.querySelector('#fd-jump-content [data-fd-' + (feed ? 'hub' : 'default') + '-label]');
    if (label) layout.querySelector('#krant').setAttribute('aria-label', label.textContent);
  }

  sync();
  return sync;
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
    for (const [sectionId, section] of sections) section.toggleAttribute('data-fd-inactive', sectionId !== id);
    for (const link of links) {
      if (link.hash === '#' + id) link.setAttribute('aria-current', 'location');
      else link.removeAttribute('aria-current');
    }
    layout.setAttribute('data-fd-ready', '');
    if (!desktop.matches) {
      if (previous || id !== layout.dataset.fdStart) window.scrollTo({ top: reset ? 0 : positions.get(id) || 0, behavior: 'instant' });
      layout.dispatchEvent(new Event('fd:section-changed', { bubbles: true }));
    }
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
  const syncHub = wireHubPlayer(layout, nav, () => {
    if (!desktop.matches) open('berichten', true);
  });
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
    if (detail.elt?.id === 'reader-feed') syncHub();
    if (detail.elt?.id === 'fd-contacts' || detail.elt?.id === 'reader-feed') {
      const feed = layout.querySelector('#reader-feed');
      const hub = feed?.hasAttribute('data-fd-hub-feed');
      const actor = feed?.dataset.fdSelectedActor || '';
      for (const link of layout.querySelectorAll('a[data-fd-actor], a[data-fd-hub-link]')) {
        const active = hub ? link.hasAttribute('data-fd-hub-link') : link.dataset.fdActor === actor;
        if (active) link.setAttribute('aria-current', 'true');
        else link.removeAttribute('aria-current');
      }
    }
    if (!desktop.matches && current === 'connect' && detail.elt?.id === 'reader-feed' &&
        detail.requestConfig?.elt?.closest('#fd-contacts')) {
      open('krant', true);
      sections.get('krant').focus({ preventScroll: true });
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

export function init() {
  const layout = document.querySelector('.fd-layout');
  if (!layout || wired.has(layout)) return;
  wired.add(layout);
  wireColumns(layout);
  wireSections(layout);
  const stylesheet = layout.previousElementSibling;
  if (stylesheet?.matches('link[rel="stylesheet"]') && !stylesheet.sheet) {
    stylesheet.addEventListener('load', refreshWidths, { once: true });
  }
}

window.addEventListener('message', event => {
  if (event.data?.type !== 'klonkt-hub:ready') return;
  const frame = document.querySelector('[data-hub-player-frame] iframe');
  if (frame && event.source === frame.contentWindow && event.origin === new URL(frame.src).origin) {
    frame.dispatchEvent(new Event('fd:hub-ready'));
  }
});
document.addEventListener('htmx:afterSwap', ({ detail }) => {
  if (detail.target?.id === 'pcms-main') init();
});
window.addEventListener('resize', () => refreshWidths?.());
window.addEventListener('popstate', () => refreshSection?.());
window.addEventListener('hashchange', () => refreshSection?.());
desktop.addEventListener('change', () => document.dispatchEvent(new Event('fd:section-changed')));
document.addEventListener('pcmsNav', () => {
  if (!document.querySelector('.fd-layout')) {
    refreshWidths = null;
    refreshSection = null;
  }
});
