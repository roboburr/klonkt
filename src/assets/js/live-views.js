// De verbinding volgt de weergegeven pagina, ook wanneer htmx het hoofdvak vervangt.
(() => {
  let marker, socket, retry, delay = 1000, pending = false;
  const edited = new Set();
  let extended = false;
  let paneVersions, paneTimer, sentMessage, revisionTimer, revisionRequest;
  const paneNames = ['contacts', 'feed', 'messages'];
  const paneRequests = new Map();
  // De Krant per item (shaer-1lt4): wat de server zei dat er gebeurde sinds het
  // vak voor het laatst bijgewerkt werd, nieuwe items die achter de pil wachten,
  // en items die bezet waren toen hun nieuwe versie kwam.
  let feedSeq = 0, feedEvents = [], feedOverflow = false, feedHeld = null;
  const feedStale = new Set();
  const FEED_EVENT_CAP = 200;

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

  function paneUrl(pane) {
    const url = new URL(pane.dataset.liveUrl, location.href);
    if (url.origin !== location.origin) return null;
    if (pane.dataset.fdLive === 'messages') {
      url.searchParams.set('messageCount', pane.querySelectorAll('#msg-list > .msg-item').length);
    }
    return url;
  }

  function refreshPanes() {
    if (!paneVersions || !marker?.isConnected || !window.htmx) return;
    for (const pane of marker.querySelectorAll('[data-fd-live]')) {
      const name = pane.dataset.fdLive;
      const revision = paneVersions[name];
      const due = Number.isSafeInteger(revision) && revision > Number(pane.dataset.revision);
      const retry = name === 'feed' && !due && staleReleased(pane);
      if (!due && !retry || paneRequests.has(pane.id)) continue;
      if (name === 'feed' ? feedPaused(pane) : paneOccupied(pane)) continue;
      const url = paneUrl(pane);
      if (!url) continue;
      // Berichten en Connect vervangen hun hele vak en houden daarbij hun staat
      // (open gesprek, concepten, uitgeklapte draden); de Krant voegt per item in.
      if (name === 'feed') updateFeed(pane, url, due ? revision : Number(pane.dataset.revision) || 0);
      else swapPane(pane, url);
    }
  }

  // Kan deze wijziging in de Krant die hier openstaat terechtkomen? Dan pas
  // ophalen. Bij twijfel ja: een overbodige ophaalbeurt kost een verzoek, een
  // gemiste een Krant die achterloopt. Op zichzelf staand, zonder variabelen
  // van buiten: de toets tilt hem eruit (test/live-feed-events.test.js).
  function feedRelevant(view, events, overflow) {
    if (overflow || !Array.isArray(events) || !events.length) return true;
    const shown = new Set(Array.isArray(view?.keys) ? view.keys : []);
    const offset = Number(view?.offset) || 0;
    const filter = view?.filter || 'latest';
    return events.some(event => {
      if (!event || typeof event !== 'object') return true;
      if (event.kind === 'change' || event.kind === 'remove') return shown.has(event.id);
      if (event.kind === 'reaction') return shown.has(event.id) || filter === 'likes' && !offset;
      if (event.kind !== 'post') return true;
      // Bladeren blijft staan: een nieuwe post schuift de oudere pagina's niet op.
      if (offset > 0) return false;
      if (view.actor && event.author !== view.actor) return false;
      const media = Array.isArray(event.media) ? event.media : [];
      if (filter === 'audio' || filter === 'video') return media.includes(filter);
      if (filter === 'post') return !media.includes('audio') && !media.includes('video');
      if (filter === 'likes' || filter === 'yesterday') return false;
      return true;
    });
  }

  function updateFeed(pane, url, revision) {
    const events = feedEvents.splice(0);
    const overflow = feedOverflow;
    feedOverflow = false;
    feedStale.clear();
    if (feedRelevant(feedView(pane, url), events, overflow)) return mergeFeed(pane, url, revision);
    if (revision > Number(pane.dataset.revision)) pane.dataset.revision = revision;
  }

  function swapPane(pane, url) {
    window.htmx.ajax('GET', url.pathname + url.search, {
      source: pane, target: pane, swap: 'outerHTML show:none',
      headers: { 'X-Klonkt-Live': '1' },
    }).catch(() => schedulePanes(1500));
  }

  function feedView(pane, url) {
    const keys = [...pane.querySelectorAll('#tl-feed > [data-live-key]')].map(li => li.dataset.liveKey);
    if (feedHeld?.pane === pane) keys.push(...feedHeld.nodes.map(li => li.dataset.liveKey));
    const query = url.searchParams;
    return {
      filter: query.get('filter') || 'latest', actor: query.get('actor') || '', q: query.get('q') || '',
      offset: Number(query.get('offset')) || 0, keys,
    };
  }

  function feedPaused(pane) {
    return document.hidden || !!pane.querySelector('form[data-sending]') ||
      !!document.querySelector('#fd-lightbox[open], #post-reply-lightbox[open]');
  }

  function playing(scope) {
    return [...scope.querySelectorAll('audio,video')].some(player => !player.paused && !(player.muted && player.loop));
  }

  // Een item waar iemand mee bezig is, blijft staan tot hij klaar is.
  function itemBusy(item) {
    const selection = getSelection();
    const focused = document.activeElement;
    return focused && focused !== document.body && item.contains(focused) || dirty(item) || playing(item) ||
      selection?.toString() && (item.contains(selection.anchorNode) || item.contains(selection.focusNode)) ||
      !!item.querySelector('dialog[open], details[open], .is-open, form[data-sending]');
  }

  function scrollerOf(el) {
    for (let node = el.parentElement; node && node !== document.body; node = node.parentElement) {
      const { overflowY } = getComputedStyle(node);
      if ((overflowY === 'auto' || overflowY === 'scroll') && node.scrollHeight > node.clientHeight) return node;
    }
    return document.scrollingElement || document.documentElement;
  }

  function viewport(scroller) {
    if (scroller === document.scrollingElement || scroller === document.documentElement) {
      return { top: 0, bottom: window.innerHeight };
    }
    const rect = scroller.getBoundingClientRect();
    return { top: rect.top, bottom: rect.bottom };
  }

  // Lezen: een eind naar beneden, of bezig in het vak. Dan schuift er bovenaan
  // niets bij; de pil zegt wat er klaarligt.
  function feedReading(pane, scroller) {
    if (!pane.getClientRects().length) return false;
    return scroller.scrollTop > 24 || !!typing(pane) || playing(pane) || !!pane.querySelector('dialog[open]');
  }

  function inView(el, scroller) {
    const rect = el.getBoundingClientRect();
    const view = viewport(scroller);
    return rect.bottom > view.top && rect.top < view.bottom;
  }

  function byKey(scope, key) {
    return scope.querySelector('[data-live-key="' + CSS.escape(key) + '"]');
  }

  function anchorOf(list, scroller) {
    const view = viewport(scroller);
    for (const item of list.children) {
      const rect = item.getBoundingClientRect();
      if (rect.bottom > view.top && item.dataset.liveKey) return { key: item.dataset.liveKey, top: rect.top };
    }
    return null;
  }

  function restoreAnchor(list, scroller, anchor) {
    const item = anchor && byKey(list, anchor.key);
    if (!item) return;
    const shift = item.getBoundingClientRect().top - anchor.top;
    if (Math.abs(shift) >= 1) scroller.scrollTop += shift;
  }

  function staleReleased(pane) {
    if (!feedStale.size) return false;
    for (const key of feedStale) {
      const item = byKey(pane, key);
      if (!item || !itemBusy(item)) return true;
    }
    return false;
  }

  function wired(nodes) {
    for (const node of nodes) window.htmx.process(node);
    if (nodes.length) document.dispatchEvent(new CustomEvent('klonkt:live-items', { detail: { nodes } }));
  }

  async function mergeFeed(pane, url, revision) {
    const controller = new AbortController();
    const request = { automatic: true, pane, controller };
    paneRequests.set(pane.id, request);
    let html = null;
    try {
      const response = await fetch(url.href, {
        credentials: 'same-origin', cache: 'no-store', signal: controller.signal,
        headers: { 'HX-Request': 'true', 'HX-Target': pane.id, 'X-Klonkt-Live': '1' },
      });
      if (response.ok && response.headers.get('X-Klonkt-Pane') === 'feed') html = await response.text();
    } catch { /* hieronder opnieuw */ }
    if (paneRequests.get(pane.id) !== request) return;
    paneRequests.delete(pane.id);
    if (!pane.isConnected) return;
    const template = document.createElement('template');
    if (html !== null) template.innerHTML = html;
    const fresh = template.content.getElementById(pane.id);
    if (!fresh) return schedulePanes(1500);
    if (feedPaused(pane)) return;
    // Iets anders dan een lijst items (leeg, een ander filter): het hele vak.
    if (!applyFeed(pane, fresh)) return swapPane(pane, url);
    const rendered = Number(fresh.dataset.revision);
    const next = Math.max(Number.isSafeInteger(rendered) ? rendered : revision, revision);
    if (next > Number(pane.dataset.revision)) pane.dataset.revision = next;
    if (paneVersions && next > (paneVersions.feed ?? 0)) paneVersions.feed = next;
    schedulePanes();
  }

  function keyed(list) {
    return [...list.children].filter(item => item.dataset.liveKey);
  }

  function applyFeed(pane, fresh) {
    const list = pane.querySelector('#tl-feed');
    const next = fresh.querySelector('#tl-feed');
    if (!list || !next) return false;
    const current = keyed(list);
    const incoming = keyed(next);
    if (!incoming.length || current.length !== list.children.length) return false;
    const items = new Map(current.map(item => [item.dataset.liveKey, item]));
    const first = incoming.findIndex(item => items.has(item.dataset.liveKey));
    if (first < 0) return false;
    const scroller = scrollerOf(pane);
    const reading = feedReading(pane, scroller);
    const anchor = reading ? anchorOf(list, scroller) : null;
    const added = [];
    let previous = null;
    for (const item of incoming.slice(first)) {
      const key = item.dataset.liveKey;
      const old = items.get(key);
      if (!old) {
        // Laat bezorgd, ouder dan de bovenste: op zijn plek, niet bovenaan.
        previous.after(item);
        added.push(item);
        previous = item;
        continue;
      }
      if (old.dataset.liveHash !== item.dataset.liveHash) {
        if (itemBusy(old)) feedStale.add(key);
        else {
          old.replaceWith(item);
          added.push(item);
          previous = item;
          continue;
        }
      }
      previous = old;
    }
    const keep = new Set(incoming.map(item => item.dataset.liveKey));
    for (const [key, old] of items) {
      if (keep.has(key) || !old.isConnected) continue;
      if (itemBusy(old) || reading && inView(old, scroller)) { feedStale.add(key); continue; }
      old.remove();
    }
    const top = incoming.slice(0, first);
    if (top.length && !reading) {
      for (const item of top) item.classList.add('is-live-new');
      list.prepend(...top);
      added.push(...top);
      hold(pane, list, []);
    } else {
      hold(pane, list, top);
    }
    const pager = pane.querySelector('.fd-pager');
    const freshPager = fresh.querySelector('.fd-pager');
    if (pager && freshPager) {
      if (pager.outerHTML !== freshPager.outerHTML) { pager.replaceWith(freshPager); added.push(freshPager); }
    } else if (pager) pager.remove();
    else if (freshPager) { list.after(freshPager); added.push(freshPager); }
    restoreAnchor(list, scroller, anchor);
    wired(added);
    return true;
  }

  function hold(pane, list, nodes) {
    let bar = pane.querySelector('.live-pill-bar');
    feedHeld = nodes.length ? { pane, nodes } : null;
    if (!nodes.length) { bar?.remove(); return; }
    if (!bar) {
      bar = document.createElement('div');
      bar.className = 'live-pill-bar';
      const pill = document.createElement('button');
      pill.type = 'button';
      pill.className = 'live-pill';
      bar.append(pill);
      list.before(bar);
    }
    bar.firstElementChild.textContent = (pane.dataset.liveNew || '{n} new').replace('{n}', nodes.length);
    // Onder wat er al plakt (de zoekbalk van de Krant), niet eroverheen.
    let top = 12;
    for (const el of pane.querySelectorAll('*')) {
      if (el === list) break;
      if (el === bar || el.contains(list)) continue;
      const style = getComputedStyle(el);
      if (style.position === 'sticky') top = Math.max(top, (parseFloat(style.top) || 0) + el.offsetHeight + 8);
    }
    bar.style.top = top + 'px';
  }

  function releaseHeld(scroll) {
    const held = feedHeld;
    if (!held) return;
    feedHeld = null;
    held.pane.querySelector('.live-pill-bar')?.remove();
    const list = held.pane.isConnected && held.pane.querySelector('#tl-feed');
    if (!list) return;
    const nodes = held.nodes.filter(item => !byKey(list, item.dataset.liveKey));
    for (const item of nodes) item.classList.add('is-live-new');
    list.prepend(...nodes);
    wired(nodes);
    if (scroll) {
      const smooth = !matchMedia('(prefers-reduced-motion: reduce)').matches;
      scrollerOf(held.pane).scrollTo({ top: 0, behavior: smooth ? 'smooth' : 'auto' });
    }
  }

  document.addEventListener('htmx:beforeRequest', ({ detail }) => {
    const pane = detail.target;
    if (!pane?.dataset.fdLive || !marker?.contains(pane)) return;
    const automatic = detail.requestConfig.headers['X-Klonkt-Live'] === '1';
    const previous = paneRequests.get(pane.id);
    if (previous?.automatic && !automatic) { previous.xhr?.abort(); previous.controller?.abort(); }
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
  // De eerste stand van een nieuwe verbinding komt zonder wat er in de tussentijd
  // gebeurde. Wie al een cursor had, weet dan niet genoeg om iets uit te sluiten.
  function receiveRevisions(versions, first = false) {
    if (!paneNames.every(pane => Number.isSafeInteger(versions?.[pane]))) return;
    if (Number.isSafeInteger(versions.seq) && versions.seq >= feedSeq) {
      if (versions.overflow || first && feedSeq && versions.seq > feedSeq) feedOverflow = true;
      if (Array.isArray(versions.events)) feedEvents.push(...versions.events.filter(event => event && typeof event === 'object'));
      if (feedEvents.length > FEED_EVENT_CAP) { feedEvents = []; feedOverflow = true; }
      feedSeq = versions.seq;
    }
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
        const target = new URL(marker.dataset.liveRevisionsUrl, location.href);
        if (feedSeq) target.searchParams.set('since', feedSeq);
        const response = await fetch(target, {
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
    let first = true;
    ws.onmessage = event => {
      if (socket !== ws) return;
      delay = 1000;
      if (marker.dataset.liveView === 'fediverse-dashboard') {
        const opening = first;
        first = false;
        try { receiveRevisions(JSON.parse(event.data), opening); }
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
    feedSeq = 0;
    feedEvents = [];
    feedOverflow = false;
    feedHeld = null;
    feedStale.clear();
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
      if (event === 'scrollend' && feedHeld) {
        setTimeout(() => {
          if (feedHeld && !feedReading(feedHeld.pane, scrollerOf(feedHeld.pane))) releaseHeld(false);
        }, 100);
      }
    }, true);
  }
  document.addEventListener('click', event => {
    if (feedHeld && event.target.closest('.live-pill')) releaseHeld(true);
  });
  // Een vak dat de gebruiker zelf verving (filter, bladeren) begint opnieuw.
  document.addEventListener('htmx:afterSwap', ({ detail }) => {
    if (detail.target?.id !== 'reader-feed' && detail.elt?.id !== 'reader-feed') return;
    if (feedHeld && !feedHeld.pane.isConnected) feedHeld = null;
    feedEvents = [];
    feedOverflow = false;
    feedStale.clear();
  });
  // Een push is ook een teken van leven: zonder open verbinding nu kijken.
  navigator.serviceWorker?.addEventListener('message', ({ data }) => {
    if (data?.klonkt === 'push' && marker?.dataset.liveRevisionsUrl && socket?.readyState !== 1) scheduleRevisions(0);
  });
  document.addEventListener('htmx:afterSwap', event => {
    if (marker && /[?&]append=1(?:&|$)/.test(event.detail?.requestConfig?.path || '')) extended = true;
  });
  document.addEventListener('htmx:afterSettle', sync);
  window.addEventListener('pagehide', stop);
  window.addEventListener('pageshow', sync);
  sync();
})();
