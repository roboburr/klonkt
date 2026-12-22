// De verbinding volgt de weergegeven pagina, ook wanneer htmx het hoofdvak vervangt.
(() => {
  let marker, socket, retry, delay = 1000, pending = false;
  const edited = new Set();
  let extended = false;
  let paneVersions, paneTimer, sentMessage, revisionTimer, revisionRequest;
  const paneNames = ['contacts', 'feed', 'messages'];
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

  // Een leeg chatveld met de cursor erin is niet 'bezig': er gaat niets
  // verloren, en een open gesprek moet binnenkomende berichten gewoon tonen.
  // De Berichten-module zet de cursor na de verversing terug in het veld.
  function typing(pane) {
    const field = pane.querySelector('input:focus, textarea:focus, select:focus, [contenteditable=true]:focus');
    return field && !(field.matches('[data-msg-chat-compose] textarea') && !field.value);
  }

  function paneOccupied(pane) {
    const selection = getSelection();
    return document.hidden || dirty(pane) || typing(pane) ||
      selection?.toString() && (pane.contains(selection.anchorNode) || pane.contains(selection.focusNode)) ||
      pane.querySelector('dialog[open], .is-open, form[data-sending]') ||
      pane.querySelector('summary:focus') ||
      [...pane.querySelectorAll('details[open]:not([data-fd-connect-key])')].some(details => details.getClientRects().length) ||
      (pane.dataset.fdLive === 'feed' && (
        document.querySelector('#fd-lightbox[open], #post-reply-lightbox[open]') ||
        pane.querySelector('[data-fd-feed-appended], [data-fd-feed-more].htmx-request')
      )) ||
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
      const revision = paneVersions[pane.dataset.fdLive];
      if (!Number.isSafeInteger(revision) || revision <= Number(pane.dataset.revision) ||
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

  document.addEventListener('htmx:beforeRequest', ({ detail }) => {
    const pane = detail.target;
    if (!pane?.dataset.fdLive || !marker?.contains(pane)) return;
    const automatic = detail.requestConfig.headers['X-Klonkt-Live'] === '1';
    const previous = paneRequests.get(pane.id);
    if (previous?.automatic && !automatic) previous.xhr.abort();
    paneRequests.set(pane.id, { xhr: detail.xhr, automatic, pane });
  });
  document.addEventListener('htmx:beforeSwap', event => {
    const { target, xhr, requestConfig } = event.detail;
    if (['tl-feed', 'fd-hub-feed-list'].includes(target?.id) && target.closest('#reader-feed') &&
        /[?&]append=1(?:&|$)/.test(requestConfig?.path || '')) {
      if (!event.detail.shouldSwap) return;
      if (!target.isConnected || xhr.getResponseHeader('X-Klonkt-Pane') !== 'feed') {
        event.detail.shouldSwap = false;
        return;
      }
      // Nieuwe federatieposts of overlappende Hub-cursors kunnen een kaart
      // nogmaals opleveren. Houd de al gelezen kaarten en hun spelers intact.
      const key = item => item.dataset.fdNote || item.dataset.hubPost;
      const seen = new Set([...target.children].map(key).filter(Boolean));
      const response = document.createElement('template');
      response.innerHTML = event.detail.serverResponse;
      const list = response.content.getElementById(target.id);
      if (list) {
        for (const item of [...list.children]) {
          const id = key(item);
          if (!id) continue;
          if (seen.has(id)) item.remove();
          else seen.add(id);
        }
      }
      event.detail.serverResponse = response.innerHTML;
      return;
    }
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
      const focused = document.activeElement;
      if (target.contains(focused)) request.focusId = focused.id;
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
    if (!request.automatic) return;
    pane.parentElement.scrollTop = request.scroll;
    const search = pane.querySelector('#msg-q');
    if (search && request.query !== undefined) search.value = request.query;
    const revision = Number(pane.dataset.revision);
    const sent = name === 'messages' && sentMessage?.revision <= revision ? sentMessage : null;
    let threadToShow;
    for (const thread of pane.querySelectorAll('[data-thread]')) {
      const state = request.threads.get(thread.dataset.thread);
      const reveal = !!sent?.thread && thread.dataset.thread === sent.thread;
      if (!state && !reveal) continue;
      const expanded = reveal || state.expanded;
      thread.classList.toggle('is-collapsed', !expanded);
      thread.toggleAttribute('data-search-collapsed', !reveal && state.searchCollapsed);
      thread.querySelector('.msg-thread-who')?.setAttribute('aria-expanded', String(expanded));
      if (reveal) threadToShow = thread;
    }
    if (sent) sentMessage = null;
    if (sent || request.focusId) {
      pane.addEventListener('htmx:afterSettle', () => {
        // De Berichten-module past eerst de filters toe en maakt de knoppen zichtbaar.
        queueMicrotask(() => {
          if (!pane.isConnected) return;
          const focused = request.focusId && document.getElementById(request.focusId);
          if (focused && document.activeElement === document.body) focused.focus({ preventScroll: true });
          if (sent) {
            const bubble = sent.messageId && pane.querySelector(`[data-sent-id="${CSS.escape(sent.messageId)}"]`);
            const item = bubble || threadToShow;
            if (item) item.dispatchEvent(new CustomEvent('fd:reveal-message', { bubbles: true }));
          }
        });
      }, { once: true });
    }
    if (paneVersions && revision > (paneVersions[name] ?? 0)) paneVersions[name] = revision;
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
  function receiveRevisions(versions) {
    if (!paneNames.every(pane => Number.isSafeInteger(versions?.[pane]))) return;
    paneVersions ||= {};
    for (const pane of paneNames) paneVersions[pane] = Math.max(versions[pane], paneVersions[pane] || 0);
    refreshPanes();
  }

  function scheduleRevisions(delay = 5000) {
    clearTimeout(revisionTimer);
    if (!marker?.dataset.liveRevisionsUrl || socket?.readyState === 1 || document.hidden || revisionRequest) return;
    revisionTimer = setTimeout(async () => {
      if (!marker?.isConnected || socket?.readyState === 1 || document.hidden) return;
      const controller = new AbortController();
      revisionRequest = controller;
      try {
        const response = await fetch(marker.dataset.liveRevisionsUrl, {
          credentials: 'same-origin', cache: 'no-store', signal: controller.signal,
          headers: { Accept: 'application/json' },
        });
        if (response.ok && response.headers.get('Content-Type')?.includes('application/json')) {
          const versions = await response.json();
          if (!controller.signal.aborted) receiveRevisions(versions);
        }
      } catch { /* Bij een hapering opnieuw proberen. */ }
      finally {
        if (revisionRequest === controller) {
          revisionRequest = null;
          scheduleRevisions();
        }
      }
    }, delay);
  }

  function connect() {
    if (!marker?.isConnected) return;
    scheduleRevisions(window.WebSocket ? 4000 : 0);
    if (!window.WebSocket) return;
    const query = new URLSearchParams({ view: marker.dataset.liveView });
    if (marker.dataset.liveSite) query.set('site', marker.dataset.liveSite);
    const ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') +
      location.host + '/ws/views?' + query);
    socket = ws;
    ws.onopen = () => {
      if (socket !== ws) return;
      clearTimeout(revisionTimer);
      revisionRequest?.abort();
    };
    ws.onmessage = event => {
      if (socket !== ws) return;
      delay = 1000;
      if (marker.dataset.liveView === 'fediverse-dashboard') {
        try { receiveRevisions(JSON.parse(event.data)); }
        catch { /* Alleen revisies uit het dashboardprotocol tellen. */ }
        return;
      }
      if (event.data !== marker.dataset.version) changed();
    };
    ws.onclose = event => {
      if (socket !== ws) return;
      if (event.code === 1008) { location.replace(location.href); return; }
      scheduleRevisions(0);
      retry = setTimeout(connect, delay);
      delay = Math.min(delay * 2, 30000);
    };
  }
  function stop() {
    clearTimeout(retry);
    clearTimeout(paneTimer);
    clearTimeout(revisionTimer);
    revisionRequest?.abort();
    revisionRequest = null;
    paneVersions = null;
    sentMessage = null;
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
  document.addEventListener('fd:messages-changed', event => {
    if (event.target.dataset.fdLive !== 'messages' || !marker?.contains(event.target)) return;
    const { revision, thread, messageId } = event.detail;
    if (!Number.isSafeInteger(revision)) return;
    paneVersions ||= {};
    paneVersions.messages = Math.max(paneVersions.messages || 0, revision);
    if (thread || messageId) sentMessage = { thread, messageId, revision };
    schedulePanes(0);
  });
  document.addEventListener('visibilitychange', () => scheduleRevisions(0));
  document.addEventListener('input', event => { if (marker) edited.add(event.target); });
  document.addEventListener('change', event => { if (marker) edited.add(event.target); });
  document.addEventListener('click', event => { if (marker && event.target.closest('.live-refresh') === marker) refresh(true); });
  function resume() {
    if (pending && !occupied() && !reading()) refresh();
    refreshPanes();
  }
  for (const event of ['visibilitychange', 'close', 'toggle', 'focusout', 'reset', 'ended', 'pause', 'selectionchange', 'scrollend']) {
    document.addEventListener(event, () => {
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
