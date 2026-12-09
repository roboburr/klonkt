/**
 * De Ward PWA (FEP-633c), clientkant — in Shaer-stijl:
 * levende avatarhemel achter frosted-glass masonry-kaarten, zwevende menu-chips
 * linksonder, sleepbare boei/zwaaihand rechtsonder, en glazen zijpanelen/dialogen.
 */
import { SkyRenderer } from '/ward/sky.js';
import { PRESETS, PRESET_NAMES, onSky, loadColor, saveColor, applyColor } from '/ward/theme.js';

const state = JSON.parse(document.getElementById('ward-state').textContent);

// De opgeslagen themakleur meteen toepassen, voor het eerste frame.
applyColor(loadColor());
const $ = (id) => document.getElementById(id);

/**
 * De §4-uitkomst in woorden (zelfde drieslag als in Shaer).
 */
const CHECK_NOTE = {
  malformed: { text: 'Deze guardian heeft zelf guardians. Een noodoproep komt hier niet aan.', cls: 'alarm' },
  unreachable: { text: 'Deze guardian was niet te bereiken, dus niet gecontroleerd.', cls: 'unknown' },
  sound: null,
};

/** Beschikbaarheid in de taal die iedereen zonder handleiding leest. */
const AVAILABILITY = {
  active: { label: 'Beschikbaar', cls: 'ok' },
  away: { label: 'Even weg', cls: 'away' },
  dormant: { label: 'Offline', cls: 'off' },
};

function el(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

/** Zelfde gezicht overal (Shaers NiceThingImageView): foto, of letter op accent. */
function makeAvatar(icon, name) {
  const initial = (String(name || '?').replace(/^@/, '').trim().charAt(0) || '?').toUpperCase();
  const makeFallback = () => el('span', 'avatar-fallback', initial);
  if (!icon) return makeFallback();
  const img = el('img', 'avatar');
  img.src = icon;
  img.alt = '';
  img.loading = 'lazy';
  img.addEventListener('error', () => { img.replaceWith(makeFallback()); }, { once: true });
  return img;
}

let toastTimer = null;
function showToast(msg) {
  const box = $('ward-toast');
  if (!box || !msg) return;
  box.textContent = msg;
  box.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { box.hidden = true; }, 3400);
}

/** Huidige §4-controles voor de badge op de Vangnet-chip. */
let latestChecks = null;
function updateSafetyBadge() {
  const badge = $('safety-badge');
  if (!badge) return;
  const offers = (state.offers || []).length;
  const waiting = (state.waitingFollows || []).filter((w) => w.status !== 'denied').length;
  const alarms = latestChecks
    ? Object.values(latestChecks).filter((v) => v === 'malformed').length
    : 0;
  const total = offers + waiting + alarms;
  badge.hidden = total === 0;
  if (total > 0) badge.textContent = total > 99 ? '99+' : String(total);
}

function shortHandleName(handle) {
  const clean = String(handle || '').replace(/^@/, '');
  return clean.split('@')[0] || clean || '?';
}

function renderGuardians(checks) {
  if (checks !== undefined) latestChecks = checks;
  const list = $('guardian-list');
  list.replaceChildren();
  $('guardians-empty').hidden = state.guardians.length > 0;

  state.guardians.forEach((g) => {
    const li = el('li', 'card');
    const head = el('div', 'row');
    const shortName = shortHandleName(g.handle);
    head.append(makeAvatar(g.icon || null, shortName));

    const meta = el('div', 'guardian-meta');
    meta.append(el('span', 'name', shortName));
    if (g.handle && g.handle !== shortName) {
      meta.append(el('span', 'guardian-handle', g.handle));
    }
    head.append(meta);

    const av = AVAILABILITY[g.availability] || AVAILABILITY.active;
    head.append(el('span', `chip ${av.cls}`, av.label));
    li.append(head);

    // De controle staat WAAR de guardian genoemd wordt, niet in een logboek.
    const note = CHECK_NOTE[checks?.[g.uri]];
    if (note) li.append(el('p', `note ${note.cls}`, note.text));
    list.append(li);
  });
  updateSafetyBadge();
}

function renderOffers() {
  const sec = $('offers');
  const list = $('offer-list');
  list.replaceChildren();
  sec.hidden = !state.offers.length;

  state.offers.forEach((o) => {
    const li = el('li', 'card');
    const who = o['shaer:candidate'] || o.actor || '';
    li.append(el('p', 'name', `${who} wil jouw guardian worden`));
    if (o['shaer:acceptedBy']) {
      li.append(el('p', 'hint', `${o['shaer:acceptedBy'].length} van de partijen zei al ja`));
    }
    list.append(li);
  });
  updateSafetyBadge();
}

function renderWaiting() {
  const sec = $('waiting');
  const list = $('waiting-list');
  list.replaceChildren();
  sec.hidden = !state.waitingFollows.length;

  state.waitingFollows.forEach((w) => {
    const li = el('li', 'card');
    li.append(el('p', 'name', w.handle));
    const denied = w.status === 'denied';
    li.append(el('p', denied ? 'note alarm' : 'hint',
      denied ? 'Je guardians hebben hier nee tegen gezegd.'
             : 'Je guardians moeten hier nog ja tegen zeggen.'));
    list.append(li);
  });
  updateSafetyBadge();
}

/* ── Vangnet-zijpaneel (slide-over van rechts, Shaer-stijl) ───────────── */
function closeSafetyDrawer() {
  const drawer = $('safety-drawer');
  if (!drawer || drawer.hidden) return;
  drawer.hidden = true;
  $('safety-open')?.setAttribute('aria-expanded', 'false');
}

function wireSafetyDrawer() {
  const drawer = $('safety-drawer');
  const openBtn = $('safety-open');
  openBtn.addEventListener('click', () => {
    const next = drawer.hidden;
    drawer.hidden = !next;
    openBtn.setAttribute('aria-expanded', String(next));
  });
  $('safety-close').addEventListener('click', closeSafetyDrawer);
  $('safety-scrim').addEventListener('click', closeSafetyDrawer);
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !drawer.hidden) closeSafetyDrawer();
  });
}

/* ── Geopende kaart in lezerlaag (Shaers PostStackView) ───────────────── */
const readerState = { openItem: null };

function openReader(it) {
  readerState.openItem = it;
  const reader = $('reader');
  const card = $('reader-card');
  const head = $('reader-head');
  const cwBox = $('reader-cw');
  const body = $('reader-body');
  const when = $('reader-when');

  card.dataset.note = it.id || '';
  card.dataset.who = it.authorName || it.author || '';
  head.replaceChildren(
    makeAvatar(it.authorIcon, it.authorName || it.author),
    el('span', 'name', it.authorName || it.author),
  );
  if (it.cw) {
    cwBox.textContent = `⚠️ ${it.cw}`;
    cwBox.hidden = false;
  } else {
    cwBox.hidden = true;
  }
  body.innerHTML = it.bodyHtml || '';
  when.textContent = it.whenText || '';

  reader.hidden = false;
  document.body.classList.add('reader-open');
}

function closeReader() {
  const reader = $('reader');
  if (!reader || reader.hidden) return;
  readerState.openItem = null;
  reader.hidden = true;
  document.body.classList.remove('reader-open');
}

function wireReader() {
  $('reader-close').addEventListener('click', closeReader);
  $('reader-scrim').addEventListener('click', closeReader);
  $('reader-scroll').addEventListener('click', (e) => {
    if (e.target === $('reader-scroll')) closeReader();
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !$('reader').hidden) closeReader();
  });
}

/* ── De HomeBase masonry-feed (frosted-glass kaarten) ─────────────────── */
const feedItemsById = new Map();
let feedCards = [];
let currentColCount = 0;

function columnCountFor(width) {
  if (width < 340) return 1;
  if (width < 680) return 2;
  if (width < 1020) return 3;
  if (width < 1380) return 4;
  return 5;
}

function layoutMasonry(force = false) {
  const box = $('card-list');
  const composeTile = $('compose-open');
  const cols = columnCountFor(box.clientWidth || window.innerWidth);
  if (!force && cols === currentColCount && box.querySelectorAll('.masonry-col').length === cols) {
    return;
  }
  currentColCount = cols;

  // De (+) kaart blijft altijd hetzelfde DOM-element (houdt zijn listener).
  const colEls = Array.from({ length: cols }, () => el('div', 'masonry-col'));
  if (composeTile) colEls[0].append(composeTile);

  // Zelfde verdeling als Shaer (HomeBaseView.cardsIn): (+) telt als tegel 0,
  // dus de nieuwste post staat er rechts naast in kolom 2.
  const offset = composeTile && cols > 1 ? 1 : 0;
  feedCards.forEach((card, i) => {
    colEls[(i + offset) % cols].append(card);
  });

  box.replaceChildren(...colEls);
}

function buildPostCard(it) {
  const card = el('article', 'post');
  card.dataset.note = it.id;              // waar de boei op mikt
  card.dataset.who = it.authorName || it.author || '';

  const head = el('div', 'row');
  head.append(
    makeAvatar(it.authorIcon, it.authorName || it.author),
    el('span', 'name', it.authorName || it.author),
  );
  card.append(head);

  const body = el('div', 'body');
  body.innerHTML = it.bodyHtml || '';     // server-gerenderd en gesaniteerd

  if (it.cw) {
    // Shaers PostCardView: een post met CW begint gesluierd; eerste tik opent hem.
    card.dataset.veiled = '1';
    body.hidden = true;
    const veil = el('div', 'cw-veil');
    veil.append(
      el('span', 'cw-tag', '⚠️ Content warning'),
      el('p', 'cw-summary', it.cw),
      el('span', 'cw-reveal-hint', 'Tik om te tonen'),
    );
    card.append(veil, body);
  } else {
    card.append(body);
  }

  if (it.whenText) card.append(el('span', 'when', it.whenText));

  card.addEventListener('click', (e) => {
    const nsfwVeil = e.target.closest('.nsfw-veil');
    if (nsfwVeil) {
      e.preventDefault();
      e.stopPropagation();
      nsfwVeil.closest('.nsfw-media')?.classList.add('revealed');
      return;
    }
    if (card.dataset.veiled === '1') {
      e.preventDefault();
      card.dataset.veiled = '0';
      card.querySelector('.cw-veil')?.remove();
      body.hidden = false;
      return;
    }
    // Links, knoppen en ingebouwde media-controls blijven zelf werken.
    if (e.target.closest('a, button, audio, video, input, summary')) return;
    openReader(it);
  });

  return card;
}

function renderFeed(items) {
  feedItemsById.clear();
  items.forEach((it) => feedItemsById.set(String(it.id), it));
  $('feed-empty').hidden = items.length > 0;
  feedCards = items.map(buildPostCard);
  layoutMasonry(true);
}

async function loadFeed() {
  try {
    const r = await fetch('/ward/api/feed', { headers: { Accept: 'application/json' } });
    if (!r.ok) return;
    renderFeed((await r.json()).items || []);
  } catch { /* de pagina blijft staan met wat er al is */ }
}

// NSFW-sluier werkt ook in de geopende lezer en in gespreksbubbels.
document.addEventListener('click', (e) => {
  const veil = e.target.closest('#reader .nsfw-veil, #thread .nsfw-veil');
  if (!veil) return;
  e.preventDefault();
  veil.closest('.nsfw-media')?.classList.add('revealed');
});

/**
 * De reddingsboei: sleep hem op een kaart (of op de open kaart in de lezer)
 * en je guardians krijgen die post.
 */
let openHelpDialog = () => {};

function wireBuoy() {
  const buoy = $('buoy');
  const dlg = $('help-dialog');
  let dragging = false, dx = 0, dy = 0, startX = 0, startY = 0, moved = 0;
  let suppressClick = false;

  // elementsFromPoint kijkt DWARS door de versleepte boei heen naar de kaart eronder.
  const cardUnder = (x, y) => {
    for (const node of document.elementsFromPoint(x, y)) {
      if (node === buoy || buoy.contains(node)) continue;
      const hit = node.closest?.('.reader-card, .post');
      if (hit) return hit;
    }
    return null;
  };

  buoy.addEventListener('pointerdown', (e) => {
    dragging = true;
    moved = 0;
    startX = e.clientX;
    startY = e.clientY;
    buoy.setPointerCapture(e.pointerId);
    const r = buoy.getBoundingClientRect();
    dx = e.clientX - r.left;
    dy = e.clientY - r.top;
    buoy.classList.add('dragging');
  });

  buoy.addEventListener('pointermove', (e) => {
    if (!dragging) return;
    moved = Math.max(moved, Math.hypot(e.clientX - startX, e.clientY - startY));
    if (moved < 5) return;
    buoy.style.left = `${e.clientX - dx}px`;
    buoy.style.top = `${e.clientY - dy}px`;
    buoy.style.right = 'auto';
    buoy.style.bottom = 'auto';
    document.querySelectorAll('.post.hover, .reader-card.hover').forEach((n) => n.classList.remove('hover'));
    cardUnder(e.clientX, e.clientY)?.classList.add('hover');
  });

  const drop = (e) => {
    if (!dragging) return;
    dragging = false;
    buoy.classList.remove('dragging');
    const wasDrag = moved >= 8;
    const card = wasDrag ? cardUnder(e.clientX, e.clientY) : null;
    document.querySelectorAll('.post.hover, .reader-card.hover').forEach((n) => n.classList.remove('hover'));
    buoy.style.left = buoy.style.top = '';
    buoy.style.right = buoy.style.bottom = '';
    if (wasDrag) {
      suppressClick = true;
      setTimeout(() => { suppressClick = false; }, 60);
      if (card) {
        const who = card.dataset.who || card.querySelector('.name')?.textContent || '';
        const preview = card.querySelector('.body')?.textContent?.trim().slice(0, 180) || '';
        askHelp(card.dataset.note, who, preview);
      }
    }
  };
  buoy.addEventListener('pointerup', drop);
  buoy.addEventListener('pointercancel', drop);

  // Een tik (zonder slepen) toont de korte uitleg + directe hulpvraag.
  buoy.addEventListener('click', () => {
    if (suppressClick) return;
    askHelp(null, null, '');
  });

  function askHelp(noteId, who, preview) {
    closeSafetyDrawer();
    $('help-title').textContent = who
      ? `Hulp vragen bij het bericht van ${who}?`
      : 'Hulp vragen aan je guardians?';
    dlg.dataset.note = noteId || '';

    const prevBox = $('help-preview');
    const strip = $('help-strip');
    if (noteId && preview) {
      prevBox.textContent = preview;
      prevBox.hidden = false;
      strip.hidden = true;
    } else if (noteId) {
      prevBox.hidden = true;
      strip.hidden = true;
    } else {
      prevBox.hidden = true;
      strip.hidden = false;
    }

    $('help-words').value = '';
    $('help-send').disabled = !state.guardians.length;
    dlg.showModal();
  }
  openHelpDialog = askHelp;

  dlg.addEventListener('close', async () => {
    if (dlg.returnValue !== 'send') return;
    const body = { note: dlg.dataset.note || undefined, words: $('help-words').value };
    const hint = $('help-hint');
    try {
      const r = await fetch('/ward/api/help', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      });
      const out = await r.json().catch(() => ({}));
      const msg = r.ok ? state.strings.helpSent
        : (out.error === 'no_guardians' ? 'Je hebt nog geen guardians om te vragen.' : 'Dat lukte niet; probeer het nog eens.');
      hint.textContent = msg;
      showToast(msg);
    } catch {
      const msg = 'Dat lukte niet; probeer het nog eens.';
      hint.textContent = msg;
      showToast(msg);
    }
  });
}

/**
 * De hemel en de kaarten zijn één scherm met twee standen (Shaer HomeBase).
 */
function wireSky() {
  const canvas = $('sky');
  const btn = $('mode');
  const modeLabel = $('mode-label');
  const feedSec = $('feed');
  const skyEmpty = $('sky-empty');
  let convs = [];
  let convsLoaded = false;

  const sky = new SkyRenderer(canvas, (i) => {
    const c = convs[i];
    if (c) openThread(c);
  }, () => openFriendsPicker());

  /* ── De (+): de deur naar iemand nieuw ───────────────────────────────── */
  const friendsDlg = $('friends-dialog');
  async function openFriendsPicker() {
    const list = $('friends-list');
    list.replaceChildren();
    friendsDlg.showModal();
    try {
      const r = await fetch('/ward/api/friends', { headers: { Accept: 'application/json' } });
      const items = r.ok ? (await r.json()).items || [] : [];
      $('friends-empty').hidden = items.length > 0;
      items.forEach((f) => {
        const li = el('li', 'card friend');
        const row = el('button', 'row');
        row.type = 'button';
        row.append(makeAvatar(f.icon, f.name));
        const kolom = el('span', 'wie');
        kolom.append(el('span', 'name', f.name), el('span', 'hint', f.handle));
        row.append(kolom);
        row.addEventListener('click', () => {
          friendsDlg.close();
          openThread({ uri: f.uri, name: f.name, icon: f.icon });
        });
        li.append(row);
        list.append(li);
      });
    } catch { /* de kiezer blijft leeg staan; annuleren kan altijd */ }
  }
  $('friends-cancel').addEventListener('click', () => friendsDlg.close());

  /* ── Het gesprek: een overlay OVER de levende hemel (MessagesView) ───── */
  const thread = $('thread');
  const list = $('thread-list');
  let openWith = null;
  let pollTimer = null;

  async function loadThread(forceBottom = false) {
    if (!openWith) return;
    const nearBottom = forceBottom || (list.scrollHeight - list.scrollTop - list.clientHeight < 120);
    try {
      const r = await fetch(`/ward/api/thread?with=${encodeURIComponent(openWith.uri)}`, { headers: { Accept: 'application/json' } });
      if (!r.ok) return;
      const { items } = await r.json();
      list.replaceChildren();
      [...items].reverse().forEach((m) => {
        const b = el('div', `bubble ${m.dir}${m.wave ? ' wave' : ''}`);
        const body = el('div', 'body');
        body.innerHTML = m.bodyHtml || '';
        // Een link in een bericht opent in een eigen tabblad. Zonder dat
        // navigeert de PWA zelf weg, naar een pagina buiten zijn scope, en is
        // het gesprek kwijt als je terugkomt.
        body.querySelectorAll('a[href]').forEach((a) => {
          a.target = '_blank';
          a.rel = 'noopener noreferrer';
        });
        b.append(body, el('span', 'when', m.whenText || ''));
        list.append(b);
      });
      if (nearBottom) list.scrollTop = list.scrollHeight;
    } catch { /* volgende poll probeert opnieuw */ }
  }

  function openThread(c) {
    openWith = c;
    $('thread-name').textContent = c.name;
    $('thread-avatar').replaceChildren(makeAvatar(c.icon, c.name));
    thread.hidden = false;
    document.body.classList.add('thread-open');
    loadThread(true);
    clearInterval(pollTimer);
    pollTimer = setInterval(() => loadThread(false), 8000);
  }

  function closeThread() {
    openWith = null;
    thread.hidden = true;
    document.body.classList.remove('thread-open');
    clearInterval(pollTimer);
  }
  $('thread-close').addEventListener('click', closeThread);
  // Tik naast de bubbels: terug de hemel in (Shaers MessagesView.beside()).
  list.addEventListener('click', (e) => {
    if (e.target === list) closeThread();
  });
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && openWith) closeThread(); });

  $('thread-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const input = $('thread-text');
    const submitBtn = e.currentTarget.querySelector('button[type="submit"]');
    const text = input.value.trim();
    if (!text || !openWith) return;
    input.value = '';
    if (submitBtn) submitBtn.disabled = true;
    const ok = await sendMessage(openWith.uri, text, false);
    if (submitBtn) submitBtn.disabled = false;
    if (!ok) {
      if (!input.value) input.value = text;
      showToast('Bericht versturen lukte niet.');
      return;
    }
    await loadThread(true);
    refreshConversations();
  });

  async function sendMessage(to, text, wave) {
    try {
      const r = await fetch('/ward/api/message', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ to, text, wave }),
      });
      return r.ok;
    } catch { return false; }
  }

  /* ── De zwaai-hand (§5) met live gezicht-halo in de hemel ────────────── */
  const hand = $('hand');
  const waveDlg = $('wave-dialog');
  let waveTarget = null;

  (() => {
    let dragging = false, dx = 0, dy = 0, startX = 0, startY = 0, moved = 0;
    let suppressClick = false;
    hand.addEventListener('pointerdown', (e) => {
      dragging = true;
      moved = 0;
      startX = e.clientX;
      startY = e.clientY;
      hand.setPointerCapture(e.pointerId);
      const r = hand.getBoundingClientRect();
      dx = e.clientX - r.left; dy = e.clientY - r.top;
      hand.classList.add('dragging');
    });
    hand.addEventListener('pointermove', (e) => {
      if (!dragging) return;
      moved = Math.max(moved, Math.hypot(e.clientX - startX, e.clientY - startY));
      if (moved < 5) return;
      hand.style.left = `${e.clientX - dx}px`;
      hand.style.top = `${e.clientY - dy}px`;
      hand.style.right = 'auto'; hand.style.bottom = 'auto';
      const r = canvas.getBoundingClientRect();
      sky.setHover(sky.pick(e.clientX - r.left, e.clientY - r.top));
    });
    const drop = (e) => {
      if (!dragging) return;
      dragging = false;
      hand.classList.remove('dragging');
      hand.style.left = hand.style.top = '';
      hand.style.right = hand.style.bottom = '';
      sky.setHover(null);
      const wasDrag = moved >= 8;
      if (wasDrag) {
        suppressClick = true;
        setTimeout(() => { suppressClick = false; }, 60);
        const r = canvas.getBoundingClientRect();
        const hit = sky.pick(e.clientX - r.left, e.clientY - r.top);
        if (hit != null && convs[hit]) {
          waveTarget = convs[hit];
          $('wave-avatar').replaceChildren(makeAvatar(waveTarget.icon, waveTarget.name));
          $('wave-title').textContent = state.strings.waveTo.replace('{who}', waveTarget.name);
          waveDlg.showModal();
        }
      }
    };
    hand.addEventListener('pointerup', drop);
    hand.addEventListener('pointercancel', drop);
    hand.addEventListener('click', () => {
      if (suppressClick) return;
      showToast(state.strings.handHint);
    });
  })();

  waveDlg.addEventListener('click', async (e) => {
    const b = e.target.closest('button');
    if (!b) return;
    waveDlg.close();
    if (b.id === 'wave-cancel' || !waveTarget) return;
    const isWave = b.dataset.wave === '1';
    const text = isWave ? '👋' : b.dataset.text;
    if (await sendMessage(waveTarget.uri, text, isWave)) {
      openThread(waveTarget);
      refreshConversations();
    } else {
      showToast('Bericht versturen lukte niet.');
    }
  });

  let messagesMode = false;
  function updateSkyEmpty() {
    skyEmpty.hidden = !(messagesMode && convsLoaded && convs.length === 0);
  }

  async function refreshConversations() {
    try {
      const r = await fetch('/ward/api/conversations', { headers: { Accept: 'application/json' } });
      if (!r.ok) return;
      convs = (await r.json()).items || [];
      convsLoaded = true;
      await sky.setFaces(convs.map((c) => ({ name: c.name, icon: c.icon, ageMs: c.ageMs })));
      updateSkyEmpty();
    } catch { /* zonder hemel blijft het scherm gewoon werken */ }
  }

  const setMode = (on) => {
    messagesMode = on;
    sky.interactive = on;
    canvas.setAttribute('aria-hidden', String(!on));
    canvas.style.touchAction = on ? 'none' : '';
    canvas.style.pointerEvents = on ? 'auto' : 'none';
    if (!on) canvas.style.cursor = '';
    document.body.classList.toggle('messages-mode', on);
    $('buoy').hidden = on;
    hand.hidden = !on;
    if (on) {
      closeReader();
      sky.resize();
    } else {
      closeThread();
    }
    modeLabel.textContent = on ? state.strings.toCards : state.strings.toSky;
    btn.setAttribute('aria-pressed', String(on));
    feedSec.setAttribute('aria-hidden', String(on));
    if ('inert' in feedSec) feedSec.inert = on;
    updateSkyEmpty();
  };

  btn.addEventListener('click', () => setMode(!messagesMode));

  // Toetsenbord-zoom in de hemel (+ / - / 0), zolang er geen gesprek of dialoog open staat.
  document.addEventListener('keydown', (e) => {
    if (!messagesMode || openWith) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const tag = e.target?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || document.querySelector('dialog[open]')) return;
    if (e.key === '+' || e.key === '=') { e.preventDefault(); sky.zoomBy(1.2); }
    else if (e.key === '-') { e.preventDefault(); sky.zoomBy(1 / 1.2); }
    else if (e.key === '0') { e.preventDefault(); sky.fitView(); }
  });

  // De ondergrond is ook een deur (Shaer HomeBaseView): tik op lege grond naast
  // de kaarten laat de kaarten wegzakken en opent de hemel.
  $('app').addEventListener('click', (e) => {
    if (messagesMode) return;
    if (e.target.closest('.post, .new-post-card, .empty-card, button, a')) return;
    setMode(true);
  });

  setMode(false);
  sky.start();
  refreshConversations();

  window.addEventListener('ward-accent', () => sky.reskin());
}

/**
 * De composer: schrijven met foto, geluid of video.
 */
function wireComposer() {
  const dlg = $('compose-dialog');
  const openBtn = $('compose-open');
  const text = $('compose-text');
  const mediaBox = $('compose-media');
  const status = $('compose-status');
  const sendBtn = $('compose-send');
  let media = [];
  let uploading = false;

  function reset() {
    text.value = '';
    media = [];
    mediaBox.replaceChildren();
    status.textContent = '';
    updateSend();
  }
  function updateSend() {
    sendBtn.disabled = (!text.value.trim() && !media.length) || uploading;
  }
  function renderMedia() {
    mediaBox.replaceChildren();
    media.forEach((m, i) => {
      const chip = el('div', 'media-chip');
      if (m.mediaType.startsWith('image/')) {
        const img = el('img'); img.src = m.url; img.alt = m.name || ''; chip.append(img);
      } else {
        chip.append(el('span', 'kind', m.mediaType.startsWith('audio/') ? '🎤' : '🎬'));
        chip.append(el('span', 'name', m.name || ''));
      }
      const x = el('button', 'drop', '✕'); x.type = 'button';
      x.addEventListener('click', () => { media.splice(i, 1); renderMedia(); updateSend(); });
      chip.append(x);
      mediaBox.append(chip);
    });
  }

  async function upload(file) {
    if (media.length >= 4) return;
    if (file.size > 32 * 1024 * 1024) { status.textContent = state.strings.tooBig; return; }
    uploading = true; status.textContent = state.strings.uploading; updateSend();
    try {
      const fd = new FormData();
      fd.append('file', file);
      const r = await fetch('/ward/api/upload', { method: 'POST', body: fd });
      if (r.ok) { media.push(await r.json()); renderMedia(); status.textContent = ''; }
      else status.textContent = (await r.json().catch(() => ({}))).error === 'media_type'
        ? 'Dat bestandstype kan niet.' : 'Uploaden lukte niet.';
    } catch { status.textContent = 'Uploaden lukte niet.'; }
    uploading = false; updateSend();
  }

  openBtn.addEventListener('click', () => { reset(); dlg.showModal(); });
  $('compose-cancel').addEventListener('click', () => dlg.close());
  text.addEventListener('input', updateSend);

  dlg.querySelectorAll('input[type=file]').forEach((inp) => {
    inp.addEventListener('change', () => {
      if (inp.files[0]) upload(inp.files[0]);
      inp.value = '';
    });
  });

  sendBtn.addEventListener('click', async () => {
    if (sendBtn.disabled) return;
    sendBtn.disabled = true;
    try {
      const r = await fetch('/ward/api/post', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          text: text.value,
          media,
          visibility: $('compose-vis').value,
        }),
      });
      if (r.ok) {
        dlg.close();
        showToast(state.strings.posted);
        loadFeed();
      } else {
        const err = (await r.json().catch(() => ({}))).error;
        status.textContent = err === 'gated_compose'
          ? 'Je guardians hebben zelf posten nog dicht staan.'
          : 'Plaatsen lukte niet.';
      }
    } catch { status.textContent = 'Plaatsen lukte niet.'; }
    updateSend();
  });
}

/**
 * De themakiezer (Shaers SkyColourPicker): acht kleuren met directe live preview.
 */
function wireTheme() {
  const dlg = $('theme-dialog');
  const row = $('theme-swatches');
  const current = loadColor();
  row.replaceChildren();

  PRESETS.forEach((rgb, idx) => {
    const label = PRESET_NAMES[idx] || rgb.toString(16);
    const item = el('button', 'swatch-item');
    item.type = 'button';
    item.setAttribute('aria-label', label);

    const circle = el('span', 'swatch-circle');
    circle.style.background = '#' + rgb.toString(16).padStart(6, '0');
    circle.style.color = onSky(rgb);
    if (rgb === current) {
      item.classList.add('chosen');
      circle.textContent = '✓';
    }

    item.append(circle, el('span', 'swatch-name', label));
    item.addEventListener('click', () => {
      saveColor(rgb);
      row.querySelectorAll('.swatch-item').forEach((s) => {
        s.classList.remove('chosen');
        const c = s.querySelector('.swatch-circle');
        if (c) c.textContent = '';
      });
      item.classList.add('chosen');
      circle.textContent = '✓';
      window.dispatchEvent(new CustomEvent('ward-accent'));
    });
    row.append(item);
  });

  $('theme-open').addEventListener('click', () => dlg.showModal());
  $('theme-close').addEventListener('click', () => dlg.close());
}

/**
 * De mini-speler (Shaers MiniPlayerView): donkere glazen capsule die blijft
 * spelen tijdens scrollen en wisselen naar de hemel.
 */
function wireMiniPlayer() {
  const bar = $('mini-player');
  const audio = $('mini-audio');
  const title = $('mini-title');
  const toggle = $('mini-toggle');
  const progress = $('mini-progress');

  document.addEventListener('play', (e) => {
    const t = e.target;
    if (!(t instanceof HTMLAudioElement) || t === audio) return;
    e.preventDefault();
    t.pause();
    const host = t.closest('.reader-card, .post, .bubble');
    title.textContent = host?.querySelector('.name')?.textContent || $('reader-head')?.querySelector('.name')?.textContent || 'Audio';
    const src = t.currentSrc || t.src;
    if (src && audio.src !== new URL(src, location.href).href) {
      audio.src = src;
      progress.style.width = '0%';
    }
    audio.play().catch(() => {});
    bar.hidden = false;
  }, true);

  toggle.addEventListener('click', () => { audio.paused ? audio.play().catch(() => {}) : audio.pause(); });
  audio.addEventListener('play', () => { bar.classList.add('playing'); });
  audio.addEventListener('pause', () => { bar.classList.remove('playing'); });
  audio.addEventListener('timeupdate', () => {
    if (audio.duration && Number.isFinite(audio.duration)) {
      progress.style.width = `${Math.min(100, (audio.currentTime / audio.duration) * 100)}%`;
    }
  });
  audio.addEventListener('ended', () => {
    bar.classList.remove('playing');
    progress.style.width = '0%';
    bar.hidden = true;
  });
  $('mini-close').addEventListener('click', () => {
    audio.pause();
    bar.classList.remove('playing');
    bar.hidden = true;
  });
}

/** De §4-controle kost per guardian een remote fetch, dus hij komt ná het tekenen. */
async function loadChecks() {
  if (!state.guardians.length) return;
  try {
    const r = await fetch('/ward/api/guardian-checks', { headers: { Accept: 'application/json' } });
    if (!r.ok) return;
    const { checks } = await r.json();
    renderGuardians(checks);
  } catch { /* stilte is hier juist: dan blijft de lijst zonder oordeel staan */ }
}

function wireHelp() {
  const btn = $('help-btn');
  const hint = $('help-hint');
  if (!state.guardians.length) {
    btn.disabled = true;
    hint.textContent = 'Je hebt nog geen guardians om te vragen.';
    return;
  }
  hint.textContent = `Gaat naar ${state.guardians.length} guardian(s).`;
  btn.addEventListener('click', () => openHelpDialog(null, null, ''));
}

// Buiten een glazen dialoog tikken sluit hem (zoals Shaers scrim); bij de
// composer alleen als het tekstveld nog leeg is zodat niets per ongeluk wegvalt.
['theme-dialog', 'wave-dialog', 'friends-dialog', 'help-dialog', 'compose-dialog'].forEach((id) => {
  const d = $(id);
  if (!d) return;
  d.addEventListener('click', (e) => {
    if (e.target !== d) return;
    if (id === 'compose-dialog' && $('compose-text')?.value.trim()) return;
    d.close();
  });
});

// Reageer op schermbreedte-veranderingen zonder de feed opnieuw op te halen.
if (typeof ResizeObserver !== 'undefined') {
  new ResizeObserver(() => layoutMasonry(false)).observe($('card-list'));
} else {
  window.addEventListener('resize', () => layoutMasonry(false));
}

// Eerste indeling (zet de (+) kaart meteen op plek 0).
layoutMasonry(true);
renderGuardians(null);
wireSafetyDrawer();
wireReader();
wireBuoy();
wireSky();
wireComposer();
wireTheme();
wireMiniPlayer();
loadFeed();
renderOffers();
renderWaiting();
wireHelp();
loadChecks();
