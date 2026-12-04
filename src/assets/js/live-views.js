// De verbinding volgt de weergegeven pagina, ook wanneer htmx het hoofdvak vervangt.
(() => {
  let marker, socket, retry, delay = 1000, pending = false;
  const edited = new Set();
  let extended = false;

  function dirty() {
    for (const el of edited) {
      if (!el.isConnected) { edited.delete(el); continue; }
      if (el.isContentEditable || el.type === 'file' && el.files.length ||
          el.tagName === 'SELECT' && [...el.options].some(o => o.selected !== o.defaultSelected) ||
          ['checkbox', 'radio'].includes(el.type) && el.checked !== el.defaultChecked ||
          'defaultValue' in el && el.value !== el.defaultValue) return true;
    }
    return false;
  }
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
    const ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') +
      location.host + '/ws/views?view=' + encodeURIComponent(marker.dataset.liveView));
    socket = ws;
    ws.onmessage = event => {
      if (socket !== ws) return;
      delay = 1000;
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
  }
  for (const event of ['visibilitychange', 'close', 'toggle', 'focusout', 'reset', 'ended', 'scrollend']) {
    document.addEventListener(event, () => { if (pending) setTimeout(resume, 100); }, true);
  }
  document.addEventListener('htmx:afterSwap', event => {
    if (marker && /[?&]append=1(?:&|$)/.test(event.detail?.requestConfig?.path || '')) extended = true;
  });
  document.addEventListener('htmx:afterSettle', sync);
  window.addEventListener('pagehide', stop);
  window.addEventListener('pageshow', sync);
  sync();
})();
