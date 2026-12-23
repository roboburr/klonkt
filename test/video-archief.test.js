// Een eigen video gaat mee in het archief en komt terug op zijn eigen plek, buiten
// de openbare mediamap (shaer-3y5a.1). Ook als hij in een betaalde post staat.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'klonkt-video-archief-'));
test.after(() => fs.rmSync(dir, { recursive: true, force: true }));
Object.assign(process.env, { DATABASE_PATH: ':memory:', PUBLIC_BASE_URL: 'https://k.test', MEDIA_PATH: path.join(dir, 'media'), VIDEO_PATH: '', KLONKT_PREMIUM_ENABLED: 'off' });
const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const { VIDEO_ROOT, mediaFile } = await import('../src/config/paths.js');
const AX = await import('../src/services/ArchiveExportService.js');
const AI = await import('../src/services/ArchiveImportService.js');

const id = '11111111-2222-3333-4444-555555555555';
const url = `/media/video/${id}.mp4`;

test('een pad onder /media komt nooit buiten zijn eigen map uit', () => {
  assert.equal(VIDEO_ROOT, path.join(dir, 'video'));
  assert.equal(mediaFile(url), path.join(VIDEO_ROOT, `${id}.mp4`));
  assert.equal(mediaFile('/media/post-images/a.png'), path.join(dir, 'media', 'post-images', 'a.png'));
  for (const p of ['/media/video/../db.sqlite', '/media/video/%2e%2e/db.sqlite', '/media/../video/x.mp4', '/media/avatars/%2e%2e/%2e%2e/video/x.mp4', '/media/video/', '/media/%zz', '/anders/x', null]) {
    assert.equal(mediaFile(p), null, String(p));
  }
});

test('video en poster gaan heen en terug', () => {
  db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u', 'me', 'u@example.test', 'x', 'god')").run();
  db.prepare("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('s', 'u', 'me', 'Maker', 1)").run();
  const content = `<p>Kijk</p><p><video controls poster="${url}.poster.jpg" src="${url}"></video></p>`;
  db.prepare("INSERT INTO posts (id, site_id, author_id, slug, title, content, status, created_at, published_at, paid) VALUES ('p', 's', 'u', 'film', 'Film', ?, 'published', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)").run(content);
  fs.mkdirSync(VIDEO_ROOT, { recursive: true });
  fs.writeFileSync(mediaFile(url), 'de film');
  fs.writeFileSync(mediaFile(`${url}.poster.jpg`), 'het beeld');

  const { files } = AX.buildArchive('me');
  db.prepare("DELETE FROM posts WHERE id = 'p'").run();
  fs.rmSync(VIDEO_ROOT, { recursive: true });
  AI.importArchive(files, { slug: 'me' });

  assert.equal(db.prepare("SELECT content FROM posts WHERE slug = 'film'").pluck().get(), content);
  assert.deepEqual(fs.readdirSync(VIDEO_ROOT).map((f) => fs.readFileSync(path.join(VIDEO_ROOT, f), 'utf8')).sort(), ['de film', 'het beeld']);
  assert.ok(!fs.existsSync(path.join(dir, 'media', 'video')), 'niet in de openbare map');
});
