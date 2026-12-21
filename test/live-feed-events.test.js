// De Krant per item (shaer-1lt4): de server zegt wat er gebeurde, de service
// worker beslist of het in een open weergave hoort en haalt een vak een keer op.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

process.env.DATABASE_PATH = ':memory:';
const { default: db, initializeDatabase } = await import('../src/config/database.js');
const { liveEvents, liveEventSeq, pruneLiveEvents, dashboardFeedTopic, LIVE_EVENT_LIMIT } = await import('../src/services/LiveState.js');

initializeDatabase();
const topic = dashboardFeedTopic('owner');
const timeline = db.prepare('INSERT INTO ap_timeline (slug, id, author_uri, media_json) VALUES (?, ?, ?, ?)');

test('elke Krant-wijziging laat een gebeurtenis achter, per site', () => {
  const since = liveEventSeq(db);
  timeline.run('owner', 'https://remote.test/a', 'https://remote.test/alice',
    JSON.stringify([{ type: 'audio/mpeg', url: 'https://remote.test/a.mp3' }, { type: 'image/png' }, 'kapot', { type: 'zonder-slash' }]));
  timeline.run('elders', 'https://remote.test/b', 'https://remote.test/bob', null);
  db.prepare("UPDATE ap_timeline SET content = 'nieuw' WHERE id = 'https://remote.test/a'").run();
  db.prepare("INSERT INTO ap_my_reactions (site_slug, target_uri, kind) VALUES ('owner', 'https://remote.test/a', 'like')").run();
  db.prepare("DELETE FROM ap_timeline WHERE id = 'https://remote.test/a'").run();
  const { events, seq, overflow } = liveEvents(db, topic, since);
  assert.equal(overflow, false);
  assert.equal(seq, liveEventSeq(db));
  assert.deepEqual(events, [
    { kind: 'post', id: 'https://remote.test/a', author: 'https://remote.test/alice', media: ['audio', 'image'] },
    { kind: 'change', id: 'https://remote.test/a' },
    { kind: 'reaction', id: 'https://remote.test/a' },
    { kind: 'remove', id: 'https://remote.test/a' },
  ]);
  assert.deepEqual(liveEvents(db, dashboardFeedTopic('elders'), since).events.map(e => e.kind), ['post']);
  assert.deepEqual(liveEvents(db, topic, seq).events, [], 'na de cursor is er niets meer');
});

test('te veel tegelijk is overflow, met de cursor voorbij de stapel', () => {
  const since = liveEventSeq(db);
  db.transaction(() => {
    for (let i = 0; i <= LIVE_EVENT_LIMIT; i++) timeline.run('owner', 'https://remote.test/burst/' + i, 'https://remote.test/alice', null);
  })();
  const result = liveEvents(db, topic, since);
  assert.equal(result.overflow, true);
  assert.deepEqual(result.events, []);
  assert.equal(result.seq, liveEventSeq(db));
});

test('oude gebeurtenissen verdwijnen; de teller blijft', () => {
  db.prepare('UPDATE live_events SET at = at - 3600').run();
  pruneLiveEvents(db);
  assert.equal(db.prepare('SELECT count(*) FROM live_events').pluck().get(), 0);
  const before = liveEventSeq(db);
  timeline.run('owner', 'https://remote.test/na', 'https://remote.test/alice', null);
  assert.equal(liveEvents(db, topic, 0).events.length, 1);
  assert.ok(db.prepare('SELECT max(seq) FROM live_events').pluck().get() > before - 1);
});

function loadHub(fetchImpl) {
  const listeners = {};
  const scope = {
    location: { origin: 'https://site.test' },
    addEventListener: (type, fn) => { listeners[type] = fn; },
  };
  vm.runInNewContext(fs.readFileSync(new URL('../src/assets/js/sw-live.js', import.meta.url), 'utf8'), {
    self: scope, fetch: fetchImpl, URL, Map, Set, Date, Number, Array, Error, Promise,
  });
  return { hub: scope.klonktLiveHub, listeners };
}

test('relevant voor de Krant: alleen wat in deze weergave kan staan', () => {
  const { hub } = loadHub(() => { throw new Error('geen fetch'); });
  const post = (author = 'https://a.test/alice', media = []) => ({ kind: 'post', id: 'https://a.test/' + Math.random(), author, media });
  const view = (extra = {}) => ({ filter: 'latest', actor: '', q: '', offset: 0, keys: ['https://a.test/shown'], ...extra });
  const yes = (v, events, overflow) => assert.equal(hub.feedRelevant(v, events, overflow), true);
  const no = (v, events) => assert.equal(hub.feedRelevant(v, events), false);

  yes(view(), [post()]);
  yes(view(), []);                                   // revisie zonder gebeurtenissen: onbekend
  yes(view(), [{ kind: 'change', id: 'https://a.test/elders' }], true);  // overflow
  no(view({ actor: 'https://a.test/bob' }), [post()]);
  yes(view({ actor: 'https://a.test/alice' }), [post()]);
  no(view({ filter: 'audio' }), [post(undefined, ['image'])]);
  yes(view({ filter: 'audio' }), [post(undefined, ['image', 'audio'])]);
  no(view({ filter: 'post' }), [post(undefined, ['video'])]);
  yes(view({ filter: 'post' }), [post(undefined, ['image'])]);
  no(view({ filter: 'likes' }), [post()]);
  no(view({ filter: 'yesterday' }), [post()]);
  yes(view({ q: 'iets' }), [post()]);               // zoeken beslist de server
  no(view({ offset: 72 }), [post()]);               // bladeren blijft staan
  no(view(), [{ kind: 'change', id: 'https://a.test/elders' }]);
  yes(view(), [{ kind: 'change', id: 'https://a.test/shown' }]);
  yes(view(), [{ kind: 'remove', id: 'https://a.test/shown' }]);
  no(view(), [{ kind: 'reaction', id: 'https://a.test/elders' }]);
  yes(view({ filter: 'likes' }), [{ kind: 'reaction', id: 'https://a.test/elders' }]);
  yes(view(), [{ kind: 'onbekend' }]);
  no(view({ actor: 'https://a.test/bob' }), [post(), { kind: 'change', id: 'https://a.test/elders' }]);
  yes(view({ actor: 'https://a.test/bob' }), [post(), post('https://a.test/bob')]);
});

test('dezelfde weergave bij dezelfde revisie wordt een keer opgehaald', async () => {
  const calls = [];
  const { listeners } = loadHub((url, init) => {
    calls.push({ url, headers: init.headers });
    return Promise.resolve(new Response('<div id="reader-feed"></div>', { headers: { 'X-Klonkt-Pane': 'feed' } }));
  });
  const ask = (data) => new Promise(resolve => {
    const waits = [];
    listeners.message({
      data: { klonkt: 'live-hub', pane: 'feed', target: 'reader-feed', revision: 7, events: [], ...data },
      ports: [{ postMessage: (reply) => resolve(JSON.parse(JSON.stringify(reply))) }],
      waitUntil: (p) => waits.push(p),
    });
  });
  assert.deepEqual(await ask({ url: '/news/preview?filter=audio' }), { relevant: true });
  assert.deepEqual(await ask({ url: 'https://site.test/news/preview?filter=audio' }), { relevant: true });
  assert.equal(calls.length, 1, 'het tweede tabblad deelt de eerste ophaalbeurt');
  assert.equal(calls[0].url, 'https://site.test/news/preview?filter=audio');
  assert.equal(calls[0].headers['HX-Target'], 'reader-feed');
  assert.deepEqual(await ask({ url: '/news/preview?filter=audio', revision: 8 }), { relevant: true });
  assert.equal(calls.length, 2, 'een nieuwe revisie haalt opnieuw op');
  assert.deepEqual(await ask({ url: '/news/preview', view: { actor: 'https://a.test/bob' },
    events: [{ kind: 'post', author: 'https://a.test/alice' }] }), { relevant: false });
  assert.equal(calls.length, 2, 'wat niet telt, wordt niet opgehaald');
  assert.deepEqual(await ask({ url: 'https://elders.test/news/preview' }), { relevant: true });
  assert.equal(calls.length, 2, 'nooit een ander domein');
  for (const pane of ['messages', 'contacts']) {
    assert.deepEqual(await ask({ pane, target: 'fd-message-pane', url: '/news/preview?messageCount=3' }), { relevant: true });
  }
  assert.equal(calls.length, 2, 'Berichten en Connect lopen niet via de hub');

  const answer = (url, headers) => new Promise(resolve => {
    let responded = false;
    listeners.fetch({
      request: new Request(url, { headers }),
      respondWith: (p) => { responded = true; resolve(p); },
    });
    if (!responded) resolve(null);
  });
  const hit = await answer('https://site.test/news/preview?filter=audio', { 'X-Klonkt-Live': '1', 'X-Klonkt-Live-Rev': '7' });
  assert.ok(hit, 'het live-verzoek krijgt de klaargelegde kopie');
  assert.equal(hit.headers.get('X-Klonkt-Pane'), 'feed');
  assert.equal(await hit.text(), '<div id="reader-feed"></div>');
  const again = await answer('https://site.test/news/preview?filter=audio', { 'X-Klonkt-Live': '1', 'X-Klonkt-Live-Rev': '7' });
  assert.equal(await again.text(), '<div id="reader-feed"></div>', 'elk tabblad zijn eigen kopie');
  assert.equal(await answer('https://site.test/news/preview?filter=audio', { 'X-Klonkt-Live': '1', 'X-Klonkt-Live-Rev': '6' }), null);
  assert.equal(await answer('https://site.test/news/preview?filter=audio', {}), null, 'een gewoon verzoek blijft ongemoeid');
  assert.equal(calls.length, 2);
});
