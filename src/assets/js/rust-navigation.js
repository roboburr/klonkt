// Paginawissels en het dashboard in de Rust-shell. Alleen de Rust-shell laadt
// dit bestand.

// 1. Een korte overvloeier (View Transitions).
//
// htmx 1.9 start er een bij elke swap zodra globalViewTransitions aanstaat, en
// vraagt eerst htmx:beforeTransition. Daar laten we alleen een nieuwe pagina
// door: een GET die #pcms-main vervangt. Een like, een stem of een
// vernieuwende kaart blijft direct. Zonder ondersteuning, in een verborgen tab
// of met 'minder beweging' gebeurt er niets extra. De opmaak staat in
// rust-design.css.
(function () {
  if (!window.htmx || typeof document.startViewTransition !== 'function') return;
  var calm = window.matchMedia('(prefers-reduced-motion: reduce)');
  window.htmx.config.globalViewTransitions = true;
  document.addEventListener('htmx:beforeTransition', function (evt) {
    var info = evt.detail || {};
    var target = info.target;
    var verb = info.requestConfig && info.requestConfig.verb;
    var page = target && target.id === 'pcms-main' && verb === 'get';
    if (!page || calm.matches || document.hidden) evt.preventDefault();
  });
})();

// 2. Het dashboard en de hub in één keer naar hun onthouden weergave.
//
// fediverse-dashboard.js onthoudt per tab waar je was (klonkt.viewstate.*),
// bijvoorbeeld /news/preview?panel=messages. chrome.js stuurt een klik op de
// kale link daar met een eigen htmx.ajax naartoe, maar dan is de kale pagina
// al onderweg via de shell of de hx-get van de link. htmx zet het tweede
// verzoek achter het eerste, dus de server en de browser bouwden het
// dashboard twee keer (op dev 2 x 0,1 s server en 2 x 0,13 s opbouw). Hier
// gaat de klik vóór alle anderen meteen naar de onthouden weergave, langs de
// gewone navigatie van de shell. Dezelfde voorwaarden als in chrome.js; die
// ziet daarna een link met een query en doet niets meer.
(function () {
  window.addEventListener('click', function (e) {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    var a = e.target.closest && e.target.closest('a[href]');
    if (!a || a.hasAttribute('data-view-restore')) return;
    var href = a.getAttribute('href') || '';
    var hub = /\/hub$/.test(href) && !a.closest('#reader-feed, #fd-hub-channels');
    var fedi = /\/news\/preview$/.test(href) && !a.closest('#reader-feed, #fd-contacts');
    if (!hub && !fedi) return;
    var url;
    try {
      url = (JSON.parse(sessionStorage.getItem(hub ? 'klonkt.viewstate.hub' : 'klonkt.viewstate.fedi') || '{}') || {}).url;
    } catch (_) { return; }
    if (typeof url !== 'string' || url === href || url.indexOf(href) !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    // Een tijdelijke gewone link, zodat de shell de adresbalk, de
    // terugknop en het scrollen zelf regelt.
    var go = document.createElement('a');
    go.href = url;
    go.hidden = true;
    go.setAttribute('data-view-restore', '');
    (document.getElementById('pcms-main') || document.body).appendChild(go);
    go.click();
    go.remove();
    // De shell laat de hash weg; het dashboard leest er de sectie uit.
    if (url.indexOf('#') !== -1 && location.pathname + location.search + location.hash !== url) {
      try { history.replaceState(history.state, '', url); } catch (_) {}
    }
  }, true);
})();

// 3. Lange gesprekken in Berichten op het dashboard.
//
// De server laat van een lang gesprek alleen de nieuwste berichten zien, met
// bovenaan "Meer laden" (shorten_threads in social-web/src/routes/messages.rs).
// Die knop vervangt de lijst door het hele gesprek. Hier: een verversing van
// de kolom vraagt zo'n geopend gesprek heel terug (?full=), het bijladen
// gebruikt hetzelfde venster als de kolom (messageCount), en daarna blijft
// staan wat je las en worden de antwoord- en bewerkknoppen zichtbaar, zoals
// messages.js dat bij het indexeren doet.
(function () {
  function scrollBox(el) {
    for (var node = el.parentElement; node; node = node.parentElement) {
      var overflow = getComputedStyle(node).overflowY;
      if ((overflow === 'auto' || overflow === 'scroll') && node.scrollHeight > node.clientHeight) return node;
    }
    return document.scrollingElement || document.documentElement;
  }
  document.addEventListener('htmx:configRequest', function (evt) {
    var info = evt.detail || {};
    if (info.verb !== 'get' || !info.parameters) return;
    var target = info.target;
    if (target && target.dataset && target.dataset.fdLive === 'messages') {
      var keys = [];
      target.querySelectorAll('.msg-thread[data-thread]').forEach(function (thread) {
        if (thread.querySelector(':scope > .msg-thread-msgs[data-thread-full]')) keys.push(thread.dataset.thread);
      });
      if (keys.length) info.parameters.full = keys;
      return;
    }
    var button = evt.target;
    if (!button || !button.classList || !button.classList.contains('msg-thread-older-btn')) return;
    var pane = button.closest('[data-fd-live="messages"]');
    if (pane) info.parameters.messageCount = pane.querySelectorAll('#msg-list > .msg-item').length;
  });
  document.addEventListener('htmx:beforeSwap', function (evt) {
    // htmx 1.9 vuurt dit op het doel af (de lijst), niet op de knop.
    var info = evt.detail || {};
    var list = info.target;
    var path = (info.requestConfig && info.requestConfig.path) || '';
    if (!info.shouldSwap || !list || !list.matches || !list.matches('.msg-thread-msgs') || !/[?&]thread=/.test(path)) return;
    var thread = list.closest('.msg-thread');
    var box = scrollBox(list);
    var fromBottom = box.scrollHeight - box.scrollTop;
    // De wissel gebeurt direct na dit event, in dezelfde taak; dit loopt
    // daarna, nog voor het tekenen.
    queueMicrotask(function () {
      if (!thread || !thread.isConnected) return;
      var dialog = document.getElementById('fd-message-reply');
      if (dialog && dialog.showModal) {
        thread.querySelectorAll(':is([data-msg-reply], [data-msg-edit])[hidden]').forEach(function (b) { b.hidden = false; });
      }
      box.scrollTop = box.scrollHeight - fromBottom;
    });
  });
})();
