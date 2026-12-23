// Vervalt de Patreon-koppeling, dan verdwijnen "betaald", "alleen voor fans" en
// "plannen" uit de editor. Een post opslaan mag ze dan niet uitzetten: een
// spelfout verbeteren maakte een betaalde post gratis en openbaar (shaer-1bdd).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { once } from 'node:events';

Object.assign(process.env, { DATABASE_PATH: ':memory:', PUBLIC_BASE_URL: 'https://k.test', KLONKT_PREMIUM_ENABLED: 'on' });
const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const { default: express } = await import('express');
const { default: postsRoutes } = await import('../src/routes/posts.js');
const { setSetting } = await import('../src/services/SettingsService.js');

db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u', 'u', 'u@example.test', 'x', 'god')").run();
db.prepare("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('s', 'u', 'maker', 'Maker', 1)").run();
const app = express();
app.use(express.urlencoded({ extended: true }));
app.use((req, res, next) => { req.session = { user: { id: 'u', username: 'u', role: 'god' } }; res.locals.site = db.prepare("SELECT * FROM sites WHERE id = 's'").get(); next(); });
app.use(postsRoutes);
const server = http.createServer(app).listen(0, '127.0.0.1');
await once(server, 'listening');
test.after(() => server.close());

const later = '2099-01-01T00:00:00.000Z';
const nieuw = db.prepare(`INSERT INTO posts (id, site_id, author_id, slug, title, content, status, publish_at, created_at, published_at, paid, paid_min_cents, fan_only)
  VALUES (@id, 's', 'u', @id, @id, '<p>x</p>', @status, @publish_at, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', @paid, @cents, @fan)`);
const bewaar = async (slug, velden = {}) => {
  const r = await fetch(`http://127.0.0.1:${server.address().port}/posts/${slug}/save`, { method: 'POST', redirect: 'manual', body: new URLSearchParams({ title: slug, content: '<p>spelfout weg</p>', status: 'published', ...velden }) });
  assert.equal(r.status, 302, await r.text());
  return db.prepare('SELECT content, status, publish_at, paid, paid_min_cents, fan_only FROM posts WHERE slug = ?').get(slug);
};

test('opslaan zonder geldige koppeling laat de poort van een post staan', async () => {
  nieuw.run({ id: 'betaald', status: 'published', publish_at: null, paid: 1, cents: 700, fan: 0 });
  nieuw.run({ id: 'fans', status: 'published', publish_at: null, paid: 0, cents: null, fan: 1 });
  nieuw.run({ id: 'gepland', status: 'scheduled', publish_at: later, paid: 0, cents: null, fan: 0 });
  const tekst = '<p>spelfout weg</p>';
  assert.deepEqual(await bewaar('betaald'), { content: tekst, status: 'published', publish_at: null, paid: 1, paid_min_cents: 700, fan_only: 0 });
  assert.deepEqual(await bewaar('fans'), { content: tekst, status: 'published', publish_at: null, paid: 0, paid_min_cents: null, fan_only: 1 });
  assert.deepEqual(await bewaar('gepland'), { content: tekst, status: 'scheduled', publish_at: later, paid: 0, paid_min_cents: null, fan_only: 0 });
});

test('met een geldige koppeling beslist het formulier, zoals altijd', async () => {
  setSetting('patreon_entitled', '1');
  assert.deepEqual(await bewaar('betaald', { paid: '1', paid_min_eur: '9,50' }), { content: '<p>spelfout weg</p>', status: 'published', publish_at: null, paid: 1, paid_min_cents: 950, fan_only: 0 });
  assert.equal((await bewaar('betaald')).paid, 0);
  assert.equal((await bewaar('fans')).fan_only, 0);
  assert.equal((await bewaar('gepland')).status, 'published');
});
