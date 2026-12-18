// Een privébericht melden (shaer-22li). Shaer had de knop, en Klonkt antwoordde
// altijd "niet gevonden": een bericht aan één persoon gold als onleesbaar, ook
// voor die ene persoon.
import { test, before, after, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { once } from 'node:events';

process.env.KLONKT_MODE = 'pap';
process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://pap.test';

const flags = [];
const peer = http.createServer(async (req, res) => {
  const me = `http://${req.headers.host}/u/vera`;
  if (req.method === 'GET') { res.setHeader('content-type', 'application/activity+json'); return res.end(JSON.stringify({ id: me, type: 'Person', preferredUsername: 'vera', inbox: `${me}/inbox` })); }
  const body = []; for await (const c of req) body.push(c);
  flags.push(JSON.parse(Buffer.concat(body)));
  return res.writeHead(202).end();
});
peer.listen(0, '127.0.0.1'); await once(peer, 'listening');
const HOST = `127.0.0.1:${peer.address().port}`;
process.env.AP_ALLOW_HOSTS = HOST;
const VERA = `http://${HOST}/u/vera`;

const { default: db, initializeDatabase } = await import('../src/config/database.js');
const AP = (await import('../src/services/ActivityPubService.js')).default;
const uri = (slug) => `https://pap.test/ap/users/${slug}`;
const site = (slug) => db.prepare('SELECT * FROM sites WHERE slug = ?').get(slug);
const flag = (slug, object, content = 'dit is niet oké') => AP.ingestOutboxActivity(site(slug), db.prepare('SELECT * FROM users WHERE id = ?').get(slug), { type: 'Flag', object, content });
const message = (slug, id, from, content, visibility = 'direct') => db.prepare(`INSERT INTO ap_mentions (slug, object_uri, actor_uri, content, visibility) VALUES (?,?,?,?,?)`).run(slug, id, from, content, visibility);

before(() => {
  initializeDatabase();
  for (const n of ['anna', 'ben', 'cor']) {
    db.prepare("INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES (?,?,?,'x','member','approved')").run(n, n, `${n}@x.test`);
    db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run(`s-${n}`, n, n, n);
  }
});
after(() => peer.close());
beforeEach(() => { flags.length = 0; for (const t of ['ap_mentions', 'ap_reports', 'ap_delivery', 'ap_interactions', 'posts']) db.prepare(`DELETE FROM ${t}`).run(); });
const reports = () => db.prepare('SELECT slug, actor_uri, content, objects FROM ap_reports').all();

test('een bericht van iemand op dezelfde server komt bij de moderatie, met de tekst erbij', async () => {
  message('anna', 'https://pap.test/ap/notes/m1', uri('ben'), '<p>ik weet waar je &lt;woont&gt;</p>');
  assert.equal((await flag('anna', 'https://pap.test/ap/notes/m1')).status, 202);
  const [r] = reports();
  assert.equal(r.slug, 'ben', 'de melding gaat over Ben');
  assert.equal(r.actor_uri, uri('anna'));
  assert.match(r.content, /^dit is niet oké \[Private message: “ik weet waar je <woont>”\]$/);
  assert.deepEqual(JSON.parse(r.objects), [uri('ben'), 'https://pap.test/ap/notes/m1']);
});

test('een bericht van elders gaat naar de server van de schrijver', async () => {
  message('anna', `http://${HOST}/n/1`, VERA, '<p>vervelend</p>');
  assert.equal((await flag('anna', `http://${HOST}/n/1`)).status, 202);
  assert.deepEqual(flags.map((f) => [f.type, f.object]), [['Flag', [VERA, `http://${HOST}/n/1`]]]);
  assert.ok(!JSON.stringify(flags).includes('vervelend'), 'die server heeft het bericht zelf al');
});

test('een privéantwoord onder je eigen bericht ook', async () => {
  db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status) VALUES ('p','s-anna','p','anna','','x','published')").run();
  db.prepare("INSERT INTO ap_interactions (kind, post_id, object_uri, actor_uri, content, visibility) VALUES ('reply','p','https://pap.test/ap/notes/r1',?,'<p>sukkel</p>','direct')").run(uri('ben'));
  assert.equal((await flag('anna', 'https://pap.test/ap/notes/r1')).status, 202);
  assert.match(reports()[0].content, /sukkel/);
});

test('wie het bericht niet kreeg kan het niet melden, en leert er niets van', async () => {
  message('anna', 'https://pap.test/ap/notes/m1', uri('ben'), '<p>geheim</p>');
  db.prepare("INSERT INTO ap_outbox (id, site_slug, post_id, to_actor, content, visibility) VALUES ('m1','ben','',?,'geheim','direct')").run(uri('anna'));
  const r = await flag('cor', 'https://pap.test/ap/notes/m1');
  assert.equal(r.status, 404);
  assert.ok(!JSON.stringify(r).includes('geheim'));
  assert.equal(reports().length, 0);
});
