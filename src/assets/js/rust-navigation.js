// Paginawissels in de Rust-shell. Alleen de Rust-shell laadt dit bestand.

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
