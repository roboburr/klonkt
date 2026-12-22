// Gebruik de lokale AV1-versie alleen zodra die beschikbaar is en de browser
// AV1 met AAC kan spelen. De oorspronkelijke upload blijft de terugval.
(() => {
  const codec = 'video/mp4; codecs="av01.0.08M.08, mp4a.40.2"';
  const support = document.createElement('video').canPlayType(codec);
  if (support !== 'probably' && support !== 'maybe') return;

  const checks = new Map();
  const attempts = new WeakMap();

  function available(url) {
    if (checks.has(url)) return checks.get(url);
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 5000);
    const check = fetch(url, {
      method: 'HEAD', credentials: 'same-origin', cache: 'no-store',
      redirect: 'error', signal: controller.signal,
    }).then(response => response.ok &&
      response.headers.get('X-Klonkt-Video-Codec') === 'av1' &&
      response.headers.get('Content-Type')?.split(';')[0].trim().toLowerCase() === 'video/mp4'
    ).catch(() => false).finally(() => clearTimeout(timeout));
    checks.set(url, check);
    // Een nog niet gemaakte variant mag later bij een nieuw bericht opnieuw
    // gecontroleerd worden. Een aanwezige variant delen de video's op de pagina.
    check.then(ok => { if (!ok) checks.delete(url); });
    return check;
  }

  function canSwitch(video) {
    return video.isConnected && !video.srcObject && video.paused &&
      !video.seeking && video.currentTime === 0 && video.played.length === 0;
  }

  function tryVariant(video) {
    const source = video.getAttribute('src');
    const previous = attempts.get(video);
    if (previous && (source === previous.source || source === previous.variant)) return;
    previous?.cleanup?.();
    const attempt = { source };
    attempts.set(video, attempt);
    if (!source || !canSwitch(video)) return;

    let variant;
    try { variant = new URL(source, document.baseURI); } catch { return; }
    if (variant.origin !== location.origin || variant.username || variant.password ||
        !variant.pathname.startsWith('/media/') || variant.searchParams.has('av1')) return;
    variant.searchParams.set('av1', '1');
    attempt.variant = variant.href;
    const probe = new URL(variant);
    probe.hash = '';

    available(probe.href).then(ok => {
      // Een HTMX-wissel, nieuwe bron of inmiddels gestarte video laten we met rust.
      if (!ok || attempts.get(video) !== attempt || video.getAttribute('src') !== source || !canSwitch(video)) return;
      function fallback() {
        if (attempts.get(video) !== attempt || video.getAttribute('src') !== attempt.variant) return;
        checks.delete(probe.href);
        const position = Number.isFinite(video.currentTime) ? video.currentTime : 0;
        const playing = !video.paused;
        // Als de variant tijdens het spelen faalde, herstel ook de positie
        // zodra de oorspronkelijke upload weer metadata heeft.
        if (position > 0 || playing) {
          function restore() {
            if (video.getAttribute('src') !== source) return;
            if (position > 0) video.currentTime = Number.isFinite(video.duration) ? Math.min(position, video.duration) : position;
            if (playing) video.play().catch(() => {});
          }
          video.addEventListener('loadedmetadata', restore, { once: true });
          attempt.cleanup = () => video.removeEventListener('loadedmetadata', restore);
        }
        video.setAttribute('src', source);
      }
      video.addEventListener('error', fallback, { once: true });
      attempt.cleanup = () => video.removeEventListener('error', fallback);
      video.setAttribute('src', attempt.variant);
    });
  }

  function scan(node) {
    if (node instanceof HTMLVideoElement) tryVariant(node);
    node.querySelectorAll?.('video[src]').forEach(tryVariant);
  }
  scan(document);
  new MutationObserver(records => {
    for (const record of records) {
      if (record.type === 'attributes') {
        if (record.target instanceof HTMLVideoElement) tryVariant(record.target);
      } else {
        record.addedNodes.forEach(scan);
      }
    }
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['src'] });
})();
