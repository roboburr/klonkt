// Paginawissels via htmx krijgen een korte overvloeier (View Transitions).
//
// htmx 1.9 start er een bij elke swap zodra globalViewTransitions aanstaat, en
// vraagt eerst htmx:beforeTransition. Daar laten we alleen een nieuwe pagina
// door: een GET die #pcms-main vervangt. Een like, een stem of een
// vernieuwende kaart blijft direct. Zonder ondersteuning, in een verborgen tab
// of met 'minder beweging' gebeurt er niets extra. De opmaak staat in
// rust-design.css; alleen de Rust-shell laadt dit bestand.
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
