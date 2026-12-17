// De tweede download van een lid (shaer-5k8g): zijn gegevens, en zijn gesprekken
// HEEL, dus ook wat de ander schreef (Barts besluit, 17-12).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-gegevens-'));
process.env.KLONKT_MODE = 'pap';
process.env.DATABASE_PATH = ':memory:';
process.env.MEDIA_PATH = ROOT;
process.env.PUBLIC_BASE_URL = 'https://pap.test';
process.on('exit', () => fs.rmSync(ROOT, { recursive: true, force: true }));

const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const { buildArchive, buildPersonalData } = await import('../src/services/ArchiveExportService.js');

const uri = (slug) => `https://pap.test/ap/users/${slug}`;
const VERA = 'https://ver.test/u/vera';
for (const slug of ['anna', 'ben', 'cor']) {
  db.prepare("INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES (?,?,?,'geheim','member','approved')").run(slug, slug, `${slug}@mail.test`);
  db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)').run(`s-${slug}`, slug, slug, slug);
}
const file = (name, owner) => {
  fs.mkdirSync(path.join(ROOT, 'reply-media'), { recursive: true });
  fs.writeFileSync(path.join(ROOT, 'reply-media', name), `bytes van ${name}`);
  db.prepare('INSERT INTO pap_media_owners (path, user_id) VALUES (?,?)').run(`reply-media/${name}`, owner);
  return `/media/reply-media/${name}`;
};
const received = (id, from, name, content, at, { conv = from, media = [], slug = 'anna' } = {}) => db.prepare(`INSERT INTO ap_mentions
  (slug, object_uri, actor_uri, actor_name, actor_handle, content, published, visibility, conv, media_json) VALUES (?,?,?,?,?,?,?,'direct',?,?)`)
  .run(slug, `https://ver.test/n/${id}`, from, name, `@${name.toLowerCase()}@${new URL(from).host}`, content, at, conv, JSON.stringify(media));
const sent = (id, to, content, at, { visibility = 'direct', conv = to.join(' '), attachments = null } = {}) => db.prepare(`INSERT INTO ap_outbox
  (id, site_slug, post_id, to_actor, to_actors, content, visibility, conv, attachments, created_at) VALUES (?,'anna','',?,?,?,?,?,?,?)`)
  .run(id, to[0], JSON.stringify(to), content, visibility, conv, attachments && JSON.stringify(attachments), at);

received('1', VERA, 'Vera', '<p>Hoi Anna,</p><p>kom je &amp; Ben ook?</p>', '2026-12-01T10:00:00Z');
sent('a1', [VERA], '<p>Ja, gezellig!</p>', '2026-12-01 10:05:00', { attachments: [{ url: file('anna.png', 'anna'), mediaType: 'image/png', name: 'taart' }] });
received('2', VERA, 'Vera', '<p>Lekker</p>', '2026-12-01T10:06:00Z', { media: [{ url: 'https://ver.test/foto.jpg', type: 'image/jpeg' }] });
const group = [uri('ben'), VERA].sort().join(' ');
received('3', uri('ben'), 'Ben', '<p>Wij met z\'n drieen</p>', '2026-12-02T09:00:00Z', { conv: group, media: [{ url: `https://pap.test${file('ben.png', 'ben')}`, type: 'image/png' }] });
sent('a2', [uri('ben')], '<p>Openbaar antwoord</p>', '2026-12-03 09:00:00', { visibility: 'public', conv: null });
received('9', VERA, 'Vera', '<p>Dit is aan Ben</p>', '2026-12-01T10:00:00Z', { slug: 'ben' });

const read = (files, name) => files.get(name)?.toString('utf8');

test('een gesprek gaat heel mee: beide kanten, op volgorde', () => {
  const { files, counts } = buildPersonalData('anna');
  const { conversations } = JSON.parse(read(files, 'conversations.json'));
  assert.equal(counts.messages, 4);
  const withVera = conversations.find((c) => c.with.length === 1);
  assert.deepEqual(withVera.messages.map((m) => [m.attributedTo, m.published]), [
    [VERA, '2026-12-01T10:00:00.000Z'], [uri('anna'), '2026-12-01T10:05:00.000Z'], [VERA, '2026-12-01T10:06:00.000Z']]);
  assert.deepEqual(conversations.find((c) => c.with.length === 2).with.map((p) => p.id).sort(), [uri('ben'), VERA].sort());
  assert.ok(![...files.values()].some((f) => f.toString().includes('Dit is aan Ben')), 'een bericht aan een ander niet');
});

test('en is gewoon te lezen, zonder programma', () => {
  const { files } = buildPersonalData('anna');
  const name = [...files.keys()].find((n) => /^conversations\/\d+-vera@ver\.test\.txt$/.test(n));
  assert.ok(name, [...files.keys()].join('\n'));
  const text = read(files, name);
  assert.match(text, /^Conversation with Vera @vera@ver\.test\n/);
  assert.match(text, /2026-12-01 10:00 {2}Vera @vera@ver\.test\nHoi Anna,\nkom je & Ben ook\?\n/);
  assert.match(text, /2026-12-01 10:05 {2}You \(@anna@pap\.test\)\nJa, gezellig!\n\[Image: media\/\w+\.png \(taart\)\]/);
  assert.match(text, /\[Image: https:\/\/ver\.test\/foto\.jpg\]/, 'van elders: het adres');
});

test('wat hier staat gaat als bestand mee, ook als een ander het stuurde', () => {
  const { files } = buildPersonalData('anna');
  const media = [...files].filter(([n]) => n.startsWith('media/')).map(([, f]) => f.toString()).sort();
  assert.deepEqual(media, ['bytes van anna.png', 'bytes van ben.png']);
});

test('een bijlage-adres haalt geen bestand op dat van het net is', () => {
  const secret = `https://pap.test${file('cor.png', 'cor')}`;
  db.prepare("UPDATE users SET pap_suspended_at = CURRENT_TIMESTAMP WHERE id = 'cor'").run();
  received('4', VERA, 'Vera', '<p>kijk</p>', '2026-12-04T09:00:00Z', { media: [{ url: secret, type: 'image/png' }] });
  const { files } = buildPersonalData('anna');
  assert.ok(![...files.values()].some((f) => f.toString() === 'bytes van cor.png'));
  db.prepare("DELETE FROM ap_mentions WHERE object_uri = 'https://ver.test/n/4'").run();
});

test('zijn eigen foto gaat ook mee als zijn account al dicht is', () => {
  db.prepare("UPDATE users SET pap_closing_at = '2026-12-05' WHERE id = 'anna'").run();
  const { files } = buildPersonalData('anna');
  assert.ok([...files.values()].some((f) => f.toString() === 'bytes van anna.png'));
  assert.equal(JSON.parse(read(files, 'conversations.json')).conversations.length, 2);
  db.prepare("UPDATE users SET pap_closing_at = NULL WHERE id = 'anna'").run();
});

test('wat iemand je persoonlijk antwoordde onder jouw bericht hoort er ook bij', () => {
  db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status) VALUES ('p','s-anna','p','anna','','<p>mijn bericht</p>','published')").run();
  const reply = db.prepare("INSERT INTO ap_interactions (kind, post_id, object_uri, actor_uri, actor_name, actor_handle, content, published, visibility) VALUES ('reply','p',?,?,'Dirk','@dirk@ver.test',?,'2026-12-05T10:00:00Z',?)");
  reply.run('https://ver.test/n/20', 'https://ver.test/u/dirk', '<p>even onder ons</p>', 'direct');
  reply.run('https://ver.test/n/21', 'https://ver.test/u/dirk', '<p>voor iedereen</p>', 'public');
  const { conversations } = JSON.parse(read(buildPersonalData('anna').files, 'conversations.json'));
  const withDirk = conversations.find((c) => c.with[0].handle === '@dirk@ver.test');
  assert.deepEqual(withDirk.messages.map((m) => m.content), ['<p>even onder ons</p>']);
});

test('openbare antwoorden staan apart, en het wachtwoord staat nergens', () => {
  const { files } = buildPersonalData('anna');
  assert.deepEqual(JSON.parse(read(files, 'replies.json')).orderedItems.map((r) => r.content), ['<p>Openbaar antwoord</p>']);
  assert.ok(![...files.values()].some((f) => f.toString().includes('geheim')));
});

test('het archief dat je kunt doorgeven blijft zonder privéberichten', () => {
  const { files } = buildArchive('anna');
  assert.ok(![...files.values()].some((f) => /gezellig|Hoi Anna/.test(f.toString())));
});
