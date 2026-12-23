// De Krant -- verplaatst uit inline script, shaer-bqr.
//
// Inline script wordt door de CSP geweigerd zodra deze pagina via een link
// BINNEN de site binnenkomt (shaer-0i6). Wat de server meegeeft komt uit
// pageData(); interpolatie kan niet in een statisch bestand.

import { pageData } from './lib.js';
import { initForm as initReplyEditor } from './reply-editor.js';

// De twee gedelegeerde blokken dragen een window-vlag en zijn bij een tweede
// init een no-op; de twee SCANNERS (gif-video's, lees-meer) moeten juist wel
// elke render opnieuw over de verse elementen lopen (shaer-5s1). Element-
// vlaggen (data-gif-wired, data-rm) houden dubbel bedraden tegen.
export function init() { run(); }

function run() {

  (function () {
    if (window.__tlPasteWired) return; window.__tlPasteWired = true;
    function modal() { return document.getElementById('tl-paste'); }
    function openM() {
      var m = modal(); if (!m) return;
      var inp = m.querySelector('.tl-paste-input');
      m.classList.add('is-open');
      if (inp) {
        inp.value = ''; inp.focus();
        if (navigator.clipboard && navigator.clipboard.readText) {
          navigator.clipboard.readText().then(function (t) {
            t = (t || '').trim();
            if (/^https?:\/\//i.test(t) && !inp.value) { inp.value = t; inp.select(); }
          }).catch(function () {});
        }
      }
    }
    function closeM() { var m = modal(); if (m) m.classList.remove('is-open'); }
    function go() {
      var m = modal(); if (!m) return;
      var inp = m.querySelector('.tl-paste-input'), v = (inp ? inp.value : '').trim();
      if (!/^https?:\/\//i.test(v)) { if (inp) inp.focus(); return; }
      location.href = '/authorize_interaction?uri=' + encodeURIComponent(v);
    }
    document.addEventListener('click', function (e) {
      if (e.target.closest && e.target.closest('#tl-paste-btn')) { e.preventDefault(); openM(); return; }
      if (e.target.closest && e.target.closest('.tl-paste-go')) { e.preventDefault(); go(); return; }
      if (e.target.closest && (e.target.closest('.tl-paste-cancel') || e.target.closest('.tl-paste-x'))) { e.preventDefault(); closeM(); return; }
      var op = document.querySelector('.tl-paste.is-open'); if (op && e.target === op) closeM();
    });
    document.addEventListener('keydown', function (e) {
      var m = document.querySelector('.tl-paste.is-open'); if (!m) return;
      if (e.key === 'Escape') closeM();
      else if (e.key === 'Enter' && e.target.closest && e.target.closest('.tl-paste')) { e.preventDefault(); go(); }
    });
  })();
  

/* Short feed videos (gif/cover loops like an animated cover) autoplay + loop muted like a GIF;
   longer real videos keep their controls. Decided on the actual duration once metadata loads. */
wireGifVideos();

/* Like/Boost toggle in place — POST via fetch, flip the button, stay on the page (no reload, no banner). */
(function(){
  if (window.__newsReactWired) return; window.__newsReactWired = true;
  document.addEventListener('submit', function(e){
    var f = e.target.closest && e.target.closest('.tl-react-form');
    if (!f) return;
    e.preventDefault();
    var btn = f.querySelector('button'); if (!btn || btn.disabled) return;
    btn.disabled = true;
    var body = new URLSearchParams();
    new FormData(f).forEach(function(v, k){ body.append(k, v); });
    fetch(f.action, { method: 'POST', body: body, headers: { 'X-Requested-With': 'fetch' }, credentials: 'same-origin' })
      .then(function(r){ return r.ok ? r.json() : null; })
      .then(function(j){ if (j) btn.classList.toggle('is-on', !!j.on); })
      .catch(function(){})
      .then(function(){ btn.disabled = false; });
  });
})();

// ── volgend blok ──

// Collapse long post bodies to a max height with a "read more" toggle — only when the content
// actually overflows. Runs on every /news render (full load + htmx swap); a per-element flag
// prevents double-wiring.
wireReadMore();
}

document.addEventListener('click', async event => {
  const link = event.target.closest('a[data-post-reply]');
  if (!link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  const dialog = document.getElementById('post-reply-lightbox');
  if (!dialog?.showModal || dialog.open) return;
  event.preventDefault();

  const url = new URL(link.href);
  url.hash = '';
  url.searchParams.set('dialog', '1');
  const controller = new AbortController();
  const { signal } = controller;
  const slot = dialog.querySelector('[data-post-reply-slot]');
  const status = dialog.querySelector('[data-post-reply-status]');
  const close = dialog.querySelector('.post-reply-close button');

  function message(value) {
    status.textContent = value;
    status.hidden = !value;
  }

  message(dialog.dataset.loading);
  dialog.showModal();
  dialog.addEventListener('close', () => {
    controller.abort();
    slot.replaceChildren();
    close.disabled = false;
    if (link.isConnected) link.focus({ preventScroll: true });
  }, { once: true });
  dialog.addEventListener('cancel', event => { if (close.disabled) event.preventDefault(); }, { signal });
  dialog.addEventListener('submit', async event => {
    const form = event.target;
    if (!form.matches('form[data-re]') || event.defaultPrevented) return;
    event.preventDefault();
    if (close.disabled) return;
    close.disabled = true;
    const send = form.querySelector('[type="submit"]');
    send.disabled = true;
    message('');
    try {
      const response = await fetch(form.action, {
        method: 'POST', headers: { 'X-Requested-With': 'fetch' },
        body: new URLSearchParams(new FormData(form)), signal,
      });
      if (!response.ok || response.redirected || !(await response.json()).ok) throw new Error();
      slot.replaceChildren();
      message(dialog.dataset.sent);
    } catch {
      if (!signal.aborted) {
        message(dialog.dataset.sendError);
        send.disabled = false;
      }
    } finally {
      close.disabled = false;
      if (!signal.aborted && !slot.firstChild) close.focus();
    }
  }, { signal });

  try {
    const response = await fetch(url, { headers: { 'HX-Request': 'true' }, signal });
    if (!response.ok || response.redirected) throw new Error();
    const html = await response.text();
    if (signal.aborted || !dialog.isConnected) return;
    slot.innerHTML = html;
    if (!slot.querySelector('[data-post-reply-content]')) throw new Error();
    message('');
    const form = slot.querySelector('form[data-re]');
    if (form) {
      initReplyEditor(form, signal);
      form.querySelector('.re-editor:not([hidden]), textarea:not([hidden])')?.focus();
    }
  } catch {
    if (!signal.aborted) {
      slot.replaceChildren();
      message(dialog.dataset.error);
    }
  }
});

/* Short feed videos: zie de opmerking bij de aanroep in run(). */
function wireGifVideos(){
  document.querySelectorAll('.tl-media-video').forEach(function(v){
    if (v.dataset.gifWired) return; v.dataset.gifWired = '1';
    var decide = function(){
      if (v.duration && v.duration <= 30) {
        v.removeAttribute('controls'); v.loop = true; v.muted = true; v.play().catch(function(){});
      }
    };
    if (v.readyState >= 1) decide(); else v.addEventListener('loadedmetadata', decide, { once: true });
  });
}

function wireReadMore(){
  var _d = pageData(); var RM = _d.readMore || 'Lees meer', SL = _d.showLess || 'Toon minder';
  // Eerst alles meten, dan alles schrijven. Om en om lezen en schrijven liet de
  // browser na elke post de hele pagina opnieuw opmeten (layout thrashing).
  // Of een post zichtbaar is, weet de stijl al; checkVisibility vraagt daarom geen
  // layout. Posts in verborgen secties blijven zonder data-rm staan en komen bij
  // elke ronde terug; zo kosten ze niets zolang ze verborgen blijven.
  var items = Array.prototype.slice.call(document.querySelectorAll('.tl-content:not(.nsfw-media):not([data-rm])'));
  var heights = items.map(function(c){
    var shown = c.checkVisibility ? c.checkVisibility() : c.getClientRects().length > 0;
    return shown ? c.scrollHeight : -1;
  });
  items.forEach(function(c, i){
    if (heights[i] < 0) return;
    c.setAttribute('data-rm', '1');
    if (heights[i] > 360) {
      c.classList.add('tl-clamp');
      var b = document.createElement('button');
      b.type = 'button'; b.className = 'tl-readmore'; b.textContent = RM;
      b.addEventListener('click', function(){
        b.textContent = c.classList.toggle('tl-clamp') ? RM : SL;
      });
      c.insertAdjacentElement('afterend', b);
    }
  });
}

// Paginering: items die de feed later binnenhaalt zouden de scanners missen --
// init() draait per NAVIGATIE, en een pagineer-swap is er geen. Een keer,
// gedelegeerd; op andere pagina's vinden de scanners niets en doen ze niets.
document.body.addEventListener('htmx:afterSettle', function () { wireGifVideos(); wireReadMore(); });
document.addEventListener('fd:section-changed', wireReadMore);
// Items die een live-update los invoegt (live-views.js, shaer-1lt4).
document.addEventListener('klonkt:live-items', function () { wireGifVideos(); wireReadMore(); });
