// Berichten: filteren, zoeken, en gesprekken in- en uitklappen (shaer-bqr).
//
// Dit stond inline in pages/messages.ejs. Dat werkte alleen na een volledige
// laadbeurt: kwam je hier via een link BINNEN de site, dan arriveerde het script
// via htmx met een nonce die het document niet kent, en weigerde de CSP het
// (shaer-0i6). Chips, zoeken en het inklappen deden dan niets, en de reply-editor
// laadde niet -- dat was Barts melding.
//
// TWEE DINGEN VERANDERD bij de verhuizing, en ze zijn allebei nodig omdat een
// module ANDERS leeft dan een inline script:
//
//   NIETS VASTHOUDEN   het inline script pakte .msg-list, #msg-q en .msg-nomatch
//                      een keer bij het inladen. Een module wordt per document
//                      maar EEN keer geimporteerd, dus als je Berichten verlaat
//                      en terugkomt wijzen die naar elementen die er niet meer
//                      zijn. Nu wordt er per keer opgezocht.
//   OPNIEUW INDEXEREN  bij binnenkomst op deze pagina, niet alleen bij "meer
//                      laden". Anders is de lijst na een navigatie niet
//                      geindexeerd en filtert het zoeken op niets.
//
// Alles gedelegeerd op document, met een slot: de module kan een tweede keer
// geladen worden en mag dan geen tweede stel luisteraars neerzetten.

import { initForm as initReplyEditor } from './reply-editor.js';

(function () {
  'use strict';
  if (window.__msgWired) return;
  window.__msgWired = true;

  var kind = 'all';
  var items = [];

  // Per keer opzoeken. Zie de kop: vasthouden overleeft een navigatie niet.
  function list() { return document.querySelector('.msg-list'); }
  function noMatch() { return document.querySelector('.msg-nomatch'); }
  function query() { return document.getElementById('msg-q'); }

  function indexItem(li) {
    // Een draad indexeren op zijn eerste bubbel zou de rest onvindbaar maken,
    // dus daar nemen we de hele tekst; losse regels blijven gericht geindexeerd.
    if (li.classList.contains('msg-thread')) {
      li._search = ((li.getAttribute('data-who') || '') + ' ' + li.textContent).toLowerCase();
      return;
    }
    var body = li.querySelector('.msg-content');
    var post = li.querySelector('.msg-post');
    var poll = li.querySelector('.msg-poll');
    li._search = ((li.getAttribute('data-who') || '') + ' ' +
      (body ? body.textContent : '') + ' ' + (post ? post.textContent : '') + ' ' +
      (poll ? poll.textContent : '')).toLowerCase();
  }

  function conversationTarget(opener) {
    const thread = opener.closest('.msg-thread');
    const buttons = ':scope > .msg-thread-msgs > .msg-sub [data-msg-reply]';
    return thread?.querySelector(buttons + ':not([data-msg-reply="sent"])') || thread?.querySelector(buttons);
  }

  function reindex() {
    var l = list();
    items = l ? Array.prototype.slice.call(l.querySelectorAll(':scope > .msg-item')) : [];
    items.forEach(function (li) { if (!li._search) indexItem(li); });
    if (document.getElementById('fd-message-reply')?.showModal) {
      l?.querySelectorAll(':is([data-msg-reply], [data-msg-edit])[hidden]').forEach(button => { button.hidden = false; });
      l?.querySelectorAll('[data-msg-thread-reply]').forEach(button => { button.hidden = !conversationTarget(button); });
      const compose = document.querySelector('[data-msg-compose]');
      if (compose) compose.hidden = false;
    }
  }

  function refreshMessages(source, change) {
    const pane = source.closest('#fd-message-pane');
    if (!pane || !Number.isSafeInteger(change?.revision)) return false;
    pane.dispatchEvent(new CustomEvent('fd:messages-changed', { bubbles: true, detail: change }));
    return true;
  }

  function isExpanded(thread) {
    return !thread.classList.contains('is-collapsed') || thread.classList.contains('is-search-open');
  }

  function apply() {
    document.querySelectorAll('.msg-chip').forEach(function (chip) {
      chip.classList.toggle('is-on', chip.getAttribute('data-show') === kind);
    });
    if (!list()) return;
    var qEl = query();
    var term = (qEl && qEl.value || '').trim().toLowerCase();
    var shown = 0;
    items.forEach(function (li) {
      var ok = (kind === 'all' || li.getAttribute('data-kind') === kind) &&
        (!term || li._search.indexOf(term) !== -1);
      li.style.display = ok ? '' : 'none';
      // Een treffer die in een dichtgeklapt gesprek zit, laat anders alleen de
      // naam zien: je zoekt iets, het staat er, en je ziet het niet. Zolang er
      // gezocht wordt gaat zo'n gesprek open, tenzij de lezer het dichtklapt.
      if (li.classList.contains('msg-thread')) {
        li.classList.toggle('is-search-open', !!term && ok && !li.hasAttribute('data-search-collapsed'));
        li.querySelector('.msg-thread-who').setAttribute('aria-expanded', String(isExpanded(li)));
      }
      if (ok) shown++;
    });
    var nm = noMatch();
    if (nm) nm.hidden = shown !== 0;
  }

  document.addEventListener('fd:reveal-message', event => {
    const row = event.target.closest('.msg-item');
    if (row?.style.display === 'none') {
      kind = 'all';
      const search = query();
      if (search) search.value = '';
      apply();
    }
    event.target.scrollIntoView({ block: 'nearest' });
  });

  // In- en uitklappen door op de tegenpartij te tikken. De stand leeft alleen in
  // deze pagina: standaard INGEKLAPT, met alleen het ongelezene zichtbaar (Barts
  // wens, 1-12, shaer-evoq), en na een herlading weer. Dat is bewust -- een
  // gesprek dat je gisteren openklapte openhouden is niet hetzelfde als lezen
  // wat er nu nieuw is.
  document.addEventListener('click', function (e) {
    var who = e.target.closest && e.target.closest('.msg-thread-who'); if (!who) return;
    var li = who.closest('.msg-thread'); if (!li) return;
    var collapse = isExpanded(li);
    li.classList.toggle('is-collapsed', collapse);
    li.classList.remove('is-search-open');
    li.toggleAttribute('data-search-collapsed', collapse && !!query()?.value.trim());
    who.setAttribute('aria-expanded', String(!collapse));
  });

  document.addEventListener('click', function (e) {
    var chip = e.target.closest && e.target.closest('.msg-chip'); if (!chip) return;
    kind = chip.getAttribute('data-show');
    apply();
  });

  // Gedelegeerd in plaats van op het invoerveld zelf: dat veld wordt bij een
  // navigatie vervangen.
  document.addEventListener('input', function (e) {
    if (e.target.id !== 'msg-q') return;
    for (var item of items) item.removeAttribute('data-search-collapsed');
    apply();
  });

  function initRecipient(form, signal) {
    const input = form.elements.recipient;
    const options = form.querySelector('#fd-recipient-options');
    const error = form.querySelector('#fd-recipient-error');
    let active = -1;

    function dismiss() {
      active = -1;
      options.hidden = true;
      input.setAttribute('aria-expanded', 'false');
      input.removeAttribute('aria-activedescendant');
    }

    function suggest() {
      dismiss();
      const term = input.value.trim().replace(/^@/, '').toLowerCase();
      const matching = term ? [...document.querySelectorAll('#fd-contacts [data-fd-recipient]')]
        .map(row => row.dataset)
        .filter(row => row.fdRecipientHandle.toLowerCase().includes(term) || row.fdRecipientName.toLowerCase().includes(term))
        .slice(0, 6) : [];
      options.replaceChildren(...matching.map((row, index) => {
        const option = document.createElement('li');
        option.id = 'fd-recipient-option-' + index;
        option.setAttribute('role', 'option');
        option.setAttribute('aria-selected', 'false');
        option.dataset.actor = row.fdRecipient;
        option.dataset.handle = row.fdRecipientHandle;
        const name = document.createElement('strong');
        name.textContent = row.fdRecipientName;
        const handle = document.createElement('small');
        handle.textContent = row.fdRecipientHandle;
        option.append(name, handle);
        return option;
      }));
      options.hidden = !matching.length;
      input.setAttribute('aria-expanded', String(!!matching.length));
    }

    function choose(option) {
      input.value = option.dataset.handle;
      form.elements.to.value = option.dataset.actor;
      input.removeAttribute('aria-invalid');
      error.hidden = true;
      dismiss();
      form.querySelector('.re-editor').focus();
    }

    input.addEventListener('input', () => {
      form.elements.to.value = '';
      input.removeAttribute('aria-invalid');
      error.hidden = true;
      suggest();
    }, { signal });
    input.addEventListener('blur', dismiss, { signal });
    input.addEventListener('keydown', (event) => {
      if (event.isComposing) return;
      if (event.key === 'Enter') {
        event.preventDefault();
        if (active >= 0) choose(options.children[active]);
        else form.querySelector('.re-editor').focus();
      } else if (event.key === 'Escape' && !options.hidden) {
        event.preventDefault();
        dismiss();
      } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        if (options.hidden) suggest();
        if (options.hidden) return;
        event.preventDefault();
        const length = options.children.length;
        active = event.key === 'ArrowDown' ? (active + 1) % length : (active <= 0 ? length - 1 : active - 1);
        const option = options.children[active];
        for (const row of options.children) row.setAttribute('aria-selected', String(row === option));
        input.setAttribute('aria-activedescendant', option.id);
        option.scrollIntoView({ block: 'nearest' });
      }
    }, { signal });
    options.addEventListener('pointerdown', (event) => {
      if (event.target.closest('[role="option"]')) event.preventDefault();
    }, { signal });
    options.addEventListener('click', (event) => {
      const option = event.target.closest('[role="option"]');
      if (option) choose(option);
    }, { signal });
  }

  document.addEventListener('click', function (event) {
    const opener = event.target.closest('[data-msg-thread-reply], [data-msg-reply], [data-msg-compose], [data-msg-edit]');
    if (!opener) return;
    const dialog = document.getElementById('fd-message-reply');
    if (!dialog?.showModal || dialog.open) return;

    const conversation = opener.hasAttribute('data-msg-thread-reply');
    const target = conversation ? conversationTarget(opener) : opener;
    if (!target) return;

    const editing = opener.hasAttribute('data-msg-edit');
    const template = dialog.querySelector(editing ? 'template[data-msg-edit-form]' : 'template:not([data-msg-edit-form])');
    const contents = template.content.cloneNode(true);
    const form = contents.querySelector('form');
    const head = form.querySelector('.re-head');
    const close = head.querySelector('.re-cancel');
    const title = head.querySelector('.re-head-title');
    title.id = 'fd-message-reply-title';
    const compose = opener.hasAttribute('data-msg-compose');
    const recipientBlock = contents.querySelector('.fd-recipient');
    const preview = contents.querySelector('.fd-reply-source');
    const editor = form.querySelector('.re-editor');
    if (editing) {
      close.autofocus = true;
      title.textContent = opener.getAttribute('aria-label');
      form.action = opener.dataset.msgEdit;
      editor.innerHTML = opener.dataset.editHtml;
      const lang = form.elements.language;
      const originalLang = opener.dataset.editLanguage;
      if (originalLang) {
        if (![...lang.options].some(option => option.value === originalLang)) lang.add(new Option(originalLang, originalLang));
        lang.value = originalLang;
      }
    } else if (compose) {
      preview.remove();
      head.after(recipientBlock);
      form.elements.recipient.autofocus = true;
      title.textContent = opener.textContent.trim();
      editor.dataset.ph = opener.dataset.msgCompose;
      editor.setAttribute('aria-label', opener.dataset.msgCompose);
    } else {
      recipientBlock.remove();
      close.autofocus = true;
      head.after(preview);
      const message = target.closest('.msg-sub');
      preview.querySelector('strong').textContent = message.querySelector('.msg-who').textContent.trim();
      preview.querySelector('small').textContent = message.querySelector('.msg-time')?.textContent || '';
      const source = preview.querySelector('p');
      const excerpt = (message.querySelector('.msg-content')?.innerText || '').trim();
      source.textContent = excerpt.length > 220 ? excerpt.slice(0, 220) + '…' : excerpt;
      source.hidden = !excerpt;
      form.elements.message_type.value = target.dataset.msgReply;
      form.elements.message_id.value = target.dataset.messageId;
    }
    const slot = dialog.querySelector('.fd-reply-form');
    slot.replaceChildren(contents);
    const controller = new AbortController();
    const { signal } = controller;
    initReplyEditor(form, signal);
    const recipient = form.elements.recipient;
    if (recipient) initRecipient(form, signal);

    const error = dialog.querySelector('.fd-reply-error');
    error.textContent = editing ? error.dataset.editError : error.dataset.replyError;
    const send = form.querySelector('.re-send');
    error.hidden = true;
    let saved;
    dialog.addEventListener('cancel', (e) => {
      if (form.dataset.sending) e.preventDefault();
    }, { signal });
    dialog.addEventListener('close', () => {
      controller.abort();
      slot.replaceChildren();
      if (opener.isConnected) opener.focus({ preventScroll: true });
      if (saved) refreshMessages(dialog, saved);
    }, { once: true });

    form.addEventListener('submit', async (e) => {
      if (e.defaultPrevented) return;
      e.preventDefault();
      if (form.dataset.sending || form.querySelector('.re-att-busy')) return;
      form.dataset.sending = '1';
      close.disabled = send.disabled = true;
      error.hidden = true;
      try {
        const response = await fetch(form.action, {
          method: 'POST', body: new URLSearchParams(new FormData(form)),
          headers: { 'X-Requested-With': 'fetch' }, credentials: 'same-origin', signal,
        });
        const result = await response.json();
        if (response.ok && result.ok) {
          saved = result;
          dialog.close();
        } else if (recipient && result.error === 'reply_target') {
          recipient.setAttribute('aria-invalid', 'true');
          form.querySelector('#fd-recipient-error').hidden = false;
          recipient.focus();
        } else {
          throw new Error();
        }
      } catch {
        if (!signal.aborted) {
          error.hidden = false;
          error.scrollIntoView({ block: 'nearest' });
        }
      } finally {
        delete form.dataset.sending;
        close.disabled = send.disabled = false;
      }
    }, { signal });

    // Op een telefoon houdt de lightbox rekening met het schermtoetsenbord.
    const viewport = window.visualViewport;
    const fit = () => dialog.style.setProperty('--fd-reply-viewport', viewport.height + 'px');
    if (viewport) {
      fit();
      viewport.addEventListener('resize', fit, { signal });
    }
    dialog.showModal();
    if (compose) recipient.focus({ preventScroll: true });
    else if (conversation || window.matchMedia('(min-width: 701px) and (pointer: fine)').matches) editor.focus({ preventScroll: true });
  });

  document.body.addEventListener('htmx:afterSettle', function (e) {
    // "Meer laden" voegt rijen toe aan de bestaande lijst; een navigatie brengt
    // een hele nieuwe lijst. In beide gevallen opnieuw indexeren en de actieve
    // chip toepassen.
    if (e.target && (e.target.id === 'msg-list' || e.target.id === 'fd-message-pane' || e.target.querySelector && e.target.querySelector('.msg-list'))) {
      reindex();
      apply();
    }
  });

  // De bookmarklet-knop: bouwt zijn href pas in de browser, want hij heeft de
  // origin nodig.
  function wireBookmarklet() {
    var a = document.getElementById('fedi-bm-btn');
    if (!a || a.__wired) return;
    a.__wired = true;
    a.setAttribute('href', "javascript:void(window.open('" + location.origin + "/authorize_interaction?uri='+encodeURIComponent(window.location.href)))");
    a.addEventListener('click', function (e) {
      e.preventDefault();
      a.classList.add('nudge');
      setTimeout(function () { a.classList.remove('nudge'); }, 600);
    });
  }

  // Zwaaien ter plekke: een seintje is geen paginawissel.
  //
  // Het formulier blijft een echt formulier -- zonder JS post het en leidt de
  // route om, precies als vroeger. Hier onderscheppen we het en sturen het met
  // fetch, zoals like/boost in de Krant het al deden.
  //
  // LET OP DE VERZENDKNOP. Deze formulieren hebben er MEERDERE ("Wat leuk!",
  // "Hoe gaat het?", "Terug"), elk met een eigen name="text". FormData(f) neemt
  // de aangeklikte knop NIET mee -- dat doet de browser alleen bij een echte
  // verzending. Zonder submitter vertrekt er dus een zwaai zonder tekst, en die
  // weigert de route. Vandaar submitter, met een terugval op de eerste knop.
  document.addEventListener('submit', function (e) {
    var f = e.target.closest && e.target.closest('.msg-wave, .msg-quickreply');
    if (!f || f.dataset.sending) return;
    e.preventDefault();
    var knoppen = [].slice.call(f.querySelectorAll('button'));
    var knop = e.submitter || knoppen[0];
    if (!knop) return;
    f.dataset.sending = '1';
    knoppen.forEach(function (b) { b.disabled = true; });
    var body = new URLSearchParams();
    new FormData(f).forEach(function (v, k) { body.append(k, v); });
    if (knop.name) body.set(knop.name, knop.value);
    fetch(f.action, {
      method: 'POST', body: body,
      headers: { 'X-Requested-With': 'fetch' },
      credentials: 'same-origin',
    })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (j) {
        if (!j || !j.ok) throw new Error('geweigerd');
        delete f.dataset.sending;
        if (!f.isConnected) return;
        if (!refreshMessages(f, j) && j.location) location.assign(j.location);
      })
      .catch(function () {
        // Mislukt: alles terug zoals het was, zodat een tweede poging kan.
        delete f.dataset.sending;
        knoppen.forEach(function (b) { b.disabled = false; });
        f.classList.add('is-failed');
        setTimeout(function () { f.classList.remove('is-failed'); }, 600);
      });
  });

  function syncKindFromDom() {
    var l = list();
    var initial = l && l.getAttribute('data-show');
    kind = initial || 'all';
  }
  function start() { syncKindFromDom(); reindex(); apply(); wireBookmarklet(); }
  start();
  // Kom je hier via een link binnen de site, dan is de lijst er pas na de swap.
  document.body.addEventListener('pcmsNav', start);
})();
