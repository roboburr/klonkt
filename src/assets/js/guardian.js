/* Klonkt Guardian Dashboard client (FEP-633c) — Material Design 3
   Multi-ward desktop & mobile workspace: overview across everyone in your care,
   per-person tabs (requests, categorized access switches, read-only feed,
   co-guardians & history), light/dark theme toggle, and ETag long-polling.
   No framework, no inline scripts (CSP), no window.confirm. */
(function () {
  'use strict';

  function fatal(msg) {
    try {
      var b = document.getElementById('g-fatal') || document.createElement('div');
      b.id = 'g-fatal';
      b.className = 'md-feedback err';
      b.style.cssText = 'display:block;margin:16px;padding:12px 16px;border-radius:12px';
      b.textContent = 'Guardian: ' + msg;
      var root = document.getElementById('main-workspace') || document.body;
      if (!b.parentNode && root) root.insertBefore(b, root.firstChild);
    } catch (e) { /* last resort */ }
    try { console.error('[guardian]', msg); } catch (e) { /* no console */ }
  }

  try {
    var S = JSON.parse(document.getElementById('guardian-state').textContent || '{}');
    var T = S.strings || {};

    // UI navigation state preserved across background refreshes / long-polls
    var selectedWardUri = null;      // null = Overview, otherwise ward.other_uri
    var activeTab = 'access';        // 'action' | 'access' | 'feed' | 'team'
    var userPickedTab = false;       // keep chosen tab when switching between people
    var openGateConfirm = {};        // wardUri + '|' + feature -> boolean
    var openHelpConfirm = {};        // object_uri -> boolean
    var releaseStateByWard = {};     // wardUri -> null | { loading, check, error }
    var remoteGuardsCache = {};      // wardUri -> { loading, guardians, failed }
    var FEED = [], FOLLOWS = [], EVENTS = [];

    // ── DOM & Formatting Helpers ──────────────────────────────────────────
    function el(tag, cls, text) {
      var n = document.createElement(tag);
      if (cls) n.className = cls;
      if (text != null) n.textContent = text;
      return n;
    }

    function show(id, on) {
      var n = document.getElementById(id);
      if (n) n.hidden = !on;
    }

    function handleOf(uri, cached) {
      if (cached && cached.charAt(0) === '@') return cached;
      try {
        var u = new URL(uri);
        return '@' + u.pathname.split('/').filter(Boolean).pop() + '@' + u.host;
      } catch (e) {
        return String(uri || '');
      }
    }

    function shortNameFromHandle(handle) {
      var clean = String(handle || '').replace(/^@/, '').split('@')[0] || '';
      if (!clean) return String(handle || '?');
      return clean.charAt(0).toUpperCase() + clean.slice(1);
    }

    function findWard(uri) {
      var wards = S.wards || [];
      for (var i = 0; i < wards.length; i++) {
        if (wards[i].other_uri === uri) return wards[i];
      }
      return null;
    }

    function wardDisplayName(w) {
      if (!w) return '';
      if (w.display_name) return w.display_name;
      for (var i = 0; i < FEED.length; i++) {
        if (FEED[i].authorUri === w.other_uri && FEED[i].authorName) return FEED[i].authorName;
      }
      var help = S.help || [];
      for (var j = 0; j < help.length; j++) {
        if (help[j].actor_uri === w.other_uri && help[j].actor_name) return help[j].actor_name;
      }
      return shortNameFromHandle(handleOf(w.other_uri, w.other_handle));
    }

    function wardAvatarUrl(w) {
      if (!w) return null;
      if (w.avatar_url) return w.avatar_url;
      for (var i = 0; i < FEED.length; i++) {
        if (FEED[i].authorUri === w.other_uri && FEED[i].authorIcon) return FEED[i].authorIcon;
      }
      var help = S.help || [];
      for (var j = 0; j < help.length; j++) {
        if (help[j].actor_uri === w.other_uri && help[j].actor_icon) return help[j].actor_icon;
      }
      return null;
    }

    function wardNameByUri(uri) {
      var w = findWard(uri);
      return w ? wardDisplayName(w) : shortNameFromHandle(handleOf(uri));
    }

    function avatarToneIndex(key) {
      var s = String(key || '');
      var h = 0;
      for (var i = 0; i < s.length; i++) h = ((h << 5) - h + s.charCodeAt(i)) | 0;
      return Math.abs(h) % 5;
    }

    function avatarEl(uri, name, iconUrl, sizeCls) {
      var tone = 'md-av-' + avatarToneIndex(uri || name);
      var box = el('span', 'md-avatar ' + tone + (sizeCls ? ' ' + sizeCls : ''));
      var initial = String(name || handleOf(uri) || '?').replace(/^@/, '').trim().charAt(0).toUpperCase() || '?';
      if (iconUrl) {
        var img = document.createElement('img');
        img.src = iconUrl;
        img.alt = '';
        img.loading = 'lazy';
        img.addEventListener('error', function () {
          box.textContent = initial;
        });
        box.appendChild(img);
      } else {
        box.textContent = initial;
      }
      return box;
    }

    function when(item, raw) {
      if (item && item.when_text) return item.when_text;
      return String(raw || '').slice(0, 16).replace('T', ' ');
    }

    function ago(ms) {
      var u = Math.floor(ms / 3600000);
      if (u < 1) return T.help_just_now || 'just now';
      if (u < 24) return (T.help_hours || '{n}h ago').replace('{n}', u);
      return (T.help_days || '{n}d ago').replace('{n}', Math.floor(u / 24));
    }

    function gateKey(feature) {
      return String(feature || '').replace('shaer:', '');
    }

    function gateLabel(feature) {
      var k = gateKey(feature);
      return T['gate_' + k] || k;
    }

    function gateDesc(feature) {
      var k = gateKey(feature);
      return T['desc_' + k] || '';
    }

    function warnText(consequence) {
      if (consequence === 'irreversible') return T.warn_irreversible || '';
      if (consequence === 'unknown') return T.warn_unknown || '';
      return T.warn_reversible || '';
    }

    function helpOpen(h) {
      return !h || !h.state || (h.state.open && !h.state.formerWard);
    }

    // ── Theme (Light / Dark + System preference) ──────────────────────────
    var THEME_KEY = 'klonkt-guardian-theme';

    function currentEffectiveTheme() {
      var explicit = document.documentElement.getAttribute('data-theme');
      if (explicit === 'dark' || explicit === 'light') return explicit;
      return (window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches) ? 'dark' : 'light';
    }

    function applyTheme(mode) {
      var meta = document.getElementById('theme-color-meta');
      if (mode === 'dark' || mode === 'light') {
        document.documentElement.setAttribute('data-theme', mode);
      } else {
        document.documentElement.removeAttribute('data-theme');
      }
      var eff = currentEffectiveTheme();
      if (meta) meta.setAttribute('content', eff === 'dark' ? '#151210' : '#faf7f4');
    }

    (function initTheme() {
      var saved = null;
      try { saved = localStorage.getItem(THEME_KEY); } catch (e) { /* storage disabled */ }
      if (saved === 'dark' || saved === 'light') applyTheme(saved);
      else applyTheme(null);
    })();

    var themeBtn = document.getElementById('theme-toggle');
    if (themeBtn) {
      themeBtn.addEventListener('click', function () {
        var next = currentEffectiveTheme() === 'dark' ? 'light' : 'dark';
        try { localStorage.setItem(THEME_KEY, next); } catch (e) { /* ignore */ }
        applyTheme(next);
      });
    }

    // ── Mobile Navigation Drawer Controls ─────────────────────────────────
    var navDrawer = document.getElementById('nav-drawer');
    var navOpenBtn = document.getElementById('nav-open-btn');
    var navCloseBtn = document.getElementById('nav-close-btn');
    var drawerScrim = document.getElementById('drawer-scrim');

    function setDrawerOpen(open) {
      if (!navDrawer) return;
      navDrawer.classList.toggle('is-open', !!open);
      if (drawerScrim) drawerScrim.hidden = !open;
      if (navOpenBtn) navOpenBtn.setAttribute('aria-expanded', open ? 'true' : 'false');
    }

    if (navOpenBtn) navOpenBtn.addEventListener('click', function () { setDrawerOpen(true); });
    if (navCloseBtn) navCloseBtn.addEventListener('click', function () { setDrawerOpen(false); });
    if (drawerScrim) drawerScrim.addEventListener('click', function () { setDrawerOpen(false); });

    // ── Navigation Actions ────────────────────────────────────────────────
    function selectOverview(scrollToId) {
      selectedWardUri = null;
      setDrawerOpen(false);
      renderAll();
      if (scrollToId) {
        var target = document.getElementById(scrollToId);
        if (target && target.scrollIntoView) target.scrollIntoView({ behavior: 'smooth', block: 'start' });
      } else {
        window.scrollTo(0, 0);
      }
    }

    function selectWard(uri, preferredTab) {
      var w = findWard(uri);
      if (!w) { selectOverview(); return; }
      selectedWardUri = uri;
      if (preferredTab) {
        activeTab = preferredTab;
        userPickedTab = true;
      } else if (!userPickedTab) {
        var counts = wardCounts(w);
        activeTab = (counts.help > 0 || counts.follows > 0 || counts.asked > 0) ? 'action' : 'access';
      }
      setDrawerOpen(false);
      renderAll();
      window.scrollTo(0, 0);
    }

    var brandHomeBtn = document.getElementById('brand-home-btn');
    if (brandHomeBtn) brandHomeBtn.addEventListener('click', function () { selectOverview(); });

    var navOverviewBtn = document.getElementById('nav-overview-btn');
    if (navOverviewBtn) navOverviewBtn.addEventListener('click', function () { selectOverview(); });

    var navConnectBtn = document.getElementById('nav-connect-btn');
    if (navConnectBtn) {
      navConnectBtn.addEventListener('click', function () {
        selectOverview('adopt-section');
        var inp = document.getElementById('adopt-handle');
        if (inp) setTimeout(function () { inp.focus(); }, 120);
      });
    }

    var navPrefsBtn = document.getElementById('nav-prefs-btn');
    if (navPrefsBtn) navPrefsBtn.addEventListener('click', function () { selectOverview('prefs-card'); });

    // ── Counts & Aggregations ─────────────────────────────────────────────
    function wardCounts(w) {
      var uri = w.other_uri;
      var help = (S.help || []).filter(function (h) { return h.actor_uri === uri && helpOpen(h); }).length;
      var follows = FOLLOWS.filter(function (f) { return f.wardUri === uri; }).length;
      var gates = w.gates || [];
      var availGates = gates.filter(function (g) { return g.available && !g.fixed; });
      var onGates = availGates.filter(function (g) { return g.value === true; });
      var asked = gates.filter(function (g) { return !!g.requested; }).length;
      var openProps = gates.filter(function (g) { return g.proposal && g.proposal.status === 'open'; }).length;
      return {
        help: help,
        follows: follows,
        asked: asked,
        openProps: openProps,
        onCount: onGates.length,
        totalGates: availGates.length,
        onNames: onGates.map(function (g) { return gateLabel(g.feature); })
      };
    }

    function totalPendingDecisions() {
      var offers = (S.offers || []).filter(function (o) { return !(o.object && o.object.type === 'shaer:Lapse'); });
      var lapses = (S.lapses || []).filter(function (l) { return l['shaer:outcome'] === 'open'; });
      var gated = S.gatedReviews || [];
      return offers.length + lapses.length + gated.length + FOLLOWS.length;
    }

    // ── 1. Help Request Cards ─────────────────────────────────────────────
    var HELP_TOP = 5;

    function markHelp(h, kind, btn) {
      if (btn) btn.disabled = true;
      delete openHelpConfirm[h.object_uri];
      fetch('/guardian/api/help/' + kind, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ note: h.object_uri, ward: h.actor_uri, site: S.site })
      }).then(refresh).catch(function () { if (btn) btn.disabled = false; });
    }

    function helpState(h) {
      var st = h.state || { open: true, pickedUpBy: [], handled: null, oldestPickupAt: null };
      var box = el('div', 'md-help-state');

      if (st.formerWard) {
        box.appendChild(el('div', 'md-help-age', T.help_former_ward || ''));
        return box;
      }

      if (st.handled) {
        var wie = st.handled.handle || handleOf(st.handled.uri);
        box.appendChild(el('div', 'md-help-done', (T.help_handled_by || 'Handled by {who}').replace('{who}', wie)));
        box.appendChild(el('p', 'md-sec-sub', T.help_handled_note || ''));
        return box;
      }

      (st.pickedUpBy || []).forEach(function (p) {
        var line = (T.help_picked_by || '{who} is looking into this').replace('{who}', p.handle || handleOf(p.uri));
        box.appendChild(el('div', 'md-help-pick', line));
      });

      var oud = st.oldestPickupAt ? (Date.now() - Date.parse(st.oldestPickupAt)) : null;
      if (oud != null && !isNaN(oud) && oud > 3600000) {
        box.appendChild(el('div', 'md-help-age', ago(oud)));
      }

      var row = el('div', 'md-btn-row');
      var mij = (st.pickedUpBy || []).some(function (p) { return p.uri === S.me; });
      if (!mij) {
        var pick = el('button', 'md-btn md-btn-filled md-btn-sm', T.help_pick || 'I am on it');
        pick.type = 'button';
        pick.addEventListener('click', function () { markHelp(h, 'pickup', pick); });
        row.appendChild(pick);
      }

      var done = el('button', 'md-btn md-btn-outlined md-btn-sm', T.help_close || 'Mark handled');
      done.type = 'button';
      done.hidden = !!openHelpConfirm[h.object_uri];
      row.appendChild(done);
      box.appendChild(row);

      function renderCloseAsk() {
        var existing = box.querySelector('.md-inline-confirm');
        if (existing) existing.remove();
        if (!openHelpConfirm[h.object_uri]) {
          done.hidden = false;
          return;
        }
        done.hidden = true;
        var ask = el('div', 'md-inline-confirm');
        ask.appendChild(el('p', null, T.help_close_ask || ''));
        var actions = el('div', 'md-btn-row');
        var ja = el('button', 'md-btn md-btn-filled md-btn-sm', T.help_close_yes || 'Yes, handled');
        ja.type = 'button';
        ja.addEventListener('click', function () { markHelp(h, 'handled', ja); });
        var nee = el('button', 'md-btn md-btn-text md-btn-sm', T.release_no || 'Cancel');
        nee.type = 'button';
        nee.addEventListener('click', function () {
          delete openHelpConfirm[h.object_uri];
          renderCloseAsk();
        });
        actions.appendChild(ja);
        actions.appendChild(nee);
        ask.appendChild(actions);
        box.appendChild(ask);
      }

      done.addEventListener('click', function () {
        openHelpConfirm[h.object_uri] = true;
        renderCloseAsk();
      });

      if (openHelpConfirm[h.object_uri]) renderCloseAsk();
      return box;
    }

    function helpCard(h) {
      var card = el('div', 'md-item-card is-help');
      var head = el('div', 'md-item-head');
      var whoWrap = el('div', 'md-item-who');
      var w = findWard(h.actor_uri);
      whoWrap.appendChild(avatarEl(h.actor_uri, w ? wardDisplayName(w) : h.actor_name, h.actor_icon || (w && wardAvatarUrl(w))));
      var whoName = el('span');
      if (h.name_html) whoName.innerHTML = h.name_html;
      else whoName.textContent = (w && wardDisplayName(w)) || h.actor_name || handleOf(h.actor_uri, h.actor_handle);
      whoWrap.appendChild(whoName);
      head.appendChild(whoWrap);
      head.appendChild(el('span', 'md-item-when', when(h, h.published || h.created_at)));
      card.appendChild(head);

      var body = el('div', 'g-note');
      body.innerHTML = h.body_html || h.content || '';
      card.appendChild(body);

      if (h.note_url) {
        var a = el('a', 'md-item-link', T.open || 'open');
        a.href = h.note_url;
        a.target = '_blank';
        a.rel = 'noopener';
        card.appendChild(a);
      }
      card.appendChild(helpState(h));
      return card;
    }

    // ── 2. Offers, Lapses, Gated Proposals & Follow Cards ─────────────────
    function answerOffer(offerId, decision, btn) {
      if (btn) btn.disabled = true;
      fetch('/guardian/offer', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ offer: offerId, answer: decision, site: S.site })
      }).then(refresh);
    }

    function offerCard(o) {
      var card = el('div', 'md-item-card');
      var head = el('div', 'md-item-head');
      var subject = o['shaer:iAmCandidate']
        ? handleOf(o['shaer:ward'], o['shaer:wardHandle'])
        : handleOf(o['shaer:candidate'], o['shaer:candidateHandle']);
      var whoWrap = el('div', 'md-item-who');
      whoWrap.appendChild(avatarEl(subject, subject, null));
      whoWrap.appendChild(el('span', null, subject));
      head.appendChild(whoWrap);

      var actions = el('div', 'md-btn-row');
      if (o['shaer:iAmCandidate']) {
        actions.appendChild(el('span', 'md-chip is-wait', T.pending || 'pending'));
        var rt = el('button', 'md-btn md-btn-outlined md-btn-sm', T.retract || 'Retract');
        rt.type = 'button';
        rt.addEventListener('click', function () { answerOffer(o.id, 'reject', rt); });
        actions.appendChild(rt);
      } else if (o['shaer:needsMyAccept']) {
        actions.appendChild(el('span', 'md-chip is-asked', T.coguard || 'co-guardian'));
        var ac = el('button', 'md-btn md-btn-filled md-btn-sm', T.accept || 'Accept');
        ac.type = 'button';
        ac.addEventListener('click', function () { answerOffer(o.id, 'accept', ac); });
        var rj = el('button', 'md-btn md-btn-outlined md-btn-sm', T.reject || 'Reject');
        rj.type = 'button';
        rj.addEventListener('click', function () { answerOffer(o.id, 'reject', rj); });
        actions.appendChild(ac);
        actions.appendChild(rj);
      } else {
        actions.appendChild(el('span', 'md-chip is-wait', T.awaiting_others || 'waiting'));
      }
      head.appendChild(actions);
      card.appendChild(head);
      return card;
    }

    function lapseCard(l) {
      var card = el('div', 'md-item-card is-proposal');
      card.appendChild(el('div', 'md-item-who',
        (T.lapse_line || '{who} has stopped answering as a guardian of {ward}.')
          .replace('{who}', handleOf(l.object.object))
          .replace('{ward}', wardNameByUri(l.object['shaer:ward']))));
      card.appendChild(el('div', 'md-sec-sub',
        (T.lapse_tally || '{n} of {need} agreed; closes {date}.')
          .replace('{n}', l['shaer:accepts'])
          .replace('{need}', l['shaer:threshold'])
          .replace('{date}', new Date(l['shaer:closesAt']).toLocaleDateString())));
      var row = el('div', 'md-btn-row');
      var inSet = (l['shaer:set'] || []).indexOf(S.me) >= 0;
      if (inSet && !l['shaer:myVote']) {
        var yes = el('button', 'md-btn md-btn-filled md-btn-sm', T.lapse_agree || 'Agree');
        yes.type = 'button';
        yes.addEventListener('click', function () { answerOffer(l.id, 'accept', yes); });
        var no = el('button', 'md-btn md-btn-outlined md-btn-sm', T.lapse_disagree || 'Disagree');
        no.type = 'button';
        no.addEventListener('click', function () { answerOffer(l.id, 'reject', no); });
        row.appendChild(yes);
        row.appendChild(no);
      } else if (inSet) {
        row.appendChild(el('span', 'md-chip', T.voted || 'Voted'));
      }
      card.appendChild(row);
      card.appendChild(el('p', 'md-sec-sub', T.lapse_note || ''));
      return card;
    }

    function gatedCard(g) {
      var card = el('div', 'md-item-card is-proposal');
      var featName = gateLabel(g.feature);
      var wardLabel = wardNameByUri(g.ward);
      var tmpl = g.value
        ? (T.gated_prop_on || T.gated_line_on || '')
        : (T.gated_prop_off || T.gated_line_off || '');
      card.appendChild(el('div', 'md-item-who',
        tmpl.replace('{who}', handleOf(g.proposer || ''))
            .replace('{what}', featName)
            .replace('{ward}', wardLabel)));
      var desc = gateDesc(g.feature);
      if (desc) card.appendChild(el('p', 'md-sec-sub', desc));

      if (g.consequence) {
        var warn = el('div', 'md-inline-confirm');
        warn.appendChild(el('p', null, warnText(g.consequence)));
        warn.appendChild(el('p', g.decisive === false ? null : 'md-decisive',
          g.decisive === false ? (T.warn_not_last || '') : (T.warn_decides || T.warn_tally_elsewhere || '')));
        card.appendChild(warn);
      }

      var row = el('div', 'md-btn-row');
      var yes = el('button', 'md-btn md-btn-filled md-btn-sm', T.gated_agree || 'Agree');
      yes.type = 'button';
      var no = el('button', 'md-btn md-btn-outlined md-btn-sm', T.gated_disagree || 'Disagree');
      no.type = 'button';

      function answerGated(decision, btn) {
        btn.disabled = true;
        fetch('/guardian/api/gated/' + encodeURIComponent(g.id), {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ answer: decision, site: S.site })
        }).then(refresh).catch(function () { btn.disabled = false; });
      }
      yes.addEventListener('click', function () { answerGated('accept', yes); });
      no.addEventListener('click', function () { answerGated('reject', no); });
      row.appendChild(yes);
      row.appendChild(no);
      card.appendChild(row);
      return card;
    }

    function answerFollow(id, decision, btn, uitgaand) {
      if (btn) btn.disabled = true;
      var pad = uitgaand ? '/guardian/api/outgoing-follow/' : '/guardian/api/follow/';
      fetch(pad + encodeURIComponent(id), {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ decision: decision, site: S.site })
      }).then(loadFollowReqs);
    }

    function followCard(f, showWardChip) {
      var uitgaand = f.direction === 'outgoing';
      var card = el('div', 'md-item-card');
      var head = el('div', 'md-item-head');
      var whoWrap = el('div', 'md-item-who');
      var otherParty = uitgaand ? (f.target || '?') : (f.follower || '?');
      whoWrap.appendChild(avatarEl(otherParty, otherParty, f.followerIcon));

      var labelText = uitgaand
        ? ((T.follow_out_line || 'wants to follow {who}').replace('{who}', otherParty))
        : ((T.follow_in_line || '{who} wants to follow').replace('{who}', otherParty));
      var textCol = el('div');
      textCol.appendChild(el('div', null, labelText));
      if (showWardChip && f.wardUri) {
        var forLine = (T.follow_for_ward || 'For {ward}').replace('{ward}', wardNameByUri(f.wardUri));
        textCol.appendChild(el('span', 'md-chip', forLine));
      }
      whoWrap.appendChild(textCol);
      head.appendChild(whoWrap);

      var actions = el('div', 'md-btn-row');
      var ok = el('button', 'md-btn md-btn-filled md-btn-sm', T.accept || 'Accept');
      ok.type = 'button';
      ok.addEventListener('click', function () { answerFollow(f.id, 'approve', ok, uitgaand); });
      var no = el('button', 'md-btn md-btn-outlined md-btn-sm', T.reject || 'Reject');
      no.type = 'button';
      no.addEventListener('click', function () { answerFollow(f.id, 'reject', no, uitgaand); });
      actions.appendChild(ok);
      actions.appendChild(no);
      head.appendChild(actions);
      card.appendChild(head);
      return card;
    }

    // ── 3. Sidebar & Mobile Strip Navigation Rendering ────────────────────
    function renderNavigation() {
      var wards = S.wards || [];
      var openHelpCount = (S.help || []).filter(helpOpen).length;
      var totalWait = openHelpCount + totalPendingDecisions();

      // Overview button active state & badge
      if (navOverviewBtn) navOverviewBtn.classList.toggle('is-active', selectedWardUri === null);
      var ovBadge = document.getElementById('nav-overview-badge');
      if (ovBadge) {
        ovBadge.textContent = totalWait;
        ovBadge.hidden = totalWait === 0;
      }

      var wardsCountEl = document.getElementById('nav-wards-count');
      if (wardsCountEl) wardsCountEl.textContent = wards.length;

      // Desktop / Drawer ward items
      var navList = document.getElementById('nav-wards-list');
      if (navList) {
        navList.textContent = '';
        wards.forEach(function (w) {
          var uri = w.other_uri;
          var name = wardDisplayName(w);
          var handle = handleOf(uri, w.other_handle);
          var c = wardCounts(w);
          var item = el('button', 'md-nav-item' + (selectedWardUri === uri ? ' is-active' : ''));
          item.type = 'button';
          item.appendChild(avatarEl(uri, name, wardAvatarUrl(w)));

          var txt = el('span', 'md-nav-person-text');
          txt.appendChild(el('span', 'md-nav-person-name', name));
          txt.appendChild(el('span', 'md-nav-person-sub', handle));
          item.appendChild(txt);

          var badges = el('span', 'md-nav-badges');
          if (c.help > 0) badges.appendChild(el('span', 'md-badge is-urgent', '🛟 ' + c.help));
          var otherWait = c.follows + c.asked;
          if (otherWait > 0) badges.appendChild(el('span', 'md-badge', String(otherWait)));
          item.appendChild(badges);

          item.addEventListener('click', function () { selectWard(uri); });
          navList.appendChild(item);
        });
      }

      // Mobile horizontal 1-tap switcher strip
      var strip = document.getElementById('mobile-ward-strip');
      if (strip) {
        strip.textContent = '';
        var ovChip = el('button', 'md-pill-tab' + (selectedWardUri === null ? ' is-active' : ''));
        ovChip.type = 'button';
        ovChip.appendChild(el('span', null, T.nav_overview || 'Overview'));
        if (totalWait > 0) ovChip.appendChild(el('span', 'md-badge is-urgent', String(totalWait)));
        ovChip.addEventListener('click', function () { selectOverview(); });
        strip.appendChild(ovChip);

        wards.forEach(function (w) {
          var uri = w.other_uri;
          var name = wardDisplayName(w);
          var c = wardCounts(w);
          var chip = el('button', 'md-pill-tab' + (selectedWardUri === uri ? ' is-active' : ''));
          chip.type = 'button';
          chip.appendChild(el('span', null, name));
          if (c.help > 0) chip.appendChild(el('span', 'md-badge is-urgent', '🛟 ' + c.help));
          else if (c.follows + c.asked > 0) chip.appendChild(el('span', 'md-badge', String(c.follows + c.asked)));
          chip.addEventListener('click', function () { selectWard(uri); });
          strip.appendChild(chip);
        });
      }
    }

    // ── 4. Overview Mode Rendering ────────────────────────────────────────
    function renderOverviewStats() {
      var host = document.getElementById('overview-stats');
      if (!host) return;
      host.textContent = '';
      var wardsLen = (S.wards || []).length;
      var openHelp = (S.help || []).filter(helpOpen).length;
      var waiting = totalPendingDecisions();

      function addStat(num, label, alert) {
        var pill = el('div', 'md-stat-pill' + (alert ? ' is-alert' : ''));
        pill.appendChild(el('span', 'md-stat-num', String(num)));
        pill.appendChild(el('span', 'md-stat-lbl', label));
        host.appendChild(pill);
      }

      addStat(wardsLen, T.ov_stat_care || 'In your care', false);
      addStat(openHelp, T.ov_stat_help || 'Open help requests', openHelp > 0);
      if (waiting > 0) addStat(waiting, T.ov_stat_waiting || 'Awaiting decision', false);
    }

    function renderHelp() {
      var list = document.getElementById('help-list');
      if (!list) return;
      list.textContent = '';
      var alle = S.help || [];
      var open = alle.filter(helpOpen);
      var klaar = alle.filter(function (h) { return !helpOpen(h); });

      open.slice(0, HELP_TOP).forEach(function (h) { list.appendChild(helpCard(h)); });
      if (open.length > HELP_TOP) {
        list.appendChild(el('p', 'md-sec-sub', '+ ' + (open.length - HELP_TOP) + ' — ' + (T.panel_help || '')));
      }

      if (klaar.length) {
        var doos = el('div', 'md-stack');
        doos.hidden = !S._archiveOpen;
        klaar.forEach(function (h) { doos.appendChild(helpCard(h)); });
        var knop = el('button', 'md-btn md-btn-text md-btn-sm',
          S._archiveOpen ? (T.help_archive_hide || 'hide') : (T.help_archive || '{n} handled').replace('{n}', klaar.length));
        knop.type = 'button';
        knop.addEventListener('click', function () {
          S._archiveOpen = !S._archiveOpen;
          doos.hidden = !S._archiveOpen;
          knop.textContent = S._archiveOpen
            ? (T.help_archive_hide || 'hide')
            : (T.help_archive || '{n} handled').replace('{n}', klaar.length);
        });
        list.appendChild(knop);
        list.appendChild(doos);
      }

      var badge = document.getElementById('help-count');
      if (badge) {
        badge.textContent = open.length;
        badge.hidden = open.length === 0;
      }
      show('help-empty', open.length === 0);
    }

    function renderPending() {
      var list = document.getElementById('pending-list');
      if (!list) return;
      list.textContent = '';
      var offers = (S.offers || []).filter(function (o) { return !(o.object && o.object.type === 'shaer:Lapse'); });
      var lapses = (S.lapses || []).filter(function (l) { return l['shaer:outcome'] === 'open'; });
      var gated = S.gatedReviews || [];

      offers.forEach(function (o) { list.appendChild(offerCard(o)); });
      lapses.forEach(function (l) { list.appendChild(lapseCard(l)); });
      gated.forEach(function (g) { list.appendChild(gatedCard(g)); });
      FOLLOWS.forEach(function (f) { list.appendChild(followCard(f, true)); });

      var total = offers.length + lapses.length + gated.length + FOLLOWS.length;
      var pCount = document.getElementById('pending-count');
      if (pCount) {
        pCount.textContent = total;
        pCount.hidden = total === 0;
      }
      show('pending-section', total > 0);
    }

    function sendWave(uri, btn) {
      btn.disabled = true;
      fetch('/guardian/api/wave', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ward: uri, site: S.site })
      }).then(function (r) { return r.json(); })
        .then(function (j) {
          btn.disabled = false;
          btn.textContent = (j && j.ok) ? (T.waved || '👋 Sent') : (T.wave || '👋 Wave');
        })
        .catch(function () { btn.disabled = false; });
    }

    function renderWardsGrid() {
      var list = document.getElementById('wards-list');
      if (!list) return;
      list.textContent = '';
      var wards = S.wards || [];

      wards.forEach(function (w) {
        var uri = w.other_uri;
        var name = wardDisplayName(w);
        var handle = handleOf(uri, w.other_handle);
        var c = wardCounts(w);

        var card = el('article', 'md-ward-card' + (c.help > 0 ? ' has-urgent' : ''));
        var top = el('div', 'md-ward-card-top');
        top.appendChild(avatarEl(uri, name, wardAvatarUrl(w), 'is-md'));

        var who = el('div', 'md-ward-card-who');
        who.appendChild(el('h3', 'md-ward-card-name', name));
        who.appendChild(el('p', 'md-ward-card-handle', handle));
        top.appendChild(who);

        var waveBtn = el('button', 'md-btn md-btn-text md-btn-sm', T.wave || '👋 Wave');
        waveBtn.type = 'button';
        waveBtn.addEventListener('click', function () { sendWave(uri, waveBtn); });
        top.appendChild(waveBtn);
        card.appendChild(top);

        // Status chips row
        var chips = el('div', 'md-ward-chips');
        if (c.help > 0) {
          chips.appendChild(el('span', 'md-chip is-urgent', '🛟 ' + c.help + ' ' + (T.badge_help || 'help')));
        }
        if (c.follows > 0) {
          chips.appendChild(el('span', 'md-chip is-wait',
            c.follows + ' ' + (c.follows === 1 ? (T.badge_follow_one || 'request') : (T.badge_follow || 'requests'))));
        }
        if (c.asked > 0) {
          chips.appendChild(el('span', 'md-chip is-asked', '✨ ' + (T.asked_badge || 'Requested') + ' (' + c.asked + ')'));
        }
        if (!c.help && !c.follows && !c.asked) {
          chips.appendChild(el('span', 'md-chip is-on', T.active || 'connected'));
        }
        card.appendChild(chips);

        // Access summary box
        var preview = el('div', 'md-ward-access-preview');
        var line = el('div', 'md-ward-access-line');
        line.appendChild(el('span', null, T.settings_title || 'Access & permissions'));
        var summaryTxt = c.totalGates > 0
          ? (T.gates_summary || '{on} of {n} on').replace('{on}', c.onCount).replace('{n}', c.totalGates)
          : (T.ov_all_protected || 'Protected');
        line.appendChild(el('span', null, summaryTxt));
        preview.appendChild(line);

        if (c.onNames.length > 0) {
          var tags = el('div', 'md-ward-access-tags');
          c.onNames.slice(0, 4).forEach(function (nm) {
            tags.appendChild(el('span', 'md-mini-tag', nm));
          });
          if (c.onNames.length > 4) {
            tags.appendChild(el('span', 'md-mini-tag', '+' + (c.onNames.length - 4)));
          }
          preview.appendChild(tags);
        } else {
          preview.appendChild(el('span', 'md-sec-sub', T.ov_all_protected || 'Protected by default'));
        }
        card.appendChild(preview);

        // Card footer buttons
        var actions = el('div', 'md-ward-card-actions');
        var openBtn = el('button', 'md-btn md-btn-outlined md-btn-sm', T.ov_card_open || 'Open');
        openBtn.type = 'button';
        openBtn.addEventListener('click', function () { selectWard(uri, (c.help || c.follows) ? 'action' : 'access'); });

        var accBtn = el('button', 'md-btn md-btn-tonal md-btn-sm', T.ov_card_access || 'Manage access');
        accBtn.type = 'button';
        accBtn.addEventListener('click', function () { selectWard(uri, 'access'); });

        actions.appendChild(openBtn);
        actions.appendChild(accBtn);
        card.appendChild(actions);
        list.appendChild(card);
      });

      show('wards-empty', wards.length === 0);
      show('away-section', wards.length > 0);
    }

    // ── 5. Selected Person Workspace Rendering ────────────────────────────
    function removeWard(uri, btn, onError) {
      if (btn) btn.disabled = true;
      fetch('/guardian/wards/remove', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ uri: uri, site: S.site })
      }).then(function (r) { return r.json().then(function (j) { return { ok: r.ok, j: j }; }); })
        .then(function (res) {
          if (!res.ok) {
            if (onError) onError(res.j && res.j.error);
            return;
          }
          delete releaseStateByWard[uri];
          if (selectedWardUri === uri) selectedWardUri = null;
          refresh();
        })
        .catch(function () { if (onError) onError('network'); else if (btn) btn.disabled = false; });
    }

    function buildReleaseBox(w, check, onClose) {
      var uri = w.other_uri;
      var who = wardDisplayName(w) + ' (' + handleOf(uri, w.other_handle) + ')';
      var box = el('div', 'md-inline-confirm is-danger');
      box.appendChild(el('strong', null, (T.release_title || 'Release {who}?').replace('{who}', who)));
      box.appendChild(el('p', null, T.release_effect || ''));
      if (check.last === true) box.appendChild(el('p', 'md-decisive', T.release_last || ''));
      else if (check.last === false) box.appendChild(el('p', null, T.release_step_down || ''));
      else box.appendChild(el('p', 'md-decisive', T.release_unknown || ''));
      box.appendChild(el('p', null, T.release_local || ''));

      var row = el('div', 'md-btn-row');
      var no = el('button', 'md-btn md-btn-outlined md-btn-sm', T.release_no || 'Cancel');
      no.type = 'button';
      no.addEventListener('click', onClose);
      row.appendChild(no);

      if (check.last !== true) {
        var yes = el('button', 'md-btn md-btn-danger md-btn-sm', T.release_yes || 'Yes, release');
        yes.type = 'button';
        yes.addEventListener('click', function () {
          removeWard(uri, yes, function (err) {
            yes.disabled = false;
            box.appendChild(el('p', 'md-decisive', err === 'would_emancipate' ? (T.release_last || '') : (T.failed || '')));
            if (err === 'would_emancipate') yes.remove();
          });
        });
        row.appendChild(yes);
      }
      box.appendChild(row);
      return box;
    }

    function openReleaseFlow(w) {
      var uri = w.other_uri;
      releaseStateByWard[uri] = { loading: true, check: null };
      renderSelectedWard();
      fetch('/guardian/wards/release-check?site=' + encodeURIComponent(S.site) + '&uri=' + encodeURIComponent(uri))
        .then(function (r) { return r.json(); })
        .then(function (c) {
          releaseStateByWard[uri] = { loading: false, check: c || {} };
          renderSelectedWard();
        })
        .catch(function () {
          delete releaseStateByWard[uri];
          renderSelectedWard();
        });
    }

    // Access categories mapping (every GATE_CATALOGUE item lands cleanly in one)
    var ACCESS_GROUPS = [
      {
        titleKey: 'cat_media',
        subKey: 'cat_media_sub',
        features: ['shaer:images', 'shaer:music', 'shaer:video', 'shaer:externalEmbeds', 'shaer:externalPlayback']
      },
      {
        titleKey: 'cat_social',
        subKey: 'cat_social_sub',
        features: ['shaer:compose', 'shaer:replies', 'shaer:messages', 'shaer:externalThreads', 'shaer:quoteCards', 'shaer:customEmoji']
      },
      {
        titleKey: 'cat_network',
        subKey: 'cat_network_sub',
        features: ['shaer:follows', 'shaer:following']
      },
      {
        titleKey: 'cat_account',
        subKey: 'cat_account_sub',
        features: ['shaer:accountMove', 'shaer:accountDelete']
      }
    ];

    function buildSwitchEl(isOn, isWaiting, disabled, label) {
      var sw = el('button', 'md-switch' + (isOn ? ' is-on' : '') + (isWaiting ? ' is-waiting' : ''));
      sw.type = 'button';
      sw.setAttribute('role', 'switch');
      sw.setAttribute('aria-checked', isOn ? 'true' : 'false');
      sw.setAttribute('aria-pressed', isOn ? 'true' : 'false');
      sw.setAttribute('aria-label', label);
      sw.disabled = !!disabled;

      var thumb = el('span', 'md-switch-thumb');
      thumb.innerHTML = '<svg class="md-switch-check" viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d="M9 16.17 4.83 12l-1.42 1.41L9 19 21 7l-1.41-1.41z"/></svg>';
      sw.appendChild(thumb);
      return sw;
    }

    function buildGateRow(w, g) {
      var uri = w.other_uri;
      var confirmKey = uri + '|' + g.feature;
      var row = el('div', 'md-gate-row');
      var main = el('div', 'md-gate-main');

      // Left info column: name, chips, 1-sentence explanation, threshold/proposal notes
      var info = el('div', 'md-gate-info');
      var titleLine = el('div', 'md-gate-title-line');
      titleLine.appendChild(el('span', 'md-gate-name', gateLabel(g.feature)));
      if (g.requested) {
        titleLine.appendChild(el('span', 'md-chip is-asked', '✨ ' + (T.asked_badge || 'Requested')));
      }
      if (!g.reversible && g.available) {
        titleLine.appendChild(el('span', 'md-chip is-danger', T.gate_irreversible || 'irreversible'));
      }
      info.appendChild(titleLine);

      var desc = gateDesc(g.feature);
      if (desc) info.appendChild(el('p', 'md-gate-desc', desc));
      if (g.requested) info.appendChild(el('p', 'md-gate-desc md-decisive', T.gate_asked || ''));

      var meta = el('div', 'md-gate-submeta');
      if (!g.available) {
        meta.appendChild(el('span', null, T.gate_planned_note || ''));
      } else if (!g.fixed) {
        if (g.threshold) {
          meta.appendChild(el('span', null,
            (T.gate_threshold || '{need} of {of} guardians')
              .replace('{need}', g.threshold.need)
              .replace('{of}', g.threshold.of)));
        } else {
          meta.appendChild(el('span', null, T.gate_threshold_unknown || ''));
        }
      }
      if (g.blockedBy) {
        meta.appendChild(el('span', 'md-chip is-wait',
          (T.gate_blocked || 'Turn on {what} first').replace('{what}', gateLabel(g.blockedBy))));
      }
      if (g.waiting) {
        var waitBtn = el('button', 'md-btn md-btn-tonal md-btn-sm',
          (T.gate_waiting || '{n} waiting').replace('{n}', g.waiting));
        waitBtn.type = 'button';
        waitBtn.addEventListener('click', function () { selectWard(uri, 'action'); });
        meta.appendChild(waitBtn);
      }
      if (meta.childNodes.length > 0) info.appendChild(meta);

      if (g.proposal) {
        var pChipCls = g.proposal.status === 'accepted' ? 'is-on'
          : (g.proposal.status === 'open' ? 'is-wait' : 'is-danger');
        info.appendChild(el('div', 'md-gate-submeta',
          (T.prop_line || 'Proposal {what} {value}: {status}')
            .replace('{what}', gateLabel(g.feature))
            .replace('{value}', g.proposal.value ? (T.prop_on || 'on') : (T.prop_off || 'off'))
            .replace('{status}', T['prop_st_' + g.proposal.status] || g.proposal.status)))
          .classList.add(pChipCls);
      }
      main.appendChild(info);

      // Right control column: clear status pill + M3 Switch (or fixed/planned badge)
      var ctrl = el('div', 'md-gate-control');
      if (g.fixed) {
        ctrl.appendChild(el('span', 'md-chip is-on', T.status_always_guarded || T.gate_always || 'Always guarded'));
        main.appendChild(ctrl);
        row.appendChild(main);
        return row;
      }

      if (!g.available) {
        ctrl.appendChild(el('span', 'md-chip', T.status_planned || T.gate_unavailable || 'Coming soon'));
        main.appendChild(ctrl);
        row.appendChild(main);
        return row;
      }

      var isOn = g.value === true;
      var isWaiting = !!(g.proposal && g.proposal.status === 'open');
      var statusText = isWaiting ? (T.status_waiting || 'Awaiting votes')
        : isOn ? (T.status_on || T.prop_on || 'On')
        : (g.decided ? (T.status_off || T.prop_off || 'Off') : (T.status_default_off || T.gate_default_off || 'Off'));
      var statusCls = isWaiting ? 'md-chip is-wait' : (isOn ? 'md-chip is-on' : 'md-chip');
      ctrl.appendChild(el('span', statusCls, statusText));

      var allow = (g.value === true || g.value === false) ? !g.value : true;
      var consequence = g.reversible === false ? 'irreversible' : 'reversible';
      var sw = buildSwitchEl(isOn, isWaiting, !g.adjustable, gateLabel(g.feature));
      ctrl.appendChild(sw);
      main.appendChild(ctrl);
      row.appendChild(main);

      function doPropose() {
        sw.disabled = true;
        delete openGateConfirm[confirmKey];
        fetch('/guardian/wards/embeds', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ uri: uri, feature: g.feature, allow: allow })
        }).then(function (r) { return r.json(); })
          .then(function () { refresh(); })
          .catch(function () { sw.disabled = false; });
      }

      function renderGateConfirm() {
        var existing = row.querySelector('.md-inline-confirm');
        if (existing) existing.remove();
        if (!openGateConfirm[confirmKey]) return;
        var ask = el('div', 'md-inline-confirm');
        ask.appendChild(el('p', null, warnText(consequence)));
        var btns = el('div', 'md-btn-row');
        var ja = el('button', 'md-btn md-btn-filled md-btn-sm', T.warn_go || 'Confirm');
        ja.type = 'button';
        ja.addEventListener('click', function () { doPropose(); });
        var nee = el('button', 'md-btn md-btn-text md-btn-sm', T.warn_back || 'Cancel');
        nee.type = 'button';
        nee.addEventListener('click', function () {
          delete openGateConfirm[confirmKey];
          renderGateConfirm();
        });
        btns.appendChild(ja);
        btns.appendChild(nee);
        ask.appendChild(btns);
        row.appendChild(ask);
      }

      if (g.adjustable) {
        sw.addEventListener('click', function () {
          if (!allow) { doPropose(); return; }
          openGateConfirm[confirmKey] = !openGateConfirm[confirmKey];
          renderGateConfirm();
        });
        if (openGateConfirm[confirmKey]) renderGateConfirm();
      }

      return row;
    }

    function renderAccessTab(host, w) {
      host.appendChild(el('div', 'md-info-banner', T.access_intro || ''));

      var gates = w.gates || [];
      if (!gates.length) {
        // Fallback for older servers without GATE_CATALOGUE
        var fallbackCard = el('div', 'md-cat-card');
        var fbList = el('div', 'md-gate-list');
        fbList.appendChild(buildGateRow(w, {
          feature: 'shaer:externalEmbeds', available: true, adjustable: true, reversible: true,
          value: w.embeds, decided: w.embeds === true || w.embeds === false
        }));
        if (w.embeds !== false) {
          fbList.appendChild(buildGateRow(w, {
            feature: 'shaer:externalPlayback', available: true, adjustable: true, reversible: true,
            value: w.playback, decided: w.playback === true || w.playback === false
          }));
        }
        fallbackCard.appendChild(fbList);
        host.appendChild(fallbackCard);
        return;
      }

      var byFeature = {};
      gates.forEach(function (g) { byFeature[g.feature] = g; });
      var placed = {};
      var grid = el('div', 'md-cat-grid');

      ACCESS_GROUPS.forEach(function (grp) {
        var items = [];
        grp.features.forEach(function (f) {
          var g = byFeature[f];
          if (g && g.available !== false) {
            items.push(g);
            placed[f] = true;
          }
        });
        // Include any newly added available gates in the last main category
        if (grp.titleKey === 'cat_account') {
          gates.forEach(function (g) {
            if (g.available !== false && !placed[g.feature]) {
              items.push(g);
              placed[g.feature] = true;
            }
          });
        }
        if (!items.length) return;

        var card = el('section', 'md-cat-card');
        var head = el('div', 'md-cat-head');
        head.appendChild(el('h3', null, T[grp.titleKey] || grp.titleKey));
        if (T[grp.subKey]) head.appendChild(el('p', null, T[grp.subKey]));
        card.appendChild(head);

        var list = el('div', 'md-gate-list');
        items.forEach(function (g) { list.appendChild(buildGateRow(w, g)); });
        card.appendChild(list);
        grid.appendChild(card);
      });

      var planned = gates.filter(function (g) { return g.available === false; });
      if (planned.length) {
        var pCard = el('section', 'md-cat-card is-planned');
        var pHead = el('div', 'md-cat-head');
        pHead.appendChild(el('h3', null, T.cat_planned || 'In preparation'));
        if (T.cat_planned_sub) pHead.appendChild(el('p', null, T.cat_planned_sub));
        pCard.appendChild(pHead);
        var pList = el('div', 'md-gate-list');
        planned.forEach(function (g) { pList.appendChild(buildGateRow(w, g)); });
        pCard.appendChild(pList);
        grid.appendChild(pCard);
      }

      host.appendChild(grid);
    }

    function renderActionTab(host, w) {
      var uri = w.other_uri;
      var openHelp = (S.help || []).filter(function (h) { return h.actor_uri === uri && helpOpen(h); });
      var follows = FOLLOWS.filter(function (f) { return f.wardUri === uri; });
      var askedGates = (w.gates || []).filter(function (g) { return !!g.requested; });

      if (!openHelp.length && !follows.length && !askedGates.length) {
        var calm = el('div', 'md-surface-card');
        calm.appendChild(el('h3', 'md-ward-card-name', T.action_calm_title || 'All caught up'));
        calm.appendChild(el('p', 'md-sec-sub', T.action_calm_sub || ''));
        var jump = el('div', 'md-btn-row');
        jump.style.marginTop = '14px';
        var toAcc = el('button', 'md-btn md-btn-tonal md-btn-sm', T.ov_card_access || 'Manage access');
        toAcc.type = 'button';
        toAcc.addEventListener('click', function () { selectWard(uri, 'access'); });
        jump.appendChild(toAcc);
        calm.appendChild(jump);
        host.appendChild(calm);
        return;
      }

      if (openHelp.length) {
        var hSec = el('section', 'md-section');
        var hHead = el('div', 'md-sec-title-row');
        hHead.appendChild(el('h2', null, T.panel_help || 'Open help requests'));
        hHead.appendChild(el('span', 'md-badge is-urgent', String(openHelp.length)));
        hSec.appendChild(hHead);
        var hStack = el('div', 'md-stack');
        openHelp.forEach(function (h) { hStack.appendChild(helpCard(h)); });
        hSec.appendChild(hStack);
        host.appendChild(hSec);
      }

      if (askedGates.length) {
        var aSec = el('section', 'md-cat-card');
        var aHead = el('div', 'md-cat-head');
        aHead.appendChild(el('h3', null, T.asked_badge || 'Requested'));
        aSec.appendChild(aHead);
        var aList = el('div', 'md-gate-list');
        askedGates.forEach(function (g) { aList.appendChild(buildGateRow(w, g)); });
        aSec.appendChild(aList);
        host.appendChild(aSec);
      }

      if (follows.length) {
        var fSec = el('section', 'md-section');
        var fHead = el('div', 'md-sec-title-row');
        fHead.appendChild(el('h2', null, T.panel_follow || 'Follow requests'));
        fHead.appendChild(el('span', 'md-badge', String(follows.length)));
        fSec.appendChild(fHead);
        var fStack = el('div', 'md-stack');
        follows.forEach(function (f) { fStack.appendChild(followCard(f, false)); });
        fSec.appendChild(fStack);
        host.appendChild(fSec);
      }
    }

    function feedCard(p) {
      var card = el('article', 'md-item-card');
      var head = el('div', 'md-item-head');
      head.appendChild(el('span', 'md-item-who', p.authorName || p.author));
      if (p.published) head.appendChild(el('span', 'md-item-when', when(p, p.published)));
      card.appendChild(head);

      var body = el('div', 'g-note');
      var html = p.body_html || p.content || '';
      if (p.cw) {
        var d = document.createElement('details');
        var sum = document.createElement('summary');
        sum.textContent = p.cw;
        d.appendChild(sum);
        var inner = el('div');
        inner.innerHTML = html;
        d.appendChild(inner);
        body.appendChild(d);
      } else {
        body.innerHTML = html;
      }
      card.appendChild(body);
      if (p.url) {
        var a = el('a', 'md-item-link', T.open || 'open');
        a.href = p.url;
        a.target = '_blank';
        a.rel = 'noopener';
        card.appendChild(a);
      }
      return card;
    }

    function renderFeedTab(host, w) {
      host.appendChild(el('div', 'md-info-banner', T.feed_readonly_note || ''));
      var posts = FEED.filter(function (p) { return p.authorUri === w.other_uri; });
      if (!posts.length) {
        var empty = el('div', 'md-empty-card');
        empty.appendChild(el('p', null, T.panel_posts_empty || 'Nothing here yet.'));
        host.appendChild(empty);
        return;
      }
      var grid = el('div', 'md-feed-grid');
      posts.forEach(function (p) { grid.appendChild(feedCard(p)); });
      host.appendChild(grid);
    }

    function availLabel(g) {
      if (g.availability === 'away') {
        var date = g.awayUntil ? new Date(g.awayUntil).toLocaleDateString() : '?';
        return (T.avail_away || 'Unavailable till {date}').replace('{date}', date);
      }
      if (g.availability === 'dormant') return T.avail_dormant || 'Offline';
      return T.avail_available || 'Available';
    }

    function availRow(g, wardUri) {
      var row = el('div', 'md-guard-row');
      var who = el('div', 'md-guard-who');
      var dotCls = g.availability === 'away' ? 'is-away' : (g.availability === 'dormant' ? 'is-dormant' : 'is-active');
      who.appendChild(el('span', 'md-avdot ' + dotCls));
      who.appendChild(el('span', null, handleOf(g.uri, g.handle)));
      row.appendChild(who);

      var right = el('div', 'md-btn-row');
      right.appendChild(el('span', 'md-chip', availLabel(g)));
      if (g.availability === 'dormant' && !g.lapse && g.uri !== S.me) {
        var btn = el('button', 'md-btn md-btn-outlined md-btn-sm', T.lapse_propose || 'Propose release');
        btn.type = 'button';
        btn.addEventListener('click', function () {
          btn.disabled = true;
          fetch('/guardian/api/lapse', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ ward: wardUri, target: g.uri, site: S.site })
          }).then(refresh).catch(function () { btn.disabled = false; });
        });
        right.appendChild(btn);
      }
      row.appendChild(right);
      return row;
    }

    function ensureRemoteGuardians(uri) {
      if (remoteGuardsCache[uri]) return;
      remoteGuardsCache[uri] = { loading: true, guardians: null, failed: false };
      fetch('/guardian/wards/guardians?site=' + encodeURIComponent(S.site) + '&uri=' + encodeURIComponent(uri))
        .then(function (r) { return r.json(); })
        .then(function (j) {
          remoteGuardsCache[uri] = { loading: false, guardians: (j && j.guardians) || [], failed: false };
          if (selectedWardUri === uri && activeTab === 'team') renderSelectedWard();
        })
        .catch(function () {
          remoteGuardsCache[uri] = { loading: false, guardians: [], failed: true };
          if (selectedWardUri === uri && activeTab === 'team') renderSelectedWard();
        });
    }

    function renderTeamTab(host, w) {
      var uri = w.other_uri;
      var gCard = el('section', 'md-surface-card');
      var gHead = el('div', 'md-card-head');
      gHead.appendChild(el('h2', null, T.panel_guards || 'Guardians'));
      gCard.appendChild(gHead);

      var gBody = el('div');
      gBody.style.marginTop = '12px';
      if (w.guardians && w.guardians.length) {
        w.guardians.forEach(function (g) { gBody.appendChild(availRow(g, uri)); });
      } else {
        ensureRemoteGuardians(uri);
        var cached = remoteGuardsCache[uri];
        if (!cached || cached.loading) {
          gBody.appendChild(el('p', 'md-sec-sub', '…'));
        } else if (!cached.guardians || !cached.guardians.length) {
          gBody.appendChild(el('p', 'md-sec-sub', T.panel_guards_remote || ''));
        } else {
          cached.guardians.forEach(function (g) {
            var r = el('div', 'md-guard-row');
            r.appendChild(el('span', 'md-guard-who', handleOf(g.uri, g.handle)));
            gBody.appendChild(r);
          });
          gBody.appendChild(el('p', 'md-sec-sub', T.panel_guards_far || ''));
        }
      }
      gCard.appendChild(gBody);
      host.appendChild(gCard);

      // Handled help history for this person
      var gedaan = (S.help || []).filter(function (h) { return h.actor_uri === uri && !helpOpen(h); });
      if (gedaan.length) {
        var hSec = el('section', 'md-section');
        hSec.appendChild(el('h2', null, (T.panel_history || 'History ({n})').replace('{n}', gedaan.length)));
        var stack = el('div', 'md-stack');
        gedaan.forEach(function (h) { stack.appendChild(helpCard(h)); });
        hSec.appendChild(stack);
        host.appendChild(hSec);
      }
    }

    function renderSelectedWard() {
      var w = findWard(selectedWardUri);
      if (!w) {
        selectedWardUri = null;
        show('view-ward', false);
        show('view-overview', true);
        return;
      }

      show('view-overview', false);
      show('view-ward', true);

      var uri = w.other_uri;
      var name = wardDisplayName(w);
      var handle = handleOf(uri, w.other_handle);
      var c = wardCounts(w);

      // 1. Person Hero Header
      var hero = document.getElementById('ward-header');
      if (hero) {
        hero.textContent = '';
        var row = el('div', 'md-person-hero-row');
        var idWrap = el('div', 'md-person-identity');
        idWrap.appendChild(avatarEl(uri, name, wardAvatarUrl(w), 'is-lg'));

        var meta = el('div', 'md-person-meta');
        meta.appendChild(el('h1', 'md-person-title', name));
        meta.appendChild(el('p', 'md-person-handle', handle));
        idWrap.appendChild(meta);
        row.appendChild(idWrap);

        var actions = el('div', 'md-btn-row');
        var waveBtn = el('button', 'md-btn md-btn-tonal', T.wave || '👋 Wave');
        waveBtn.type = 'button';
        waveBtn.addEventListener('click', function () { sendWave(uri, waveBtn); });
        actions.appendChild(waveBtn);

        var relState = releaseStateByWard[uri];
        var relBtn = el('button', 'md-btn md-btn-text is-muted', T.release || 'Step down');
        relBtn.type = 'button';
        relBtn.disabled = !!(relState && relState.loading);
        relBtn.hidden = !!(relState && relState.check);
        relBtn.addEventListener('click', function () { openReleaseFlow(w); });
        actions.appendChild(relBtn);
        row.appendChild(actions);
        hero.appendChild(row);

        if (relState && relState.check) {
          hero.appendChild(buildReleaseBox(w, relState.check, function () {
            delete releaseStateByWard[uri];
            renderSelectedWard();
          }));
        }
      }

      // 2. Material 3 Tabs
      var tabsHost = document.getElementById('ward-tabs');
      if (tabsHost) {
        tabsHost.textContent = '';
        var actionCount = c.help + c.follows + c.asked;
        var tabDefs = [
          { id: 'access', label: T.tab_access || T.settings_title || 'Access', badge: c.asked > 0 ? ('✨ ' + c.asked) : null, urgent: false },
          { id: 'action', label: T.tab_action || 'Requests & help', badge: actionCount > 0 ? String(actionCount) : null, urgent: c.help > 0 },
          { id: 'feed', label: T.tab_feed || T.panel_posts || 'Read along', badge: null, urgent: false },
          { id: 'team', label: T.tab_team || T.panel_guards || 'Guardians', badge: null, urgent: false }
        ];

        tabDefs.forEach(function (td) {
          var btn = el('button', 'md-tab' + (activeTab === td.id ? ' is-active' : ''));
          btn.type = 'button';
          btn.setAttribute('role', 'tab');
          btn.setAttribute('aria-selected', activeTab === td.id ? 'true' : 'false');
          btn.appendChild(el('span', null, td.label));
          if (td.badge) {
            btn.appendChild(el('span', 'md-badge' + (td.urgent ? ' is-urgent' : ''), td.badge));
          }
          btn.addEventListener('click', function () {
            activeTab = td.id;
            userPickedTab = true;
            renderSelectedWard();
          });
          tabsHost.appendChild(btn);
        });
      }

      // 3. Active Tab Content
      var body = document.getElementById('ward-tab-body');
      if (body) {
        body.textContent = '';
        if (activeTab === 'action') renderActionTab(body, w);
        else if (activeTab === 'feed') renderFeedTab(body, w);
        else if (activeTab === 'team') renderTeamTab(body, w);
        else renderAccessTab(body, w);
      }
    }

    // ── 6. Logbook (§4.2) ─────────────────────────────────────────────────
    function eventLine(e) {
      var wie = e.candidate || e.guardian || e.ward || e.follower || e.target || '';
      var stuk = (T['ev_' + e.kind] || e.kind);
      if (wie) stuk += ' — ' + handleOf(wie, wie);
      if (e.reason) stuk += ' (' + (T['evr_' + e.reason] || e.reason) + ')';
      var row = el('div', 'md-item-card');
      var head = el('div', 'md-item-head');
      head.appendChild(el('span', 'md-item-who', stuk));
      head.appendChild(el('span', 'md-item-when', when(e, e.created)));
      row.appendChild(head);
      return row;
    }

    function renderLog() {
      var host = document.getElementById('g-log');
      if (!host) return;
      host.textContent = '';
      if (!EVENTS.length) return;
      var lijst = el('div', 'md-stack');
      lijst.style.marginTop = '12px';
      lijst.hidden = !S._logOpen;
      EVENTS.forEach(function (e) { lijst.appendChild(eventLine(e)); });
      var kop = el('button', 'md-btn md-btn-outlined md-btn-sm');
      kop.type = 'button';
      var zet = function () {
        kop.textContent = (lijst.hidden ? (T.log_show || 'Show history') : (T.log_hide || 'Hide history'))
          + ' (' + EVENTS.length + ')';
      };
      zet();
      kop.addEventListener('click', function () {
        lijst.hidden = !lijst.hidden;
        S._logOpen = !lijst.hidden;
        zet();
      });
      host.appendChild(kop);
      host.appendChild(lijst);
    }

    // ── Master Render & Scroll Preservation ───────────────────────────────
    function metBehoudVanScroll(fn) {
      var y = window.scrollY || document.documentElement.scrollTop || 0;
      fn();
      if (y) window.scrollTo(0, y);
    }

    function renderAll() {
      if (selectedWardUri && !findWard(selectedWardUri)) selectedWardUri = null;
      renderNavigation();
      if (selectedWardUri) {
        renderSelectedWard();
      } else {
        show('view-ward', false);
        show('view-overview', true);
        renderOverviewStats();
        renderHelp();
        renderPending();
        renderWardsGrid();
        renderLog();
      }
    }

    // ── Data Loaders & ETag Long-Poll ─────────────────────────────────────
    function loadFeed() {
      return fetch('/guardian/api/feed?site=' + encodeURIComponent(S.site))
        .then(function (r) { return r.json(); })
        .then(function (f) {
          if (f && !f.error) {
            FEED = f.items || [];
            metBehoudVanScroll(renderAll);
          }
        })
        .catch(function () { /* keep current */ });
    }

    function loadFollowReqs() {
      return fetch('/guardian/api/follow-requests?site=' + encodeURIComponent(S.site))
        .then(function (r) { return r.json(); })
        .then(function (f) {
          if (f && !f.error) {
            FOLLOWS = f.items || [];
            metBehoudVanScroll(renderAll);
          }
        })
        .catch(function () { /* keep current */ });
    }

    function loadEvents() {
      return fetch('/guardian/api/events?site=' + encodeURIComponent(S.site))
        .then(function (r) { return r.json(); })
        .then(function (d) {
          if (d && !d.error) {
            EVENTS = d.items || [];
            renderLog();
          }
        })
        .catch(function () { /* non-fatal */ });
    }

    function refresh() {
      var logOpen = S._logOpen;
      var archiveOpen = S._archiveOpen;
      return fetch('/guardian/api/state?site=' + encodeURIComponent(S.site))
        .then(function (r) { return r.json(); })
        .then(function (s) {
          if (s && !s.error) {
            S = s;
            S._logOpen = logOpen;
            S._archiveOpen = archiveOpen;
            T = s.strings || T;
            metBehoudVanScroll(renderAll);
          }
        })
        .then(loadFeed)
        .then(loadFollowReqs)
        .then(loadEvents);
    }

    var pollBezig = false;
    var laatsteState = null;

    function longPoll() {
      if (pollBezig || document.hidden) return;
      pollBezig = true;
      var t0 = Date.now();
      fetch('/guardian/api/state?wait=25&site=' + encodeURIComponent(S.site))
        .then(function (r) {
          pollBezig = false;
          if (r.status === 304) return null;
          return r.text().then(function (tekst) {
            if (tekst === laatsteState) return null;
            laatsteState = tekst;
            var s;
            try { s = JSON.parse(tekst); } catch (e) { return null; }
            if (s && !s.error) {
              var logOpen = S._logOpen;
              var archiveOpen = S._archiveOpen;
              S = s;
              S._logOpen = logOpen;
              S._archiveOpen = archiveOpen;
              T = s.strings || T;
              metBehoudVanScroll(renderAll);
            }
            return loadFeed().then(loadFollowReqs);
          });
        })
        .then(function () {
          var snel = Date.now() - t0 < 2000;
          setTimeout(longPoll, snel ? 3000 : 200);
        })
        .catch(function () {
          pollBezig = false;
          setTimeout(longPoll, 5000);
        });
    }

    // ── Connect Someone (Adopt Form) ──────────────────────────────────────
    var form = document.getElementById('adopt-form');
    var input = document.getElementById('adopt-handle');
    var adoptBtn = document.getElementById('adopt-btn');
    var msg = document.getElementById('adopt-msg');

    function setMsg(text, isErr) {
      if (!msg) return;
      msg.hidden = false;
      msg.className = 'md-feedback' + (isErr ? ' err' : '');
      msg.textContent = text;
    }

    if (form) {
      form.addEventListener('submit', function (ev) {
        ev.preventDefault();
        var handle = input.value.trim();
        if (!handle) return;
        adoptBtn.disabled = true;
        setMsg(T.sending || '…', false);
        fetch('/guardian/adopt', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ handle: handle, site: S.site })
        }).then(function (r) { return r.json().then(function (j) { return { ok: r.ok, j: j }; }); })
          .then(function (res) {
            adoptBtn.disabled = false;
            if (res.ok) {
              input.value = '';
              setMsg(res.j.delivered === false ? T.sent_retry : T.sent, false);
              refresh();
            } else {
              setMsg(res.j.error === 'not_found' ? T.not_found : T.failed, true);
            }
          })
          .catch(function () {
            adoptBtn.disabled = false;
            setMsg(T.network, true);
          });
      });
    }

    // ── Step Away (FEP-633c 3.6.1) ────────────────────────────────────────
    function declareAway(days, btn) {
      btn.disabled = true;
      fetch('/guardian/api/away', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ days: days, site: S.site })
      }).then(function (r) { return r.json(); })
        .then(function (j) {
          btn.disabled = false;
          var awayMsg = document.getElementById('away-msg');
          if (!awayMsg) return;
          awayMsg.hidden = false;
          if (j && j.ok) {
            awayMsg.className = 'md-feedback';
            awayMsg.textContent = (T.away_done || 'Marked away until {date}.')
              .replace('{date}', new Date(j.until).toLocaleDateString());
          } else {
            awayMsg.className = 'md-feedback err';
            awayMsg.textContent = (j && j.error) || (T.failed || 'failed');
          }
        })
        .catch(function () { btn.disabled = false; });
    }

    var awayWeek = document.getElementById('away-week');
    var awayMonth = document.getElementById('away-month');
    if (awayWeek) awayWeek.addEventListener('click', function () { declareAway(7, awayWeek); });
    if (awayMonth) awayMonth.addEventListener('click', function () { declareAway(30, awayMonth); });

    // ── Site Picker ───────────────────────────────────────────────────────
    var picker = document.getElementById('site-picker');
    if (picker) {
      picker.addEventListener('change', function () {
        location.href = '/guardian?site=' + encodeURIComponent(picker.value);
      });
    }

    // ── Push Notifications ────────────────────────────────────────────────
    var toggle = document.getElementById('push-toggle');
    var pmsg = document.getElementById('push-msg');

    function pushState() {
      if (!toggle) return;
      if (!('serviceWorker' in navigator) || !('PushManager' in window)) {
        toggle.disabled = true;
        return;
      }
      navigator.serviceWorker.register('/sw.js').catch(function () {});
      navigator.serviceWorker.ready
        .then(function (reg) { return reg.pushManager.getSubscription(); })
        .then(function (sub) {
          toggle.textContent = sub ? toggle.dataset.onLabel : toggle.dataset.offLabel;
          toggle.dataset.subscribed = sub ? '1' : '';
          toggle.classList.toggle('is-on', !!sub);
        });
    }

    function urlB64(base64) {
      var pad = '='.repeat((4 - (base64.length % 4)) % 4);
      var b = (base64 + pad).replace(/-/g, '+').replace(/_/g, '/');
      var raw = atob(b);
      var arr = new Uint8Array(raw.length);
      for (var i = 0; i < raw.length; i++) arr[i] = raw.charCodeAt(i);
      return arr;
    }

    if (toggle) {
      toggle.addEventListener('click', function () {
        if (pmsg) pmsg.hidden = true;
        navigator.serviceWorker.ready.then(function (reg) {
          if (toggle.dataset.subscribed) {
            reg.pushManager.getSubscription().then(function (sub) {
              if (!sub) return;
              fetch('/push/unsubscribe', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ endpoint: sub.endpoint })
              }).then(function () { return sub.unsubscribe(); }).then(pushState);
            });
            return;
          }
          fetch('/push/vapid').then(function (r) { return r.json(); }).then(function (v) {
            if (!v.publicKey) throw new Error('no key');
            return reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: urlB64(v.publicKey) });
          }).then(function (sub) {
            return fetch('/push/subscribe', {
              method: 'POST',
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({
                subscription: sub.toJSON(),
                alerts: { help: 1, guardian: 1, dm: 1, follow: 0, reply: 0, like: 0, boost: 0 },
                uaLabel: 'Guardian PWA'
              })
            });
          }).then(pushState).catch(function (e) {
            if (!pmsg) return;
            pmsg.hidden = false;
            pmsg.className = 'md-feedback err';
            pmsg.textContent = (T.push_unavailable || 'Push unavailable') + ': ' + e.message;
          });
        });
      });
    }

    // ── Boot & Listeners ──────────────────────────────────────────────────
    renderAll();
    pushState();
    loadFeed();
    loadFollowReqs();
    loadEvents();

    if ('serviceWorker' in navigator) {
      navigator.serviceWorker.addEventListener('message', function (e) {
        if (e.data && e.data.klonkt === 'push') refresh();
      });
    }

    longPoll();
    setInterval(function () { if (!document.hidden) refresh(); }, 300000);
    document.addEventListener('visibilitychange', function () {
      if (document.hidden) return;
      refresh();
      longPoll();
    });
  } catch (e) {
    fatal((e && e.message) || String(e));
  }
})();
