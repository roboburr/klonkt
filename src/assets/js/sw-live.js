/*
 * De live-hub in de service worker (shaer-1lt4), alleen voor de Krant.
 *
 * Berichten en Connect komen hier niet: hun staat (open gesprek, concepten,
 * uitgeklapte draden) hoort bij de pagina, en die ververst ze zelf. Een hub is
 * er alleen waar iets over tabbladen heen moet, zoals hier.
 *
 * Een open dashboard hoort over zijn eigen WebSocket dat de Krant veranderde,
 * en wat er per item gebeurde. Het vraagt hier of dat voor zijn weergave telt.
 * Twee dingen gebeuren hier en niet in de pagina:
 *
 * - RELEVANTIE: een nieuwe post van iemand anders telt niet voor een Krant die
 *   op een account gefilterd is, een post zonder geluid niet voor het filter
 *   Audio, een like op een item dat niet in beeld is niet voor wie bladert.
 *   Dan wordt het vak niet opgehaald.
 * - EEN KEER OPHALEN: tabbladen met dezelfde weergave vragen hetzelfde vak bij
 *   dezelfde revisie. Het eerste verzoek haalt het op; de rest krijgt een kopie
 *   via de fetch hieronder.
 *
 * Wat NIET hier zit: of de pagina het item nu toont of achter een pil houdt.
 * Dat hangt af van scrollen, focus en spelende media, en die kent alleen de
 * pagina. Een worker die stilvalt verliest ook niets: elke vraag brengt zijn
 * eigen weergave mee, en de afspraak is kort genoeg om opnieuw te beginnen.
 *
 * Bij twijfel is het antwoord ja. Een overbodige ophaalbeurt kost een verzoek;
 * een gemiste kost een Krant die achterloopt.
 */
(function (scope) {
  'use strict';

  var FRESH_MS = 15000;
  var prefetched = new Map();   // url + '\n' + revisie -> { at, response }

  function feedRelevant(view, events, overflow) {
    if (overflow || !Array.isArray(events) || !events.length) return true;
    view = view || {};
    var shown = new Set(Array.isArray(view.keys) ? view.keys : []);
    var offset = Number(view.offset) || 0;
    var filter = view.filter || 'latest';
    return events.some(function (event) {
      if (!event || typeof event !== 'object') return true;
      if (event.kind === 'change' || event.kind === 'remove') return shown.has(event.id);
      if (event.kind === 'reaction') return shown.has(event.id) || (filter === 'likes' && !offset);
      if (event.kind !== 'post') return true;
      // Bladeren blijft staan: een nieuwe post schuift de oudere pagina's niet op.
      if (offset > 0) return false;
      if (view.actor && event.author !== view.actor) return false;
      var media = Array.isArray(event.media) ? event.media : [];
      if (filter === 'audio' || filter === 'video') return media.indexOf(filter) >= 0;
      if (filter === 'post') return media.indexOf('audio') < 0 && media.indexOf('video') < 0;
      if (filter === 'likes' || filter === 'yesterday') return false;
      return true;
    });
  }

  function sweep(now) {
    prefetched.forEach(function (entry, key) {
      if (now - entry.at > FRESH_MS) prefetched.delete(key);
    });
  }

  function prefetch(url, target, revision) {
    var now = Date.now();
    sweep(now);
    var key = url + '\n' + revision;
    var entry = prefetched.get(key);
    if (entry) return entry.response;
    var response = fetch(url, {
      credentials: 'same-origin', cache: 'no-store',
      headers: { 'HX-Request': 'true', 'HX-Target': target, 'X-Klonkt-Live': '1' },
    }).then(function (res) {
      if (!res.ok) prefetched.delete(key);
      return res;
    }, function (err) {
      prefetched.delete(key);
      throw err;
    });
    prefetched.set(key, { at: now, response: response });
    return response;
  }

  function sameOrigin(raw) {
    try {
      var url = new URL(raw, scope.location.origin);
      return url.origin === scope.location.origin ? url.href : null;
    } catch (err) { return null; }
  }

  scope.addEventListener('message', function (event) {
    var data = event.data;
    var port = event.ports && event.ports[0];
    if (!data || data.klonkt !== 'live-hub' || !port) return;
    var url = sameOrigin(data.url);
    var revision = Number(data.revision);
    if (data.pane !== 'feed' || !url || !Number.isSafeInteger(revision) || typeof data.target !== 'string') {
      port.postMessage({ relevant: true });
      return;
    }
    if (!feedRelevant(data.view, data.events, data.overflow)) {
      port.postMessage({ relevant: false });
      return;
    }
    var done = prefetch(url, data.target, revision).catch(function () { /* de pagina haalt het zelf */ });
    port.postMessage({ relevant: true });
    if (event.waitUntil) event.waitUntil(done);
  });

  // Alleen een live-verzoek MET revisie, en alleen als er voor precies die URL
  // en revisie iets klaarligt. Al het andere gaat ongemoeid naar het netwerk.
  scope.addEventListener('fetch', function (event) {
    var request = event.request;
    if (request.method !== 'GET' || request.headers.get('X-Klonkt-Live') !== '1') return;
    var revision = request.headers.get('X-Klonkt-Live-Rev');
    if (!revision) return;
    var entry = prefetched.get(request.url + '\n' + revision);
    if (!entry || Date.now() - entry.at > FRESH_MS) return;
    event.respondWith(entry.response.then(function (res) {
      if (!res.ok) throw new Error('niet ok');
      return res.clone();
    }).catch(function () { return fetch(request); }));
  });

  scope.klonktLiveHub = { feedRelevant: feedRelevant };
})(self);
