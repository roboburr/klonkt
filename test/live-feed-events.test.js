// De Krant per item (shaer-1lt4, shaer-510y): de server zegt wat er gebeurde,
// de pagina beslist zelf of het in haar open weergave hoort.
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

// De functie woont in de pagina (live-views.js, een gewoon script zonder
// exports); hij staat op zichzelf, dus de toets tilt hem er letterlijk uit.
function pageFunction(name) {
  const source = fs.readFileSync(new URL('../src/assets/js/live-views.js', import.meta.url), 'utf8');
  const begin = source.indexOf(`function ${name}(`);
  assert.ok(begin >= 0, `${name} staat in live-views.js`);
  let depth = 0;
  for (let i = source.indexOf('{', begin); i < source.length; i++) {
    if (source[i] === '{') depth++;
    else if (source[i] === '}' && --depth === 0) return vm.runInNewContext(`(${source.slice(begin, i + 1)})`, {});
  }
  throw new Error(`${name} is niet af`);
}

test('relevant voor de Krant: alleen wat in deze weergave kan staan', () => {
  const feedRelevant = pageFunction('feedRelevant');
  const post = (author = 'https://a.test/alice', media = []) => ({ kind: 'post', id: 'https://a.test/' + Math.random(), author, media });
  const view = (extra = {}) => ({ filter: 'latest', actor: '', q: '', offset: 0, keys: ['https://a.test/shown'], ...extra });
  const yes = (v, events, overflow) => assert.equal(feedRelevant(v, events, overflow), true);
  const no = (v, events) => assert.equal(feedRelevant(v, events), false);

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
  yes(view(), [null]);
  no(view({ actor: 'https://a.test/bob' }), [post(), { kind: 'change', id: 'https://a.test/elders' }]);
  yes(view({ actor: 'https://a.test/bob' }), [post(), post('https://a.test/bob')]);
});

test('de service worker doet niets meer met live-updates', () => {
  const server = fs.readFileSync(new URL('../src/server.js', import.meta.url), 'utf8');
  assert.doesNotMatch(server, /importScripts/);
  assert.equal(fs.existsSync(new URL('../src/assets/js/sw-live.js', import.meta.url)), false);
  assert.doesNotMatch(fs.readFileSync(new URL('../src/assets/js/live-views.js', import.meta.url), 'utf8'), /serviceWorker\?\.controller|X-Klonkt-Live-Rev/);
});
