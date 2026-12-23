// Een geplande post gaat net zo de deur uit als een gewone (shaer-f6zy). De planner gaf paid, excerpt, ap_visibility en tags
// niet mee, en buildNote leest een ontbrekend veld als het ruimste gedrag: een
// geplande BETAALDE post ging met de volledige tekst naar elke volger.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { once } from 'node:events';

const ontvangen = [];
const volger = http.createServer(async (req, res) => {
  let b = ''; for await (const d of req) b += d;
  if (req.method === 'POST') ontvangen.push(JSON.parse(b));
  res.writeHead(202).end();
}).listen(0, '127.0.0.1');
await once(volger, 'listening');
const HOST = `127.0.0.1:${volger.address().port}`;
Object.assign(process.env, { DATABASE_PATH: ':memory:', PUBLIC_BASE_URL: 'https://k.test', AP_ALLOW_HOSTS: HOST, KLONKT_PREMIUM_ENABLED: '0' });
const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const { flipScheduledPosts } = await import('../src/services/Scheduler.js');
const { default: AP } = await import('../src/services/ActivityPubService.js');

db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u', 'u', 'u@example.test', 'x', 'god')").run();
db.prepare("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('s', 'u', 'maker', 'Maker', 1)").run();
db.prepare("INSERT INTO ap_followers (slug, actor_uri, inbox) VALUES ('maker', ?, ?)").run(`http://${HOST}/actor`, `http://${HOST}/inbox`);
const plan = db.prepare(`INSERT INTO posts (id, site_id, author_id, slug, title, content, excerpt, status, publish_at, created_at, paid, paid_min_cents, tags, ap_visibility, fan_only)
  VALUES (@id, 's', 'u', @id, @id, @content, @excerpt, 'scheduled', '2026-01-01T00:00:00Z', '2025-12-31T00:00:00Z', @paid, 500, '["toets"]', @vis, 0)`);
const wacht = async (n) => { for (let i = 0; i < 80 && ontvangen.length < n; i++) await new Promise((r) => setTimeout(r, 50)); };
const van = (id) => ontvangen.filter((a) => a.object?.id?.endsWith('/' + id)).pop();

test('een geplande betaalde post stuurt alleen de teaser, een stille blijft stil', async (t) => {
  t.after(() => volger.close());
  plan.run({ id: 'betaald', content: '<p>Eerste alinea.</p><p>ACHTER-DE-MUUR</p>', excerpt: 'De teaser', paid: 1, vis: null });
  plan.run({ id: 'stil', content: '<p>stille post</p>', excerpt: '', paid: 0, vis: 'quiet' });
  plan.run({ id: 'direct', content: '<p>ALLEEN-VOOR-JOU</p>', excerpt: '', paid: 0, vis: 'direct' });
  assert.equal(flipScheduledPosts(), 3);
  await wacht(2);
  assert.equal(ontvangen.length, 2, 'het directe bericht gaat niet naar volgers');
  assert.match(JSON.stringify(van('betaald')), /De teaser/);
  assert.doesNotMatch(JSON.stringify(ontvangen), /ACHTER-DE-MUUR|ALLEEN-VOOR-JOU/);
  assert.ok(!JSON.stringify(van('stil').object.to).includes('#Public'), 'stil blijft stil');
  assert.deepEqual(van('stil').object.tag.map((x) => x.name), ['#toets']);

  // Ook als een andere plek het vergeet; en wat hij wel meegeeft, wint.
  ontvangen.length = 0;
  const site = db.prepare("SELECT * FROM sites WHERE id = 's'").get();
  await AP.deliverUpdate(site, { id: 'betaald', content: '<p>Nieuw begin.</p><p>ACHTER-DE-MUUR</p>', excerpt: 'Nieuwe teaser' });
  await wacht(1);
  assert.match(JSON.stringify(ontvangen), /Nieuwe teaser/);
  assert.doesNotMatch(JSON.stringify(ontvangen), /ACHTER-DE-MUUR/);
});
