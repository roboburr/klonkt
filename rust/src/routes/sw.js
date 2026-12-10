
const CACHE_VERSION = 'pcms-v22-' + new Date().toISOString().split('T')[0];
self.addEventListener('install', e => {
  e.waitUntil(caches.open(CACHE_VERSION).then(c => c.addAll(['/'])));
  self.skipWaiting();
});
self.addEventListener('activate', e => {
  e.waitUntil(caches.keys().then(keys => Promise.all(
    keys.filter(k => k !== CACHE_VERSION).map(k => caches.delete(k))
  )));
  self.clients.claim();
});
// ONLY intercept navigations (HTML pages) for an offline fallback.
// Do NOT touch images, CSS, JS or /media — let the browser handle those natively.
// Otherwise a failed network fetch could fall back to an empty cache match
// (undefined) and "break" an image on a normal refresh (hard reload bypasses
// the SW, which is why that case worked fine).
self.addEventListener('fetch', e => {
  if (e.request.method !== 'GET') return;
  if (e.request.mode !== 'navigate') return; // page loads only
  // Same-origin ONLY. A cross-origin navigate request is an <iframe> embed
  // (YouTube/Spotify/SoundCloud …) — routing those through the SW yields an
  // opaque/altered response the iframe cannot render → blank embeds in the
  // installed PWA (which is always SW-controlled). Let the browser load them.
  try { if (new URL(e.request.url).origin !== self.location.origin) return; } catch (err) { return; }
  e.respondWith(
    // { cache: 'no-store' }: go to the network for the page, bypassing the browser's
    // HTTP cache, so an online visitor ALWAYS gets the fresh site and never a
    // heuristically-cached copy served through the SW. The cache is only a
    // last-resort offline fallback (the .catch below).
    fetch(e.request, { cache: 'no-store' }).then(resp => {
      // Network-first: always serve fresh when online. Also refresh the '/' offline
      // fallback with the homepage we just served, so a later cold start on a flaky or
      // offline connection no longer shows the stale install-time snapshot ("old data
      // on first PWA load").
      try {
        if (resp && resp.ok && new URL(e.request.url).pathname === '/') {
          const copy = resp.clone();
          e.waitUntil(caches.open(CACHE_VERSION).then(c => c.put('/', copy)).catch(() => {}));
        }
      } catch (err) { /* ignore cache refresh failures */ }
      return resp;
    }).catch(() => caches.match('/').then(r => r || Response.error()))
  );
});
// Web push (docs/webpush-design.md): payload is JSON {type,title,body,url},
// encrypted end-to-end to this browser (RFC 8291). Show it; click opens url.
self.addEventListener('push', e => {
  let d = {};
  try { d = e.data ? e.data.json() : {}; } catch (err) { /* non-JSON push */ }
  const title = d.title || 'Klonkt';
  e.waitUntil(Promise.all([
    self.registration.showNotification(title, {
      body: d.body || '',
      icon: '/favicon.svg',
      badge: '/favicon.svg',
      tag: d.type ? ('klonkt-' + d.type) : undefined,   // collapse same-type bursts
      data: { url: d.url || '/' },
    }),
    // Wek ook een pagina die al openstaat. De push IS het teken dat er iets
    // veranderd is, dus een aparte live-verbinding ernaast zou hetzelfde nog
    // eens doen -- en die tweede zou alleen werken zolang de app open is,
    // terwijl dit kanaal er ook is als hij dicht is. Een kanaal, twee doelen.
    self.clients.matchAll({ type: 'window', includeUncontrolled: true })
      .then(list => { for (const c of list) c.postMessage({ klonkt: 'push', type: d.type || null }); })
      .catch(() => { /* geen open venster: niets te wekken */ }),
  ]));
});
self.addEventListener('notificationclick', e => {
  e.notification.close();
  const url = (e.notification.data && e.notification.data.url) || '/';
  e.waitUntil(clients.matchAll({ type: 'window', includeUncontrolled: true }).then(list => {
    for (const c of list) {
      if (new URL(c.url).origin === self.location.origin && 'focus' in c) { c.navigate(url); return c.focus(); }
    }
    return clients.openWindow(url);
  }));
});
  