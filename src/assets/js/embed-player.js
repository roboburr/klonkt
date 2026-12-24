/**
 * Klonkt Embed Player — custom, on-brand media embeds on top of the REAL
 * player APIs (YouTube IFrame API, SoundCloud Widget API, Spotify iFrame API).
 *
 * The server (AudioEmbedService) renders a placeholder per embed:
 *   <div class="folio-embed folio-embed--<provider> pcms-embed-card"
 *        data-embed-provider data-embed-ref data-embed-type data-embed-url></div>
 * This script wraps it in our own card (cover/poster + our play button +
 * progress bar in brand style) and controls the underlying player via the
 * platform API, so play/pause/progress are in OUR hands.
 *
 * Capability honesty:
 *  - youtube/soundcloud  → fully custom controls (native chrome hidden).
 *  - spotify             → controls + our frame around it; Spotify's own UI
 *                          stays inside (no alternative without Premium+OAuth).
 *
 * Mutual exclusion: every player (incl. the site audio player in audio-player.js)
 * registers itself in window.pcmsMediaRegistry. Starting one pauses the previous.
 * This replaces the old focus/blur heuristic with real play events.
 *
 * Singleton — guard against double-init (HTMX can reload scripts).
 */
(function () {
  if (window.pcmsEmbedPlayer) return;

  // ============================================================
  // 0. Shared playback registry (also used by audio-player.js)
  // ============================================================
  function registry() {
    if (window.pcmsMediaRegistry) return window.pcmsMediaRegistry;
    const r = {
      _active: null,
      // Mark `player` as the sole active one; pause the previous.
      setActive(player) {
        if (this._active && this._active !== player && this._active.pause) {
          try { this._active.pause(); } catch (e) {}
        }
        this._active = player;
      },
      release(player) { if (this._active === player) this._active = null; },
    };
    window.pcmsMediaRegistry = r;
    return r;
  }

  // ============================================================
  // 1. Lazy script loaders — 1 promise per platform, shared across N embeds.
  //    A platform script is only loaded when an embed from that platform
  //    is actually started on the page.
  // ============================================================
  const scripts = {};
  function loadScript(src) {
    return new Promise((resolve, reject) => {
      const s = document.createElement('script');
      s.src = src; s.async = true;
      s.onload = () => resolve();
      s.onerror = () => reject(new Error('embed script failed: ' + src));
      document.head.appendChild(s);
    });
  }
  // Important: all loaders REJECT on script errors (e.g. an ad-blocker blocking
  // the API script) and on timeout — so the caller can gracefully fall back to
  // the plain platform iframe instead of hanging indefinitely.
  const API_TIMEOUT = 8000;

  // YouTube: global callback onYouTubeIframeAPIReady (once) → wrap in a promise.
  function ytApi() {
    if (scripts.yt) return scripts.yt;
    scripts.yt = new Promise((resolve, reject) => {
      if (window.YT && window.YT.Player) return resolve(window.YT);
      let done = false;
      const fail = (err) => {
        if (done) return;
        done = true;
        scripts.yt = null;
        reject(err);
      };
      const prev = window.onYouTubeIframeAPIReady;
      window.onYouTubeIframeAPIReady = function () {
        if (typeof prev === 'function') { try { prev(); } catch (e) {} }
        if (!done) { done = true; resolve(window.YT); }
      };
      loadScript('https://www.youtube.com/iframe_api').catch(fail);
      setTimeout(() => fail(new Error('YT API timeout')), API_TIMEOUT);
    });
    return scripts.yt;
  }
  // SoundCloud: no global ready callback; resolve on script onload, then
  // each widget waits for its own SC.Widget.Events.READY.
  function scApi() {
    if (scripts.sc) return scripts.sc;
    scripts.sc = new Promise((resolve, reject) => {
      if (window.SC && window.SC.Widget) return resolve(window.SC);
      let done = false;
      const fail = (err) => {
        if (done) return;
        done = true;
        scripts.sc = null;
        reject(err);
      };
      loadScript('https://w.soundcloud.com/player/api.js')
        .then(() => { if (!done) { done = true; resolve(window.SC); } }).catch(fail);
      setTimeout(() => {
        if (window.SC && window.SC.Widget) { if (!done) { done = true; resolve(window.SC); } }
        else fail(new Error('SC API timeout'));
      }, API_TIMEOUT);
    });
    return scripts.sc;
  }
  // Spotify: global callback onSpotifyIframeApiReady(IFrameAPI) (once) → wrap in a promise.
  function spotifyApi() {
    if (scripts.sp) return scripts.sp;
    scripts.sp = new Promise((resolve, reject) => {
      if (window.__spotifyIframeApi) return resolve(window.__spotifyIframeApi);
      let done = false;
      const fail = (err) => {
        if (done) return;
        done = true;
        scripts.sp = null;
        reject(err);
      };
      window.onSpotifyIframeApiReady = function (IFrameAPI) {
        window.__spotifyIframeApi = IFrameAPI;
        if (!done) { done = true; resolve(IFrameAPI); }
      };
      loadScript('https://open.spotify.com/embed/iframe-api/v1').catch(fail);
      // Shorter than API_TIMEOUT: Spotify's bundle initialises quickly or not at all
      // (CDN 503 / origin-gating). No need to wait 8 s before the iframe fallback.
      setTimeout(() => fail(new Error('Spotify API timeout')), 4000);
    });
    return scripts.sp;
  }

  // Plain platform iframe as fallback when the JS API is blocked/unreachable.
  // Ad-blockers generally let embed iframes through. Autoplay parameter
  // is safe here because we're always in a user-gesture context (play click).
  function fallbackIframe(provider, ref, url) {
    if (provider === 'youtube') {
      const src = ytEmbedSrc(ref, url, 'autoplay=1&rel=0');
      if (src) return { src, ratio: true, fs: true };
    }
    if (provider === 'soundcloud') {
      return { src: 'https://w.soundcloud.com/player/?url=' + encodeURIComponent(ref || url) + '&auto_play=true&visual=true&hide_related=true', h: '300px' };
    }
    if (provider === 'spotify') {
      const m = (ref || '').match(/^spotify:(\w+):(\w+)$/);
      return { src: m ? `https://open.spotify.com/embed/${m[1]}/${m[2]}` : (url || ''), h: '152px' };
    }
    if (provider === 'vimeo') {
      const id = String(ref || '').replace(/[^0-9]/g, '');
      return { src: id ? `https://player.vimeo.com/video/${id}?autoplay=1` : (url || ''), ratio: true, fs: true };
    }
    if (provider === 'peertube') {
      return { src: url || '', ratio: true, fs: true };
    }
    if (provider === 'applemusic') {
      let src = String(url || '');
      if (/^https?:\/\/music\.apple\.com\//i.test(src)) {
        src = src.replace(/^https?:\/\/music\.apple\.com\//i, 'https://embed.music.apple.com/');
      }
      return { src, h: '175px' };
    }
    if (provider === 'tidal') {
      const m = String(ref || '').match(/^tidal:(track|album|playlist|video):([A-Za-z0-9_-]+)/i)
        || String(url || '').match(/tidal\.com\/(?:browse\/)?(track|album|playlist|video)\/([A-Za-z0-9_-]+)/i);
      const kind = m ? (m[1].toLowerCase() + 's') : '';
      const src = m ? `https://embed.tidal.com/${kind}/${m[2]}` : String(url || '');
      const isVid = !!(m && m[1].toLowerCase() === 'video');
      return { src, h: isVid ? undefined : '152px', ratio: isVid };
    }
    if (provider === 'deezer') {
      const m = String(ref || '').match(/^deezer:(track|album|playlist|episode):(\d+)/i)
        || String(url || '').match(/deezer\.com\/(?:[a-z-]+\/)?(track|album|playlist|episode)\/(\d+)/i);
      const src = m ? `https://widget.deezer.com/widget/auto/${m[1].toLowerCase()}/${m[2]}` : String(url || '');
      return { src, h: '152px' };
    }
    if (provider === 'bandcamp') {
      return { src: `https://bandcamp.com/EmbeddedPlayer/url=${encodeURIComponent(url || ref || '')}/size=large/bgcol=faf8f3/linkcol=c2410c/tracklist=false/transparent=true/`, h: '120px' };
    }
    if (provider === 'klonkt') {
      const raw = safeHref(url || ref || '');
      if (raw === '#') return { src: '' };
      const sep = raw.indexOf('?') >= 0 ? '&' : '?';
      const src = /(?:[?&])autoplay=1(?:&|$)/i.test(raw) ? raw : `${raw}${sep}autoplay=1`;
      return { src, h: '260px' };
    }
    return { src: url || '' };
  }
  const VIDEO_PROVIDERS = new Set(['youtube', 'vimeo', 'peertube', 'video']);
  const VISUAL_EMBED_PROVIDERS = new Set(['youtube', 'vimeo', 'peertube', 'video', 'klonkt', 'spotify', 'applemusic', 'bandcamp', 'tidal', 'deezer']);
  const isVideoProvider = (provider) => VIDEO_PROVIDERS.has(String(provider || '').toLowerCase());
  const isVisualProvider = (provider) => {
    const p = String(provider || '').toLowerCase();
    return VISUAL_EMBED_PROVIDERS.has(p) || (IS_TOUCH && p === 'soundcloud');
  };

  // ============================================================
  // 2. Helpers
  // ============================================================
  function fmt(sec) {
    if (!sec || isNaN(sec) || sec < 0) return '0:00';
    const m = Math.floor(sec / 60), s = Math.floor(sec % 60);
    return m + ':' + (s < 10 ? '0' : '') + s;
  }
  // Three ref shapes, the same ones AudioEmbedService.detectProvider produces
  // and the same ones the Klonkt hub uses, so a ref travels between them
  // unchanged:  "<video>" | "<video>?list=<L>" | "list:<L>"
  //
  // ytId answers only "which VIDEO", because that is what a poster thumbnail
  // needs; for a bare playlist there is no video and it returns null.
  function ytId(ref, url) {
    const r = String(ref || '');
    if (r.indexOf('list:') === 0) return null;              // a playlist has no single video
    const bare = r.split('?list=')[0];
    if (/^[A-Za-z0-9_-]{11}$/.test(bare)) return bare;
    const m = (url || '').match(/(?:youtube\.com\/(?:watch\?(?:.*&)?v=|embed\/|shorts\/|live\/)|youtu\.be\/)([A-Za-z0-9_-]{11})/);
    if (m) return m[1];
    return null;  // no blind slice — an invalid ref returns nothing rather than a broken id
  }
  /** The playlist id of a ref (or of the URL it came from), else null. */
  function ytList(ref, url) {
    const r = String(ref || '');
    if (r.indexOf('list:') === 0) return r.slice(5) || null;
    const i = r.indexOf('?list=');
    if (i > 0) return r.slice(i + 6) || null;
    const m = (url || '').match(/[?&](?:amp;)?list=([A-Za-z0-9_-]{10,60})/);
    return m ? m[1] : null;
  }
  /** The /embed/ URL for a ref. A bare playlist embeds as `videoseries`. */
  function ytEmbedSrc(ref, url, query) {
    const base = 'https://www.youtube-nocookie.com/embed/';
    const id = ytId(ref, url);
    const list = ytList(ref, url);
    let src;
    if (!id && list) src = base + 'videoseries?list=' + encodeURIComponent(list);
    else if (id && list) src = base + encodeURIComponent(id) + '?list=' + encodeURIComponent(list);
    else if (id) src = base + encodeURIComponent(id);
    else return null;
    return src + (src.indexOf('?') > 0 ? '&' : '?') + (query || '');
  }
  // Only allow http(s) as href (defense-in-depth against javascript:/data: URIs).
  function safeHref(u) {
    try { const p = new URL(u, location.href); return (p.protocol === 'http:' || p.protocol === 'https:') ? u : '#'; }
    catch (e) { return '#'; }
  }
  const ICON = {
    play: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 4l12 8-12 8z" fill="currentColor"/></svg>',
    pause: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 4h4v16H7zM13 4h4v16h-4z" fill="currentColor"/></svg>',
    volume: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 9v6h4l5 5V4L7 9H3z" fill="currentColor"/><path d="M16 8a5 5 0 010 8" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
    muted: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 9v6h4l5 5V4L7 9H3z" fill="currentColor"/><path d="M16 9l5 6M21 9l-5 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
  };
  const LABEL = {
    youtube: 'YouTube',
    soundcloud: 'SoundCloud',
    spotify: 'Spotify',
    applemusic: 'Apple Music',
    tidal: 'Tidal',
    deezer: 'Deezer',
    vimeo: 'Vimeo',
    peertube: 'PeerTube',
    klonkt: 'Klonkt',
    video: 'Video',
  };

  // Touch / coarse-pointer (phones, most tablets): the custom JS-mounted card is
  // fragile — Safari tracking-protection blocks the platform API scripts AND the
  // poster thumbnails (i.ytimg.com) → a black/blank box. Render the plain, reliable
  // platform iframe directly instead (same approach the News feed uses). The
  // padding-ratio wrapper reserves height on every browser incl. old iOS Safari
  // (no `aspect-ratio` dependency). Desktop keeps the rich custom card.
  const IS_TOUCH = !!(window.matchMedia && window.matchMedia('(hover: none) and (pointer: coarse)').matches);

  function mountPlain(el, provider, ref, url) {
    el.classList.add('pcms-embed-card', 'pcms-embed-card--' + provider, 'pcms-embed-plain');
    el.classList.remove('pcms-embed-loading');
    let html = '';
    if (provider === 'youtube') {
      const src = ytEmbedSrc(ref, url, 'rel=0');
      html = src
        ? '<div class="pcms-embed-ratio"><iframe src="' + escAttr(src) + '" title="YouTube" loading="lazy" frameborder="0" allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture" allowfullscreen></iframe></div>'
        : '<a class="pcms-embed-plain-link" href="' + escAttr(safeHref(url)) + '" target="_blank" rel="noopener">YouTube</a>';
    } else if (provider === 'soundcloud') {
      html = '<iframe class="pcms-embed-plain-frame" style="height:166px" src="https://w.soundcloud.com/player/?url=' + encodeURIComponent(ref || url) + '&color=%23ff5500&visual=false" title="SoundCloud" loading="lazy" frameborder="0" allow="autoplay" scrolling="no"></iframe>';
    } else if (provider === 'spotify') {
      const m = (ref || '').match(/^spotify:(\w+):(\w+)$/);
      const src = m ? 'https://open.spotify.com/embed/' + m[1] + '/' + m[2] : (url || '');
      html = '<iframe class="pcms-embed-plain-frame" style="height:152px" src="' + escAttr(src) + '" title="Spotify" loading="lazy" frameborder="0" allow="encrypted-media"></iframe>';
    } else {
      html = '<a class="pcms-embed-plain-link" href="' + escAttr(safeHref(url)) + '" target="_blank" rel="noopener">' + (LABEL[provider] || provider) + '</a>';
    }
    el.innerHTML = html;
  }

  // ============================================================
  // 3. Card controller — builds the on-brand card + delegates to an adapter
  // ============================================================
  function buildCard(el) {
    const provider = el.dataset.embedProvider;
    const ref = el.dataset.embedRef || '';
    const url = el.dataset.embedUrl || '';
    if (!provider) return;
    if (IS_TOUCH) { mountPlain(el, provider, ref, url); return; }

    el.classList.add('pcms-embed-card', 'pcms-embed-card--' + provider);
    el.classList.remove('pcms-embed-loading');

    // Our player side (registry peer). pause() points to the adapter once
    // mounted; before that it's a no-op.
    let adapter = null;
    const self = { pause() { if (adapter && adapter.pause) { try { adapter.pause(); } catch (e) {} } } };

    // Teardown hook: called by the MutationObserver when this card leaves the
    // DOM (HTMX swap) → clean up the adapter (timers/iframes) + release the registry,
    // so no poll timers or players keep leaking.
    el._pcmsDestroy = function () {
      try { if (adapter && adapter.destroy) adapter.destroy(); } catch (e) {}
      registry().release(self);
    };

    let playing = false;
    let mounted = false;
    let dur = 0;

    // --- Mount the UI (differs per provider type) ---
    const isVideo = provider === 'youtube';
    const custom = provider === 'youtube' || provider === 'soundcloud'; // eigen controls
    // A bare playlist has no video id, and interpolating null gave
    // i.ytimg.com/vi/null/hqdefault.jpg — a 404 painted as the poster.
    const posterId = provider === 'youtube' ? ytId(ref, url) : null;
    const poster = posterId ? `https://i.ytimg.com/vi/${posterId}/hqdefault.jpg` : '';

    el.innerHTML = ''
      + (isVideo
          ? `<div class="pcms-embed-stage"><div class="pcms-embed-mount"></div>`
            + `<button type="button" class="pcms-embed-poster"${poster ? ` style="background-image:url('${poster}')"` : ''} aria-label="Afspelen">`
            + `<span class="pcms-embed-bigplay">${ICON.play}</span></button></div>`
          : `<div class="pcms-embed-audio">`
            + `<button type="button" class="pcms-embed-art" aria-label="Afspelen"><span class="pcms-embed-bigplay">${ICON.play}</span></button>`
            + `<div class="pcms-embed-info"><div class="pcms-embed-title">${LABEL[provider] || provider}</div>`
            + `<div class="pcms-embed-sub"></div></div>`
            + `<div class="pcms-embed-mount"></div></div>`)
      + (custom
          ? `<div class="pcms-embed-bar">`
            + `<button type="button" class="pcms-embed-pp" aria-label="Afspelen/pauzeren">${ICON.play}</button>`
            + `<span class="pcms-embed-cur mono">0:00</span>`
            + `<div class="pcms-embed-seek" role="slider" aria-label="Voortgang" tabindex="0"><div class="pcms-embed-seek-fill"></div></div>`
            + `<span class="pcms-embed-dur mono">0:00</span>`
            + `<button type="button" class="pcms-embed-mute" aria-label="Dempen">${ICON.volume}</button>`
            + `<input type="range" class="pcms-embed-vol" min="0" max="100" value="100" aria-label="Volume">`
            + `<a class="pcms-embed-badge" href="${escAttr(safeHref(url))}" target="_blank" rel="noopener">${LABEL[provider] || provider}</a>`
            + `</div>`
          : `<div class="pcms-embed-frame-badge"><a href="${escAttr(safeHref(url))}" target="_blank" rel="noopener">via ${LABEL[provider] || provider}</a></div>`);

    const mountEl = el.querySelector('.pcms-embed-mount');
    const ppBtn = el.querySelector('.pcms-embed-pp');
    const curEl = el.querySelector('.pcms-embed-cur');
    const durEl = el.querySelector('.pcms-embed-dur');
    const seekEl = el.querySelector('.pcms-embed-seek');
    const seekFill = el.querySelector('.pcms-embed-seek-fill');
    const posterBtn = el.querySelector('.pcms-embed-poster, .pcms-embed-art');
    const subEl = el.querySelector('.pcms-embed-sub');
    const volEl = el.querySelector('.pcms-embed-vol');
    const muteBtn = el.querySelector('.pcms-embed-mute');
    let vol = 100;       // current volume 0-100 (applied to the adapter)
    let preMuteVol = 100;

    function setPlayingUI(on) {
      playing = on;
      el.classList.toggle('is-playing', on);
      if (ppBtn) ppBtn.innerHTML = on ? ICON.pause : ICON.play;
    }
    function setProgress(cur, total) {
      if (total > 0) { dur = total; if (durEl) durEl.textContent = fmt(total); }
      if (curEl) curEl.textContent = fmt(cur);
      if (seekFill && dur > 0) seekFill.style.width = Math.max(0, Math.min(100, (cur / dur) * 100)) + '%';
    }

    const hooks = {
      onReady(meta) {
        el.classList.add('is-ready');
        el.classList.remove('pcms-embed-busy');
        if (meta && meta.title && subEl) subEl.textContent = meta.title;
        if (meta && meta.artwork) {
          const art = el.querySelector('.pcms-embed-art');
          if (art) { art.style.backgroundImage = `url('${meta.artwork}')`; art.classList.add('has-art'); }
        }
        if (meta && meta.duration) setProgress(0, meta.duration);
      },
      onPlay() { setPlayingUI(true); registry().setActive(self); },
      onPause() { setPlayingUI(false); },
      onEnded() { setPlayingUI(false); setProgress(0, dur); registry().release(self); },
      onProgress(cur, total) { setProgress(cur, total); },
    };

    // API blocked/unreachable → plain platform iframe (graceful degradation).
    // Mutual exclusion for this fallback runs via the blur heuristic
    // (audio-player.js), because the card never gets .is-mounted.
    function renderFallback() {
      const fb = fallbackIframe(provider, ref, url);
      if (!fb.src) { el.classList.remove('pcms-embed-busy'); el.classList.add('pcms-embed-error'); return; }
      const iframe = document.createElement('iframe');
      iframe.src = fb.src;
      iframe.loading = 'lazy';
      iframe.title = LABEL[provider] || provider;
      iframe.setAttribute('allow', 'autoplay; encrypted-media; clipboard-write; picture-in-picture; fullscreen');
      if (fb.fs) iframe.allowFullscreen = true;
      iframe.style.cssText = fb.ratio
        ? 'width:100%;aspect-ratio:16/9;border:0;display:block;'
        : 'width:100%;height:' + (fb.h || '152px') + ';border:0;display:block;';
      el.classList.remove('is-mounted', 'pcms-embed-busy');
      el.classList.add('pcms-embed-fallback');
      el.innerHTML = '';
      el.appendChild(iframe);

      // Mutual exclusion also for the fallback iframe. A cross-origin iframe
      // cannot be paused via an API, so 'pause' = reload WITHOUT
      // autoplay (= stops the audio, player stays visible/restartable).
      // We register it as active: now (= user starts the embed) the
      // site player/other embeds pause; and when the site player starts later,
      // the registry pauses this fallback.
      self.pause = function () {
        try {
          const noAuto = fb.src
            .replace(/([?&])(?:autoplay=1|auto_play=true)(&|$)/gi, '$1')
            .replace(/[?&]$/, '');
          if (iframe.src === noAuto) {
            // src ongewijzigd (bv. Spotify zonder autoplay) → forceer een reload
            iframe.src = 'about:blank';
            setTimeout(() => { try { iframe.src = noAuto; } catch (e) {} }, 30);
          } else {
            iframe.src = noAuto;
          }
        } catch (e) {}
      };
      registry().setActive(self);
    }

    // First interaction → mount the adapter + play. The button toggles after that.
    async function ensureMountedAndPlay() {
      if (mounted) { if (adapter) adapter.play(); return; }
      mounted = true;
      // Spotify: their player cannot be skinned (controls-only) and the
      // iFrame API bundle often fails to initialise in practice (CDN-gating/503)
      // → don't wait for the API, show the plain Spotify iframe immediately.
      if (provider === 'spotify') { renderFallback(); return; }
      el.classList.add('pcms-embed-busy');
      try {
        adapter = await MOUNTERS[provider](mountEl, { ref, url }, hooks);
        if (el._pcmsApplyVol) el._pcmsApplyVol();  // onthouden volume toepassen
        // is-mounted: CSS hides the poster (video) or Spotify facade and
        // shows the real player. For SoundCloud our card+bar stays visible and
        // the (functional) iframe remains hidden off-screen.
        el.classList.add('is-mounted');
        adapter.play();
      } catch (err) {
        console.warn('[pcms-embed] API unavailable, falling back to plain iframe', provider, err);
        renderFallback();
      }
    }

    if (posterBtn) posterBtn.addEventListener('click', ensureMountedAndPlay);
    if (ppBtn) ppBtn.addEventListener('click', () => {
      if (!mounted) return ensureMountedAndPlay();
      if (playing) { adapter && adapter.pause(); } else { adapter && adapter.play(); }
    });
    if (seekEl) seekEl.addEventListener('click', (e) => {
      if (!adapter || !adapter.seek || !dur) return;
      const rect = seekEl.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
      adapter.seek(ratio * dur);
    });
    // Volume: slider sets vol (0-100) and applies it to the adapter (YT/SC support
    // setVolume). The value is remembered and reapplied after mounting.
    function applyVol() {
      if (adapter && adapter.setVolume) { try { adapter.setVolume(vol); } catch (e) {} }
      if (muteBtn) muteBtn.innerHTML = vol === 0 ? ICON.muted : ICON.volume;
      if (volEl && String(volEl.value) !== String(vol)) volEl.value = vol;
      el.classList.toggle('is-muted', vol === 0);
    }
    if (volEl) volEl.addEventListener('input', () => { vol = parseInt(volEl.value, 10) || 0; if (vol > 0) preMuteVol = vol; applyVol(); });
    if (muteBtn) muteBtn.addEventListener('click', () => {
      if (vol > 0) { preMuteVol = vol; vol = 0; } else { vol = preMuteVol || 100; }
      applyVol();
    });
    el._pcmsApplyVol = applyVol;  // called by ensureMountedAndPlay after mount
  }

  function escAttr(s) {
    return String(s || '').replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }

  // ============================================================
  // 4. Adapters — normalise the 3 very different APIs to one common shape.
  //    Each mounter returns { play, pause, seek } and calls hooks with
  //    seconds (units are normalised here).
  // ============================================================
  const MOUNTERS = {
    // ---- YouTube: IFrame Player API (eigen controls in post-kaart, native controls in centrale speler) ----
    async youtube(mountEl, { ref, url, nativeControls }, hooks) {
      const YT = await ytApi();
      const id = ytId(ref, url);
      const list = ytList(ref, url);
      if (!id && !list) throw new Error('YT invalid ref');
      const host = document.createElement('div');
      host.style.cssText = 'width:100%;height:100%;';
      mountEl.replaceChildren(host);
      return new Promise((resolve, reject) => {
        let pollTimer = null;
        let endTimer = null;       // see onStateChange: a list "ends" between items
        let readyTimer = null;
        let settled = false;
        const player = new YT.Player(host, {
          // With a video AND a list, `list` makes the player continue into the
          // playlist after this song. Without a video it is the playlist
          // itself, and then listType says so -- videoId must stay absent, or
          // the API loads that one video and forgets the list.
          ...(id ? { videoId: id } : {}),
          host: 'https://www.youtube-nocookie.com',
          playerVars: {
            controls: nativeControls ? 1 : 0,
            autoplay: nativeControls ? 1 : 0,
            modestbranding: 1,
            rel: 0,
            playsinline: 1,
            fs: nativeControls ? 1 : 0,
            disablekb: nativeControls ? 0 : 1,
            iv_load_policy: 3,
            origin: window.location.origin,
            ...(list ? (id ? { list } : { list, listType: 'playlist' }) : {}),
          },
          events: {
            onReady() {
              if (settled) return;
              settled = true;
              if (readyTimer) { clearTimeout(readyTimer); readyTimer = null; }
              let d = 0; try { d = player.getDuration() || 0; } catch (e) {}
              hooks.onReady({ duration: d });
              resolve({
                play() { try { player.playVideo(); } catch (e) {} },
                pause() { try { player.pauseVideo(); } catch (e) {} },
                seek(sec) { try { player.seekTo(sec, true); } catch (e) {} },
                setVolume(pct) { try { if (pct <= 0) player.mute(); else { player.unMute(); player.setVolume(pct); } } catch (e) {} },
                destroy() {
                  if (readyTimer) { clearTimeout(readyTimer); readyTimer = null; }
                  if (pollTimer) { clearInterval(pollTimer); pollTimer = null; }
                  if (endTimer) { clearTimeout(endTimer); endTimer = null; }
                  try { player.destroy(); } catch (e) {}
                  mountEl.replaceChildren();
                },
              });
            },
            onStateChange(e) {
              // -1 unstarted, 0 ended, 1 playing, 2 paused, 3 buffering, 5 cued
              if (e.data === 1) {
                // A next playlist item started, so the pending "it is over" was
                // false alarm.
                if (endTimer) { clearTimeout(endTimer); endTimer = null; }
                hooks.onPlay();
                if (!pollTimer) pollTimer = setInterval(() => {
                  try { hooks.onProgress(player.getCurrentTime() || 0, player.getDuration() || 0); } catch (e) {}
                }, 250);
              } else if (e.data === 2) {
                hooks.onPause();
                if (pollTimer) { clearInterval(pollTimer); pollTimer = null; }
              } else if (e.data === 0) {
                if (pollTimer) { clearInterval(pollTimer); pollTimer = null; }
                // INSIDE a playlist, YouTube reports "ended" between every two
                // songs as well. Firing onEnded there hands the queue on after
                // song one and cuts the album off. So on a list we wait, and
                // only a silence that is not interrupted by the next song
                // counts as the end. Same rule as the hub (2.5s).
                if (list) {
                  if (!endTimer) endTimer = setTimeout(() => { endTimer = null; hooks.onEnded(); }, 2500);
                } else {
                  hooks.onEnded();
                }
              }
            },
            onError() {
              if (!settled) {
                settled = true;
                if (readyTimer) { clearTimeout(readyTimer); readyTimer = null; }
                try { player.destroy(); } catch (e) {}
                reject(new Error('YT error'));
              }
            },
          },
        });
        readyTimer = setTimeout(() => {
          if (settled) return;
          settled = true;
          readyTimer = null;
          try { player.destroy(); } catch (e) {}
          reject(new Error('YT ready timeout'));
        }, 5000);
      });
    },

    // ---- SoundCloud: Widget API, visual=false, custom controls ----
    async soundcloud(mountEl, { ref, url }, hooks) {
      const SC = await scApi();
      // Build the iframe ourselves (bare bar) and then attach SC.Widget to it.
      const iframe = document.createElement('iframe');
      iframe.allow = 'autoplay';
      iframe.title = 'SoundCloud';
      const params = new URLSearchParams({
        url: ref || url, visual: 'false', auto_play: 'false', hide_related: 'true',
        show_comments: 'false', show_user: 'false', show_teaser: 'false',
        sharing: 'false', buy: 'false', download: 'false', show_artwork: 'true',
        single_active: 'true', color: 'ff5500',
      });
      iframe.src = 'https://w.soundcloud.com/player/?' + params.toString();
      mountEl.appendChild(iframe);
      const widget = SC.Widget(iframe);
      const E = SC.Widget.Events;
      return new Promise((resolve, reject) => {
        let resolved = false;
        widget.bind(E.READY, () => {
          widget.getCurrentSound((sound) => {
            const meta = sound ? {
              title: sound.title || '',
              artwork: (sound.artwork_url || (sound.user && sound.user.avatar_url) || '').replace('-large', '-t300x300'),
            } : {};
            widget.getDuration((ms) => { meta.duration = (ms || 0) / 1000; hooks.onReady(meta); });
          });
          resolved = true;
          resolve({
            play() { widget.play(); },
            pause() { widget.pause(); },
            seek(sec) { widget.seekTo(sec * 1000); },
            setVolume(pct) { try { widget.setVolume(pct); } catch (e) {} },
            destroy() {
              try { ['READY', 'PLAY', 'PAUSE', 'FINISH', 'PLAY_PROGRESS', 'ERROR'].forEach((k) => E[k] && widget.unbind(E[k])); } catch (e) {}
              try { iframe.remove(); } catch (e) {}
            },
          });
        });
        widget.bind(E.PLAY, () => hooks.onPlay());
        widget.bind(E.PAUSE, () => hooks.onPause());
        widget.bind(E.FINISH, () => hooks.onEnded());
        widget.bind(E.PLAY_PROGRESS, (d) => {
          hooks.onProgress((d.currentPosition || 0) / 1000, 0);
        });
        widget.bind(E.ERROR, () => { if (!resolved) reject(new Error('SC error')); });
        setTimeout(() => { if (!resolved) reject(new Error('SC timeout')); }, 12000);
      });
    },

    // ---- Spotify: iFrame API — controls + our frame; no custom skin ----
    async spotify(mountEl, { ref, url }, hooks) {
      const IFrameAPI = await spotifyApi();
      const uri = ref || url;
      return new Promise((resolve, reject) => {
        let lastPaused = true, resolved = false;
        IFrameAPI.createController(mountEl, { uri, width: '100%', height: 152 }, (controller) => {
          controller.addListener('ready', () => {
            hooks.onReady({});
            resolved = true;
            resolve({
              play() { try { controller.resume(); } catch (e) { try { controller.play(); } catch (e2) {} } },
              pause() { try { controller.pause(); } catch (e) {} },
              seek(sec) { try { controller.seek(sec); } catch (e) {} },
              destroy() { try { controller.destroy(); } catch (e) {} },
            });
          });
          controller.addListener('playback_update', (e) => {
            const d = e && e.data ? e.data : {};
            hooks.onProgress((d.position || 0) / 1000, (d.duration || 0) / 1000);
            // No reliable 'ended' event from Spotify; we treat every
            // isPaused transition as play/pause. End = just a pause (the bar
            // stays at the end position rather than misleadingly jumping to 0).
            if (d.isPaused === false && lastPaused) { lastPaused = false; hooks.onPlay(); }
            else if (d.isPaused === true && !lastPaused) { lastPaused = true; hooks.onPause(); }
          });
        });
        setTimeout(() => { if (!resolved) reject(new Error('Spotify timeout')); }, 12000);
      });
    },

    // ---- Directe HTML5-video (o.a. PeerTube/spectra.video MP4 via /hub/audio) ----
    async video(mountEl, { url, cover, hls }, hooks) {
      if (!url) throw new Error('no video url');
      const v = document.createElement('video');
      v.controls = true;
      v.playsInline = true;
      v.setAttribute('playsinline', '');
      v.preload = 'metadata';
      if (cover) v.poster = cover;
      v.style.cssText = 'width:100%;height:100%;object-fit:contain;background:#000;display:block;';
      // Een PeerTube-video: Safari leest dit bestand eerst helemaal uit, maar speelt
      // dezelfde bytes meteen als HLS. Gaat dat mis, dan alsnog het bestand.
      if (hls && v.canPlayType('application/vnd.apple.mpegurl')) {
        v.addEventListener('error', () => { const again = !v.paused; v.src = url; if (again) v.play().catch(() => {}); }, { once: true });
        v.src = url + '&hls=1';
      } else v.src = url;
      mountEl.replaceChildren(v);

      const notifyReady = () => {
        const d = Number.isFinite(v.duration) && v.duration > 0 ? v.duration : 0;
        hooks.onReady({ duration: d });
      };
      const onPlay = () => hooks.onPlay();
      const onPause = () => hooks.onPause();
      const onEnded = () => hooks.onEnded();
      const onTime = () => {
        const d = Number.isFinite(v.duration) && v.duration > 0 ? v.duration : 0;
        hooks.onProgress(v.currentTime || 0, d);
      };
      v.addEventListener('loadedmetadata', notifyReady);
      v.addEventListener('durationchange', notifyReady);
      v.addEventListener('play', onPlay);
      v.addEventListener('pause', onPause);
      v.addEventListener('ended', onEnded);
      v.addEventListener('timeupdate', onTime);
      hooks.onReady({ duration: 0 });
      return {
        play() {
          try {
            const p = v.play();
            if (p && typeof p.catch === 'function') p.catch(() => {});
          } catch (e) {}
        },
        pause() { try { v.pause(); } catch (e) {} },
        seek(sec) { try { v.currentTime = Math.max(0, Number(sec) || 0); } catch (e) {} },
        setVolume(pct) {
          const n = Math.max(0, Math.min(100, Number(pct) || 0));
          try {
            v.muted = n <= 0;
            if (n > 0) v.volume = n / 100;
          } catch (e) {}
        },
        destroy() {
          v.removeEventListener('loadedmetadata', notifyReady);
          v.removeEventListener('durationchange', notifyReady);
          v.removeEventListener('play', onPlay);
          v.removeEventListener('pause', onPause);
          v.removeEventListener('ended', onEnded);
          v.removeEventListener('timeupdate', onTime);
          try { v.pause(); v.removeAttribute('src'); v.load(); } catch (e) {}
          mountEl.replaceChildren();
        },
      };
    },
  };

  // ============================================================
  // 5. Scan + HTMX/DOM-mutation-aware (the site partially navigates via HTMX swaps)
  // ============================================================
  function scan(root) {
    (root || document).querySelectorAll('.folio-embed[data-embed-provider]').forEach((el) => {
      if (el.dataset.embedInit) return;
      el.dataset.embedInit = '1';
      try { buildCard(el); } catch (e) { console.error('[pcms-embed] buildCard failed', e); }
    });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => scan(document));
  } else {
    scan(document);
  }
  // HTMX replaces #pcms-main on internal navigation → rescan.
  document.body.addEventListener('htmx:afterSwap', (e) => scan(e.target || document));
  document.body.addEventListener('htmx:load', (e) => scan(e.target || document));

  // Teardown on DOM removal (HTMX replaces #pcms-main innerHTML, or an SPA-like
  // swap). Without this, YouTube poll timers + adapters/iframes linger when
  // navigating away while an embed is playing → CPU/memory leak that accumulates
  // per navigation. We call el._pcmsDestroy() for every card that truly leaves the document.
  const teardownObserver = new MutationObserver((muts) => {
    for (const m of muts) {
      m.removedNodes.forEach((node) => {
        if (node.nodeType !== 1) return;
        const cards = [];
        if (node.matches && node.matches('.folio-embed[data-embed-init]')) cards.push(node);
        if (node.querySelectorAll) node.querySelectorAll('.folio-embed[data-embed-init]').forEach((c) => cards.push(c));
        cards.forEach((c) => {
          if (typeof c._pcmsDestroy === 'function' && !document.contains(c)) {
            try { c._pcmsDestroy(); } catch (e) {}
          }
        });
      });
    }
  });
  try { teardownObserver.observe(document.body, { childList: true, subtree: true }); } catch (e) {}

  /**
   * Monteer een embed (YouTube/SoundCloud/Spotify of iframe-terugval) in een
   * opgegeven container voor de centrale Klonkt-speler.
   */
  async function mount(mountEl, { provider, ref, url, cover, hls }, hooks = {}) {
    const p = String(provider || '').toLowerCase();
    const safeHooks = {
      onReady: hooks.onReady || (() => {}),
      onPlay: hooks.onPlay || (() => {}),
      onPause: hooks.onPause || (() => {}),
      onEnded: hooks.onEnded || (() => {}),
      onProgress: hooks.onProgress || (() => {}),
    };
    const mountFallback = () => {
      const fb = fallbackIframe(p, ref, url);
      if (!fb.src) throw new Error('no embed url');
      const iframe = document.createElement('iframe');
      iframe.src = fb.src;
      iframe.title = LABEL[p] || p;
      iframe.setAttribute('allow', 'autoplay; encrypted-media; clipboard-write; picture-in-picture; fullscreen');
      if (fb.fs) iframe.allowFullscreen = true;
      iframe.style.cssText = 'width:100%;height:100%;border:0;display:block;';
      mountEl.replaceChildren(iframe);
      safeHooks.onReady({});
      safeHooks.onPlay();
      let paused = false;
      const reloadPaused = () => {
        try {
          const noAuto = fb.src
            .replace(/([?&])(?:autoplay=1|auto_play=true)(&|$)/gi, '$1')
            .replace(/[?&]$/, '');
          iframe.src = 'about:blank';
          setTimeout(() => { try { iframe.src = noAuto; } catch (e) {} }, 30);
        } catch (e) {}
      };
      return {
        provider: p,
        isFallback: true,
        isVideo: isVideoProvider(p),
        play() {
          if (!paused) { safeHooks.onPlay(); return; }
          paused = false;
          try { iframe.src = fb.src; safeHooks.onPlay(); } catch (e) {}
        },
        pause() { paused = true; reloadPaused(); safeHooks.onPause(); },
        destroy() { try { iframe.src = 'about:blank'; } catch (e) {} mountEl.replaceChildren(); },
      };
    };

    if (!MOUNTERS[p] || (p !== 'video' && (p === 'spotify' || IS_TOUCH))) {
      return mountFallback();
    }
    try {
      const adapter = await MOUNTERS[p](mountEl, { ref, url, cover, hls, nativeControls: true }, safeHooks);
      return {
        ...adapter,
        provider: p,
        isFallback: false,
        isVideo: isVideoProvider(p),
      };
    } catch (err) {
      console.warn('[pcms-embed] API fallback in speler', p, err);
      mountEl.replaceChildren();
      return mountFallback();
    }
  }

  window.pcmsEmbedPlayer = { scan, registry, mount, isVideoProvider, isVisualProvider };
})();
