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

// 3. Lange gesprekken, en de chat die bij het nieuwste bericht blijft, staan
// sinds ddb7ae90 in messages.js, voor Node en Rust samen.

// 4. Ingeklapte gesprekken in Berichten op het dashboard.
//
// Een ingeklapt gesprek toont alleen zijn ongelezen berichten, dus de server
// stuurt de rest niet mee (shorten_threads, data-thread-folded). Zodra je zo'n
// gesprek aanwijst of er met het toetsenbord op komt, haalt dit de nieuwste
// berichten op, zodat ze er bij de klik meestal al zijn. Ook voor wat
// messages.js openzet: de chat, een gesprek met een zoektreffer, of de chat
// na een verversing van de kolom.
(function () {
  function unfold(thread) {
    var list = thread && thread.querySelector(':scope > .msg-thread-msgs[data-thread-folded]:not([data-thread-loading])');
    if (!list || !window.htmx) return;
    list.setAttribute('data-thread-loading', '');
    // Hetzelfde venster als de kolom, anders vindt de server een gesprek
    // verder in de lijst niet.
    var pane = thread.closest('[data-fd-live="messages"]');
    var count = pane ? pane.querySelectorAll('#msg-list > .msg-item').length : 0;
    var url = list.getAttribute('data-thread-folded') + (count ? '&messageCount=' + count : '');
    window.htmx.ajax('GET', url, { source: list, target: list, select: '.msg-thread-msgs', swap: 'outerHTML' });
  }
  function head(e) {
    var who = e.target.closest && e.target.closest('[data-fd-live="messages"] .msg-thread-who');
    if (who) unfold(who.closest('.msg-thread'));
  }
  // Na messages.js, dat in dezelfde gebeurtenis de klassen zet.
  function soon() {
    setTimeout(function () {
      document.querySelectorAll('[data-fd-live="messages"] .msg-thread:is(.is-search-open, :not(.is-collapsed))').forEach(unfold);
    }, 0);
  }
  document.addEventListener('pointerover', head, { passive: true });
  document.addEventListener('focusin', head);
  document.addEventListener('click', head);
  document.addEventListener('input', function (e) { if (e.target && e.target.id === 'msg-q') soon(); });
  document.addEventListener('htmx:afterSettle', function (e) { if (e.target && e.target.id === 'fd-message-pane') soon(); });
  document.addEventListener('pcmsNav', soon);
  // Mislukt het ophalen, dan bij de volgende aanleiding opnieuw.
  document.addEventListener('htmx:afterRequest', function (e) {
    var list = e.detail && e.detail.elt;
    if (list && list.hasAttribute && list.hasAttribute('data-thread-loading') && !e.detail.successful) {
      list.removeAttribute('data-thread-loading');
    }
  });
})();
