// De verbinding volgt de weergegeven pagina, ook wanneer htmx het hoofdvak vervangt.
(() => {
  let marker, socket, retry, delay = 1000, pending = false;
  const edited = new Set();
  let extended = false;
  let paneVersions, paneTimer;
  const paneRequests = new Map();

  function dirty(scope) {
    for (const el of edited) {
      if (!el.isConnected) { edited.delete(el); continue; }
      if (scope && (!scope.contains(el) || el.id === 'msg-q')) continue;
      if (el.isContentEditable || el.type === 'file' && el.files.length ||
          el.tagName === 'SELECT' && [...el.options].some(o => o.selected !== o.defaultSelected) ||
          ['checkbox', 'radio'].includes(el.type) && el.checked !== el.defaultChecked ||
          'defaultValue' in el && el.value !== el.defaultValue) return true;
    }
    return false;
  }

  function paneOccupied(pane) {
    const selection = getSelection();
    return document.hidden || dirty(pane) || pane.querySelector('input:focus, textarea:focus, select:focus, [contenteditable=true]:focus') ||
      selection?.toString() && (pane.contains(selection.anchorNode) || pane.contains(selection.focusNode)) ||
      pane.querySelector('dialog[open], .is-open, form[data-sending]') ||
      [...pane.querySelectorAll('details[open]')].some(details => details.getClientRects().length) ||
      (pane.dataset.fdLive === 'feed' && document.querySelector('#fd-lightbox[open], .fedi-remote-form')) ||
      [...pane.querySelectorAll('audio,video')].some(player => !player.paused && !(player.muted && player.loop));
  }

  function schedulePanes(delay = 100) {
    if (!paneVersions) return;
    clearTimeout(paneTimer);
    paneTimer = setTimeout(refreshPanes, delay);
  }

  function refreshPanes() {
    if (!paneVersions || !marker?.isConnected || !window.htmx) return;
    for (const pane of marker.querySelectorAll('[data-fd-live]')) {
      if (paneVersions[pane.dataset.fdLive] === Number(pane.dataset.revision) ||
          paneRequests.has(pane.id) || paneOccupied(pane)) continue;
      const url = new URL(pane.dataset.liveUrl, location.href);
      if (url.origin !== location.origin) continue;
      if (pane.dataset.fdLive === 'messages') {
        url.searchParams.set('messageCount', pane.querySelectorAll('#msg-list > .msg-item').length);
      }
      window.htmx.ajax('GET', url.pathname + url.search, {
        source: pane, target: pane, swap: 'outerHTML show:none',
        headers: { 'X-Klonkt-Live': '1' },
      }).catch(() => schedulePanes(1500));
    }
  }

  function updateRecipients() {
    const composer = marker?.querySelector('.fd-compose');
    const select = composer?.querySelector('select[name=to]');
    if (!select || document.activeElement === select) return;
    const selected = select.selectedOptions[0];
    const options = [...marker.querySelectorAll('[data-fd-recipient]')].map(el =>
      new Option(el.dataset.fdRecipientLabel, el.dataset.fdRecipient));
    composer.hidden = !options.length && !composer.open;
    if (composer.open && selected?.value && !options.some(o => o.value === selected.value)) options.push(selected);
    select.replaceChildren(select.options[0], ...options);
    select.value = options.some(o => o.value === selected?.value) ? selected.value : '';
  }

  document.addEventListener('htmx:beforeRequest', ({ detail }) => {
    const pane = detail.target;
    if (!pane?.dataset.fdLive || !marker?.contains(pane)) return;
    const automatic = detail.requestConfig.headers['X-Klonkt-Live'] === '1';
    const previous = paneRequests.get(pane.id);
    if (previous?.automatic && !automatic) previous.xhr.abort();
    paneRequests.set(pane.id, { xhr: detail.xhr, automatic, pane });
  });
  document.addEventListener('htmx:beforeSwap', event => {
    const { target, xhr } = event.detail;
    if (!target?.dataset.fdLive || !marker?.contains(target)) return;
    const request = paneRequests.get(target.id);
    if (request?.xhr !== xhr || xhr.getResponseHeader('X-Klonkt-Pane') !== target.dataset.fdLive ||
        (request.automatic && paneOccupied(target))) {
      event.detail.shouldSwap = false;
      return;
    }
    if (request.automatic) {
      request.scroll = target.parentElement.scrollTop;
      request.query = target.querySelector('#msg-q')?.value;
      request.threads = new Map([...target.querySelectorAll('[data-thread]')].map(thread => [thread.dataset.thread, {
        expanded: !thread.classList.contains('is-collapsed'),
        searchCollapsed: thread.hasAttribute('data-search-collapsed'),
      }]));
    }
  });
  document.addEventListener('htmx:afterSwap', ({ detail }) => {
    const request = [...paneRequests.values()].find(item => item.xhr === detail.xhr);
    if (!request) return;
    const pane = document.getElementById(request.pane.id);
    if (!pane || pane === request.pane || !marker?.contains(pane)) return;
    const name = pane.dataset.fdLive;
    if (name === 'contacts') updateRecipients();
    if (!request.automatic) return;
    pane.parentElement.scrollTop = request.scroll;
    const search = pane.querySelector('#msg-q');
    if (search && request.query !== undefined) search.value = request.query;
    for (const thread of pane.querySelectorAll('[data-thread]')) {
      const state = request.threads.get(thread.dataset.thread);
      if (!state) continue;
      thread.classList.toggle('is-collapsed', !state.expanded);
      thread.toggleAttribute('data-search-collapsed', state.searchCollapsed);
      thread.querySelector('.msg-thread-who')?.setAttribute('aria-expanded', String(state.expanded));
    }
    if (paneVersions && Number(pane.dataset.revision) > paneVersions[name]) {
      paneVersions[name] = Number(pane.dataset.revision);
    }
  });
  document.addEventListener('htmx:afterRequest', ({ detail }) => {
    const id = detail.target?.id;
    if (paneRequests.get(id)?.xhr !== detail.xhr) return;
    paneRequests.delete(id);
    schedulePanes(detail.failed ? 1500 : 100);
  });
  function occupied() {
    const main = document.querySelector('#pcms-main');
    return document.hidden || !main || dirty() || getSelection()?.toString() ||
      main.querySelector('dialog[open], details[open], [contenteditable=true]:focus, input:focus, textarea:focus, select:focus, .is-open') ||
      [...document.querySelectorAll('audio,video')].some(player => !player.paused);
  }
  function reading() {
    return window.scrollY > 24 || [...document.querySelectorAll('.fd-network,#krant,#berichten,.pap-directory-slot')]
      .some(el => el.scrollTop > 24) || extended;
  }
  function refresh(manual = false) {
    if (!pending || !marker || !marker.isConnected) return;
    if (dirty() || (!manual && occupied())) { marker.hidden = false; return; }
    // Een feedfilter kan met htmx zijn gewisseld terwijl de adresbalk gelijk bleef.
    const dest = document.querySelector('[data-live-url]')?.dataset.liveUrl;
    const url = new URL(dest || location.href, location.href);
    if (url.origin !== location.origin) return;
    pending = false;
    if (url.pathname === location.pathname && url.search === location.search) location.reload();
    else location.replace(url.pathname + url.search + location.hash);
  }
  function changed() {
    pending = true;
    if (!occupied() && !reading()) refresh();
    else marker.hidden = false;
  }
  function connect() {
    if (!marker?.isConnected || !window.WebSocket) return;
    const query = new URLSearchParams({ view: marker.dataset.liveView });
    if (marker.dataset.liveSite) query.set('site', marker.dataset.liveSite);
    const ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') +
      location.host + '/ws/views?' + query);
    socket = ws;
    ws.onmessage = event => {
      if (socket !== ws) return;
      delay = 1000;
      if (marker.dataset.liveView === 'fediverse-dashboard') {
        try {
          const versions = JSON.parse(event.data);
          if (['contacts', 'feed', 'messages'].every(pane => Number.isSafeInteger(versions?.[pane]))) {
            paneVersions = versions;
            refreshPanes();
          }
        } catch { /* Alleen revisies uit het dashboardprotocol tellen. */ }
        return;
      }
      if (event.data !== marker.dataset.version) changed();
    };
    ws.onclose = event => {
      if (socket !== ws) return;
      if (event.code === 1008) { location.replace(location.href); return; }
      retry = setTimeout(connect, delay);
      delay = Math.min(delay * 2, 30000);
    };
  }
  function stop() {
    clearTimeout(retry);
    clearTimeout(paneTimer);
    paneVersions = null;
    paneRequests.clear();
    const old = socket;
    socket = null;
    if (old) old.close();
    marker = null;
    extended = false;
    edited.clear();
    pending = false;
  }
  function sync() {
    const next = document.querySelector('#pcms-main [data-live-view]');
    if (next === marker) return;
    stop();
    marker = next;
    if (marker) { delay = 1000; connect(); }
  }
  document.addEventListener('input', event => { if (marker) edited.add(event.target); });
  document.addEventListener('change', event => { if (marker) edited.add(event.target); });
  document.addEventListener('click', event => { if (marker && event.target.closest('.live-refresh') === marker) refresh(true); });
  function resume() {
    if (pending && !occupied() && !reading()) refresh();
    refreshPanes();
  }
  for (const event of ['visibilitychange', 'close', 'toggle', 'focusout', 'reset', 'ended', 'pause', 'selectionchange', 'scrollend']) {
    document.addEventListener(event, e => {
      if (e.target?.matches?.('.fd-compose select, .fd-compose')) setTimeout(updateRecipients);
      if (pending) setTimeout(resume, 100);
      else if (paneVersions) schedulePanes();
    }, true);
  }
  document.addEventListener('htmx:afterSwap', event => {
    if (marker && /[?&]append=1(?:&|$)/.test(event.detail?.requestConfig?.path || '')) extended = true;
  });
  document.addEventListener('htmx:afterSettle', sync);
  window.addEventListener('pagehide', stop);
  window.addEventListener('pageshow', sync);
  sync();
})();
