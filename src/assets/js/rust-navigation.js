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
// messages.js dat bij het indexeren doet. Onderaan: een open chat blijft bij
// het nieuwste bericht terwijl hij groeit.
(function () {
  function scrollBox(el) {
    for (var node = el.parentElement; node; node = node.parentElement) {
      var overflow = getComputedStyle(node).overflowY;
      if ((overflow === 'auto' || overflow === 'scroll') && node.scrollHeight > node.clientHeight) return node;
    }
    return document.scrollingElement || document.documentElement;
  }
  // Hoe ver de onderkant van de chat onder de invoerbalk ligt, en hem daar
  // zetten; dezelfde rekensom als messages.js (belowFold, toBottom).
  function belowFold(thread, box) {
    var foot = thread.querySelector('.msg-chat-foot');
    var dock = foot ? parseFloat(getComputedStyle(foot).bottom) || 0 : 0;
    var edge = box === (document.scrollingElement || document.documentElement) ? window.innerHeight : box.getBoundingClientRect().bottom;
    return thread.getBoundingClientRect().bottom - (edge - dock);
  }
  function toBottom(thread) {
    var box = scrollBox(thread);
    box.scrollTop += belowFold(thread, box);
  }
  document.addEventListener('htmx:configRequest', function (evt) {
    var info = evt.detail || {};
    if (info.verb !== 'get' || !info.parameters) return;
    var target = info.target;
    if (target && target.dataset && target.dataset.fdLive === 'messages') {
      // Heel geopende gesprekken blijven heel, opengeklapte blijven open
      // (deel 4); de rest komt weer ingeklapt.
      var full = [];
      var unfold = [];
      target.querySelectorAll('.msg-thread[data-thread]').forEach(function (thread) {
        var list = thread.querySelector(':scope > .msg-thread-msgs');
        if (!list) return;
        if (list.hasAttribute('data-thread-full')) full.push(thread.dataset.thread);
        else if (!list.hasAttribute('data-thread-folded')) unfold.push(thread.dataset.thread);
      });
      if (full.length) info.parameters.full = full;
      if (unfold.length) info.parameters.unfold = unfold;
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
    var unfolding = list.hasAttribute('data-thread-folded');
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
      // Een uitgeklapt gesprek (deel 4) heeft nu een bericht om op te
      // antwoorden; messages.js toont het invoerveld pas als dat er is. Stond
      // de focus op de pijl terug omdat er nog geen veld was, dan naar het veld.
      var compose = thread.querySelector('[data-msg-chat-compose][hidden]');
      if (compose && thread.querySelector(':scope > .msg-thread-msgs > .msg-sub [data-msg-reply]')) {
        compose.hidden = false;
        var back = thread.querySelector('[data-msg-chat-back]');
        if (back && document.activeElement === back && window.matchMedia('(pointer: fine)').matches) {
          var input = compose.querySelector('textarea');
          if (input) input.focus({ preventScroll: true });
        }
      }
      // Een chat die net uitklapt, opende leeg en dus 'onderaan'; het
      // nieuwste bericht hoort boven de invoerbalk, zoals messages.js het
      // bij het openen zet (toBottom). Anders blijft staan wat je las.
      if (unfolding && thread.classList.contains('is-chat')) toBottom(thread);
      else box.scrollTop = box.scrollHeight - fromBottom;
    });
  });

  // De chat blijft bij het nieuwste bericht. messages.js zet een geopende
  // chat onderaan, maar afbeeldingen in berichten hebben geen vaste maat: als
  // ze binnenkomen duwen ze het nieuwste bericht onder de invoerbalk (op dev
  // tot 550 px). Zolang de lezer onderaan staat, zet dit de chat na elke groei
  // terug, nog voor het tekenen; ook als het invoerveld meegroeit. Scrolt de
  // lezer omhoog, dan blijft alles staan.
  if (typeof ResizeObserver !== 'function') return;
  var watched = null;
  var stick = false;
  var lastBox = null;
  var lastTop = 0;
  var observer = new ResizeObserver(function () {
    if (!watched) return;
    if (!watched.isConnected || !watched.classList.contains('is-chat')) stop();
    else if (stick) toBottom(watched);
  });
  function stop() {
    observer.disconnect();
    watched = null;
  }
  function watch() {
    var thread = document.querySelector('#fd-message-pane .msg-thread.is-chat');
    if (thread === watched) return;
    stop();
    if (!thread) return;
    watched = thread;
    lastBox = scrollBox(thread);
    lastTop = lastBox.scrollTop;
    stick = belowFold(thread, lastBox) < 48;
    observer.observe(thread);
  }
  // Na messages.js, dat in dezelfde gebeurtenis de chat opent of sluit.
  function later() { setTimeout(watch, 0); }
  // Alleen omhoog scrollen maakt los, en weer onderaan komen hecht weer. Ook
  // groei geeft soms een scrollgebeurtenis, en die komt dan vóór de
  // ResizeObserver: daarop afgaan liet de chat juist bij een afbeelding los.
  document.addEventListener('scroll', function () {
    if (!watched) return;
    if (!watched.isConnected || !watched.classList.contains('is-chat')) {
      stop();
      return;
    }
    var box = scrollBox(watched);
    var top = box.scrollTop;
    var near = belowFold(watched, box) < 48;
    if (box === lastBox && top < lastTop - 1) stick = near;
    else if (near) stick = true;
    lastBox = box;
    lastTop = top;
  }, { capture: true, passive: true });
  document.addEventListener('click', function (e) {
    if (e.target.closest && e.target.closest('#fd-message-pane')) later();
  });
  document.addEventListener('htmx:afterSettle', function (e) {
    if (e.target && e.target.id === 'fd-message-pane') later();
  });
  document.addEventListener('pcmsNav', later);
})();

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
