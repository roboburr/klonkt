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

import { initForm as initReplyEditor, initEmojiPicker } from './reply-editor.js';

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

  // Waar een antwoord uit het gesprek zelf heen gaat: het NIEUWSTE ontvangen
  // bericht, en anders je eigen nieuwste. In het dashboard staat het nieuwste
  // sinds 9-12-2026 onderaan (de chat), dus de LAATSTE treffer.
  function conversationTarget(opener) {
    const thread = opener.closest('.msg-thread');
    if (!thread) return null;
    const buttons = ':scope > .msg-thread-msgs > .msg-sub [data-msg-reply]';
    const last = (selector) => [...thread.querySelectorAll(selector)].pop() || null;
    return last(buttons + ':not([data-msg-reply="sent"])') || last(buttons);
  }

  function reindex() {
    var l = list();
    items = l ? Array.prototype.slice.call(l.querySelectorAll(':scope > .msg-item')) : [];
    items.forEach(function (li) { if (!li._search) indexItem(li); });
    if (document.getElementById('fd-message-reply')?.showModal) {
      l?.querySelectorAll(':is([data-msg-reply], [data-msg-edit])[hidden]').forEach(button => { button.hidden = false; });
      const compose = document.querySelector('[data-msg-compose]');
      if (compose) compose.hidden = false;
    }
    // Het invoerveld van de chat verschijnt alleen als er een bericht is om op
    // te antwoorden: zonder doel weet de route niet waar het heen moet.
    l?.querySelectorAll('[data-msg-chat-compose]').forEach(form => {
      form.hidden = !conversationTarget(form);
      initEmojiPicker(form, form.querySelector('textarea'));
    });
  }

  /* ── De chat (dashboard) ────────────────────────────────────────────────
     Een klik op een gesprek in de Berichten-kolom vervangt de lijst door dat
     gesprek, als chat: oud boven, nieuw onder, het invoerveld eronder, en een
     pijl terug (Robin, 9-12-2026). De stand leeft hier en niet in de markup:
     live-views.js vervangt de hele kolom zodra er iets nieuws is, en dan zetten
     we de chat op dezelfde plek terug. */
  var chatKey = null;      // data-thread van het open gesprek
  var listTop = 0;         // waar de lijst stond, voor de weg terug
  var keepBottom = false;  // na een verversing onderaan blijven
  var refocus = false;     // stond de cursor vóór de verversing in het veld
  // Half getypte berichten, per gesprek. Een verborgen veld met tekst erin
  // houdt live-views.js tegen (de kolom is dan 'bezig'), dus bij het sluiten
  // gaat de tekst hierheen en het veld leeg; bij het openen komt hij terug.
  var drafts = new Map();

  function chatPane() { return document.getElementById('fd-message-pane'); }

  // De kolom scrolt zelf op een breed scherm; op een telefoon scrolt het venster.
  function scrollBox(el) {
    for (let node = el.parentElement; node; node = node.parentElement) {
      const overflow = getComputedStyle(node).overflowY;
      if ((overflow === 'auto' || overflow === 'scroll') && node.scrollHeight > node.clientHeight) return node;
    }
    return document.scrollingElement;
  }
  // Hoe ver de onderkant van het gesprek onder de zichtbare onderrand ligt.
  // Niet scrollHeight van het scrollvak: op een telefoon scrolt het venster en
  // staat de voettekst van de pagina nog onder het gesprek. De invoerbalk plakt
  // boven de vaste balken onderin; zijn 'bottom' is hoe hoog die samen zijn.
  function belowFold(thread, box) {
    const foot = thread.querySelector('.msg-chat-foot');
    const dock = foot ? parseFloat(getComputedStyle(foot).bottom) || 0 : 0;
    const edge = box === document.scrollingElement ? window.innerHeight : box.getBoundingClientRect().bottom;
    return thread.getBoundingClientRect().bottom - (edge - dock);
  }
  function atBottom(thread, box) { return belowFold(thread, box) < 48; }
  function toBottom(thread) { const box = scrollBox(thread); box.scrollTop += belowFold(thread, box); }

  // Op een smal scherm plakt de tabbalk van het dashboard (.fd-jumps) bovenin;
  // de kop van het gesprek plakt er direct onder. Op een breed scherm is die
  // balk er niet en scrolt de kolom zelf: dan 0.
  function stickyTop() {
    const jumps = document.querySelector('.fd-jumps');
    if (!jumps || !jumps.offsetParent) return 0;
    const style = getComputedStyle(jumps);
    return style.position === 'sticky' ? (parseFloat(style.top) || 0) + jumps.offsetHeight : 0;
  }

  // Het veld groeit mee met wat je typt, tot de maximale hoogte uit de CSS;
  // pas daarna krijgt het een schuifbalk.
  function sizeInput(textarea) {
    textarea.style.height = 'auto';
    const border = textarea.offsetHeight - textarea.clientHeight;
    textarea.style.height = textarea.scrollHeight + border + 'px';
    textarea.style.overflowY = textarea.scrollHeight > textarea.clientHeight + 1 ? 'auto' : 'hidden';
  }

  function chatInput(thread) { return thread.querySelector('[data-msg-chat-compose] textarea'); }
  function restoreDraft(thread) {
    const input = chatInput(thread);
    if (!input || !drafts.has(thread.dataset.thread)) return;
    input.value = drafts.get(thread.dataset.thread);
    sizeInput(input);
  }

  function markChat(pane, thread) {
    for (const other of pane.querySelectorAll('.msg-thread.is-chat')) {
      if (other !== thread) other.classList.remove('is-chat');
    }
    pane.classList.add('is-chatting');
    pane.style.setProperty('--msg-chat-top', stickyTop() + 'px');
    thread.classList.add('is-chat');
    thread.classList.remove('is-collapsed', 'is-search-open');
    thread.querySelector('.msg-thread-who')?.setAttribute('aria-expanded', 'true');
  }

  function openChat(thread) {
    const pane = thread.closest('#fd-message-pane');
    if (!pane) return;
    if (!chatKey) listTop = scrollBox(pane).scrollTop;
    chatKey = thread.dataset.thread;
    markChat(pane, thread);
    restoreDraft(thread);
    toBottom(thread);
    // Op een toetsenbordscherm meteen kunnen typen. Op een telefoon niet: daar
    // schuift het schermtoetsenbord dan over het gesprek dat je wilde lezen.
    const input = thread.querySelector('[data-msg-chat-compose]:not([hidden]) textarea');
    const target = input && window.matchMedia('(pointer: fine)').matches ? input : thread.querySelector('[data-msg-chat-back]');
    target?.focus({ preventScroll: true });
  }

  function closeChat(pane) {
    const thread = pane.querySelector('.msg-thread.is-chat');
    chatKey = null;
    pane.classList.remove('is-chatting');
    if (!thread) return;
    thread.classList.remove('is-chat');
    thread.classList.add('is-collapsed');
    const input = chatInput(thread);
    if (input) { input.value = ''; input.style.height = ''; }
    const who = thread.querySelector('.msg-thread-who');
    who?.setAttribute('aria-expanded', 'false');
    scrollBox(pane).scrollTop = listTop;
    who?.focus({ preventScroll: true });
  }

  // Een verversing brengt een nieuwe kolom zonder chatstand. Vóór de wissel
  // vastleggen waar je was; direct erna (afterSwap, nog vóór het tekenen, dus
  // zonder flits van de lijst) de chat terugzetten.
  var chatScroll = null;
  document.addEventListener('htmx:beforeSwap', function (e) {
    if (e.detail.target?.id !== 'fd-message-pane' || !chatKey) return;
    const box = scrollBox(e.detail.target);
    const open = e.detail.target.querySelector('.msg-thread.is-chat');
    chatScroll = { top: box.scrollTop, bottom: !!open && atBottom(open, box) };
    // De wissel vervangt het veld; stond de cursor erin, dan komt hij terug.
    refocus = !!open && !!document.activeElement?.closest('.msg-thread.is-chat [data-msg-chat-compose]');
  });
  document.addEventListener('htmx:afterSwap', function (e) {
    if (e.detail.target?.id !== 'fd-message-pane' || !chatKey) return;
    const pane = chatPane();
    const thread = pane && [...pane.querySelectorAll('.msg-thread[data-thread]')].find(li => li.dataset.thread === chatKey);
    if (!thread) { chatKey = null; return; }   // het gesprek is er niet meer
    markChat(pane, thread);
    const box = scrollBox(pane);
    if (keepBottom || chatScroll?.bottom) toBottom(thread);
    else if (chatScroll) box.scrollTop = chatScroll.top;
    keepBottom = false;
    chatScroll = null;
  });

  // Elke eigen verzending in de chat (een bericht of een zwaai) hoort onderaan
  // te staan als de kolom terugkomt.
  document.addEventListener('fd:messages-changed', function () {
    if (chatKey) keepBottom = true;
  });

  document.addEventListener('click', function (e) {
    const back = e.target.closest && e.target.closest('[data-msg-chat-back]');
    if (!back) return;
    const pane = back.closest('#fd-message-pane');
    if (pane) closeChat(pane);
  });

  document.addEventListener('keydown', function (e) {
    if (e.key !== 'Escape' || e.isComposing || !chatKey || e.defaultPrevented || document.querySelector('dialog[open]')) return;
    const pane = chatPane();
    if (pane && (!e.target.closest || !e.target.closest('input, select, [contenteditable=true]'))) closeChat(pane);
  });

  // Enter verstuurt en Shift+Enter is een nieuwe regel, zoals in elke chat op
  // een computer. Op een aanraakscherm is Enter een nieuwe regel (net als
  // WhatsApp daar): versturen gaat met de knop.
  document.addEventListener('keydown', function (e) {
    if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return;
    const input = e.target.closest && e.target.closest('[data-msg-chat-compose] textarea');
    if (!input || window.matchMedia('(pointer: coarse)').matches) return;
    e.preventDefault();
    input.form.requestSubmit();
  });

  document.addEventListener('input', function (e) {
    if (!e.target.matches || !e.target.matches('[data-msg-chat-compose] textarea')) return;
    sizeInput(e.target);
    const key = e.target.closest('.msg-thread')?.dataset.thread;
    if (key && e.target.value) drafts.set(key, e.target.value);
    else if (key) drafts.delete(key);
  });

  // Een klik of tik op Verstuur haalt de focus niet uit het veld. Dan geldt
  // voor de knop hetzelfde als voor Enter: na het versturen sta je weer in het
  // veld, en op een telefoon blijft het toetsenbord zolang open.
  document.addEventListener('mousedown', function (e) {
    if (e.button === 0 && e.target.closest && e.target.closest('.msg-chat-send')) e.preventDefault();
  });

  document.addEventListener('submit', async function (e) {
    const form = e.target.closest && e.target.closest('[data-msg-chat-compose]');
    if (!form) return;
    e.preventDefault();
    const input = form.elements.text;
    const error = form.querySelector('.msg-chat-error');
    if (form.dataset.sending || !input.value.trim()) return;
    const target = conversationTarget(form);
    if (!target) { error.hidden = false; return; }
    form.elements.message_type.value = target.dataset.msgReply;
    form.elements.message_id.value = target.dataset.messageId;
    const send = form.querySelector('.msg-chat-send');
    form.dataset.sending = '1';
    send.disabled = true;
    error.hidden = true;
    try {
      const response = await fetch(form.action, {
        method: 'POST', body: new URLSearchParams(new FormData(form)),
        headers: { 'X-Requested-With': 'fetch' }, credentials: 'same-origin',
      });
      const result = await response.json();
      if (!response.ok || !result.ok) throw new Error();
      input.value = '';
      sizeInput(input);
      drafts.delete(form.closest('.msg-thread')?.dataset.thread);
      // Het veld is weer leeg en dus niet 'bezig' (live-views.js): de
      // verversing komt meteen, en de cursor blijft in het gesprek.
      refreshMessages(form, result);
    } catch {
      error.hidden = false;
    } finally {
      delete form.dataset.sending;
      send.disabled = false;
    }
  });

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
    // In de chat is wat je net stuurde het nieuwste, en dat staat onderaan.
    const chat = event.target.closest('.msg-thread.is-chat');
    if (chat) toBottom(chat);
    else event.target.scrollIntoView({ block: 'nearest' });
  });

  // In- en uitklappen door op de tegenpartij te tikken. De stand leeft alleen in
  // deze pagina: standaard INGEKLAPT, met alleen het ongelezene zichtbaar (Barts
  // wens, 1-12, shaer-evoq), en na een herlading weer. Dat is bewust -- een
  // gesprek dat je gisteren openklapte openhouden is niet hetzelfde als lezen
  // wat er nu nieuw is.
  //
  // In het dashboard opent dezelfde tik het gesprek als chat (zie onder).
  document.addEventListener('click', function (e) {
    var who = e.target.closest && e.target.closest('.msg-thread-who'); if (!who) return;
    var li = who.closest('.msg-thread'); if (!li) return;
    if (li.closest('#fd-message-pane')) {
      if (!li.classList.contains('is-chat')) openChat(li);
      return;
    }
    var collapse = isExpanded(li);
    li.classList.toggle('is-collapsed', collapse);
    li.classList.remove('is-search-open');
    li.toggleAttribute('data-search-collapsed', collapse && !!query()?.value.trim());
    who.setAttribute('aria-expanded', String(!collapse));
    if (!collapse) revealEnd(li);
  });

  // Het nieuwste staat onderaan een gesprek (sinds 9-12-2026). Klap je een
  // lang gesprek open, dan hoort dat nieuwste in beeld, met de antwoordknop
  // eronder: net ver genoeg scrollen dat de onderkant zichtbaar is, en niet
  // als die dat al is.
  function revealEnd(thread) {
    const end = thread.lastElementChild;
    const target = end?.matches('.msg-thread-msgs') ? end.lastElementChild : end;
    target?.scrollIntoView({ block: 'nearest' });
  }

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

  // Wie het antwoord noemt, als chips met een kruisje (shaer-4mo). Zonder
  // genoemden geen balk en geen veld: dan laat de server ze zoals ze waren.
  function fillMentions(form, json) {
    const slot = form.querySelector('template[data-re-mentions]');
    if (!slot) return;
    let people = [];
    try { people = JSON.parse(json || '[]'); } catch { /* geen balk */ }
    if (Array.isArray(people) && people.length) {
      const bar = slot.content.cloneNode(true);
      bar.querySelector('input[name="mentions"]').value = JSON.stringify(people);
      const chip = bar.querySelector('.re-mention');
      for (const p of people) {
        const c = chip.cloneNode(true);
        c.dataset.uri = p.uri;
        c.prepend(String(p.handle || p.uri).replace(/^@?/, '@'));
        chip.before(c);
      }
      chip.remove();
      form.querySelector('.re-head').after(bar);   // onder de titel, zoals de aanhaling bij een antwoord
    }
    slot.remove();
  }

  document.addEventListener('click', function (event) {
    const opener = event.target.closest('[data-msg-reply], [data-msg-compose], [data-msg-edit]');
    if (!opener) return;
    const dialog = document.getElementById('fd-message-reply');
    if (!dialog?.showModal || dialog.open) return;

    const target = opener;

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
      fillMentions(form, opener.dataset.editMentions);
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
    else if (window.matchMedia('(min-width: 701px) and (pointer: fine)').matches) editor.focus({ preventScroll: true });
  });

  document.body.addEventListener('htmx:afterSettle', function (e) {
    // "Meer laden" voegt rijen toe aan de bestaande lijst; een navigatie brengt
    // een hele nieuwe lijst. In beide gevallen opnieuw indexeren en de actieve
    // chip toepassen.
    if (e.target && (e.target.id === 'msg-list' || e.target.id === 'fd-message-pane' || e.target.querySelector && e.target.querySelector('.msg-list'))) {
      // htmx 1.9 zet bij het afronden de class van elk element MET een id terug
      // naar wat de server stuurde (attributesToSettle). De kolom heeft een id,
      // dus daar verdwijnt .is-chatting weer; het gesprek zelf heeft er geen.
      // Daarom hier nog een keer, na afterSwap.
      if (chatKey && e.target.id === 'fd-message-pane') {
        const thread = [...e.target.querySelectorAll('.msg-thread[data-thread]')].find(li => li.dataset.thread === chatKey);
        if (thread) markChat(e.target, thread);
      }
      reindex();
      apply();
      // Pas nu is het invoerveld zichtbaar (reindex): pas nu kan de tekst zijn
      // hoogte meten en de focus erin.
      const chat = chatKey && chatPane()?.querySelector('.msg-thread.is-chat');
      if (chat) restoreDraft(chat);
      if (chat && refocus) chat.querySelector('[data-msg-chat-compose]:not([hidden]) textarea')?.focus({ preventScroll: true });
      refocus = false;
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

  let waveFeedbackTimer;
  function waveFeedback(form, failed) {
    const text = failed ? form.dataset.rustWaveFailed : form.dataset.rustWaveSent;
    if (!text) return;
    let notice = document.getElementById('rust-wave-feedback');
    if (!notice) {
      notice = document.createElement('div');
      notice.id = 'rust-wave-feedback';
      notice.setAttribute('role', 'status');
      document.body.append(notice);
    }
    notice.classList.toggle('is-failed', failed);
    notice.textContent = text;
    notice.hidden = false;
    clearTimeout(waveFeedbackTimer);
    waveFeedbackTimer = setTimeout(() => { notice.hidden = true; }, failed ? 5000 : 3000);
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
    if (!f || (!f.dataset.rustWaveSent && f.dataset.sending)) return;
    e.preventDefault();
    if (f.dataset.sending) return;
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
        if (f.dataset.rustWaveSent) knoppen.forEach(function (b) { b.disabled = false; });
        if (!f.isConnected) return;
        waveFeedback(f, false);
        if (!refreshMessages(f, j)) {
          if (j.location) location.assign(j.location);
          else if (f.dataset.rustWaveSent && window.htmx) {
            // De server kan de zwaai hebben opgeslagen zonder een revisie terug
            // te kunnen lezen. Ververs dan de huidige berichtenkolom één keer.
            const pane = f.closest('#fd-message-pane');
            if (pane?.dataset.liveUrl) {
              const url = new URL(pane.dataset.liveUrl, location.href);
              if (url.origin === location.origin) {
                url.searchParams.set('messageCount', pane.querySelectorAll('#msg-list > .msg-item').length);
                window.htmx.ajax('GET', url.pathname + url.search, { source: pane, target: pane, swap: 'outerHTML show:none' }).catch(() => {});
              }
            }
          }
        }
      })
      .catch(function () {
        // Mislukt: alles terug zoals het was, zodat een tweede poging kan.
        delete f.dataset.sending;
        knoppen.forEach(function (b) { b.disabled = false; });
        if (f.isConnected) waveFeedback(f, true);
        f.classList.add('is-failed');
        setTimeout(function () { f.classList.remove('is-failed'); }, 600);
      });
  });

  function syncKindFromDom() {
    var l = list();
    var initial = l && l.getAttribute('data-show');
    kind = initial || 'all';
  }
  function start() {
    syncKindFromDom(); reindex(); apply(); wireBookmarklet();
    // Een nieuwe kolom begint als lijst. Brengt de server er een gesprek open
    // mee (?openThread=, bijvoorbeeld na een zwaai zonder script), dan opent
    // dat in het dashboard meteen als chat.
    chatKey = null;
    const open = chatPane()?.querySelector('.msg-list > .msg-thread:not(.is-collapsed)');
    if (open) openChat(open);
    // Op de losse pagina: na een zwaai zonder script (?openThread=) komt de
    // pagina terug met dat gesprek open, en wat je stuurde staat onderaan.
    // Laat dat zien. (Na een antwoord stuurt de route geen openThread mee.)
    else if (!chatPane()) {
      const thread = document.querySelector('.msg-list > .msg-thread:not(.is-collapsed)');
      if (thread) revealEnd(thread);
    }
  }
  start();
  // Kom je hier via een link binnen de site, dan is de lijst er pas na de swap.
  document.body.addEventListener('pcmsNav', start);

  // ── Lange gesprekken op het dashboard ──────────────────────────────────
  // Uit de Rust-branch (b23a3b4d, rust-navigation.js). De server laat van een
  // lang gesprek alleen de nieuwste berichten zien, met bovenaan "Meer laden"
  // (shortenThreads in routes/posts.js). Die knop vervangt de lijst door het
  // hele gesprek. Hier: een verversing van de kolom vraagt zo'n geopend gesprek
  // heel terug (?full=), het bijladen gebruikt hetzelfde venster als de kolom
  // (messageCount), en daarna blijft staan wat je las en worden de antwoord-
  // en bewerkknoppen zichtbaar, zoals bij het indexeren hierboven.
  document.addEventListener('htmx:configRequest', function (evt) {
    const info = evt.detail || {};
    if (info.verb !== 'get' || !info.parameters) return;
    const target = info.target;
    if (target?.dataset?.fdLive === 'messages') {
      const full = [];
      target.querySelectorAll('.msg-thread[data-thread]').forEach(thread => {
        if (thread.querySelector(':scope > .msg-thread-msgs[data-thread-full]')) full.push(thread.dataset.thread);
      });
      if (full.length) info.parameters.full = full;
      return;
    }
    const button = evt.target;
    if (!button?.classList?.contains('msg-thread-older-btn')) return;
    const pane = button.closest('[data-fd-live="messages"]');
    if (pane) info.parameters.messageCount = pane.querySelectorAll('#msg-list > .msg-item').length;
  });
  document.addEventListener('htmx:beforeSwap', function (evt) {
    // htmx 1.9 vuurt dit op het doel af (de lijst), niet op de knop.
    const info = evt.detail || {};
    const target = info.target;
    const path = info.requestConfig?.path || '';
    if (!info.shouldSwap || !target?.matches?.('.msg-thread-msgs') || !/[?&]thread=/.test(path)) return;
    const thread = target.closest('.msg-thread');
    const box = scrollBox(target);
    const fromBottom = box.scrollHeight - box.scrollTop;
    // De wissel gebeurt direct na dit event, in dezelfde taak; dit loopt
    // daarna, nog voor het tekenen.
    queueMicrotask(function () {
      if (!thread?.isConnected) return;
      if (document.getElementById('fd-message-reply')?.showModal) {
        thread.querySelectorAll(':is([data-msg-reply], [data-msg-edit])[hidden]').forEach(b => { b.hidden = false; });
      }
      box.scrollTop = box.scrollHeight - fromBottom;
    });
  });

  // ── De chat blijft bij het nieuwste bericht ────────────────────────────
  // Uit de Rust-branch (dc4def4f). Een geopende chat staat onderaan, maar
  // afbeeldingen in berichten hebben geen vaste maat: als ze binnenkomen
  // duwen ze het nieuwste bericht onder de invoerbalk (op dev tot 550 px).
  // Zolang de lezer onderaan staat, zet dit de chat na elke groei terug, nog
  // voor het tekenen; ook als het invoerveld meegroeit. Alleen omhoog scrollen
  // maakt los, en weer onderaan komen hecht weer.
  if (typeof ResizeObserver !== 'function') return;
  let watched = null;
  let stick = false;
  let lastBox = null;
  let lastTop = 0;
  const observer = new ResizeObserver(function () {
    if (!watched) return;
    if (!watched.isConnected || !watched.classList.contains('is-chat')) stopWatching();
    else if (stick) toBottom(watched);
  });
  function stopWatching() {
    observer.disconnect();
    watched = null;
  }
  function watchChat() {
    const thread = document.querySelector('#fd-message-pane .msg-thread.is-chat');
    if (thread === watched) return;
    stopWatching();
    if (!thread) return;
    watched = thread;
    lastBox = scrollBox(thread);
    lastTop = lastBox.scrollTop;
    stick = atBottom(thread, lastBox);
    observer.observe(thread);
  }
  // Na de handlers hierboven, die in dezelfde gebeurtenis de chat openen of sluiten.
  function watchLater() { setTimeout(watchChat, 0); }
  // Ook groei geeft soms een scrollgebeurtenis, en die komt dan vóór de
  // ResizeObserver: daarop afgaan liet de chat juist bij een afbeelding los.
  document.addEventListener('scroll', function () {
    if (!watched) return;
    if (!watched.isConnected || !watched.classList.contains('is-chat')) { stopWatching(); return; }
    const box = scrollBox(watched);
    const top = box.scrollTop;
    const near = atBottom(watched, box);
    if (box === lastBox && top < lastTop - 1) stick = near;
    else if (near) stick = true;
    lastBox = box;
    lastTop = top;
  }, { capture: true, passive: true });
  document.addEventListener('click', function (e) {
    if (e.target.closest?.('#fd-message-pane')) watchLater();
  });
  document.addEventListener('htmx:afterSettle', function (e) {
    if (e.target?.id === 'fd-message-pane') watchLater();
  });
  document.body.addEventListener('pcmsNav', watchLater);
})();
