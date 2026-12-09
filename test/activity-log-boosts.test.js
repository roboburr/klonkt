import { test, after } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }

const AP = (await import('../src/services/ActivityPubService.js')).default;
const ActivityLogService = (await import('../src/services/ActivityLogService.js')).default;
const express = (await import('express')).default;
const postsRoutes = (await import('../src/routes/posts.js')).default;

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)')
  .run('u1', 'robin', 'robin@t', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary, is_public) VALUES (?,?,?,?,1,1)')
  .run('s1', 'dev', 'Dev Site', 'u1');

const site = db.prepare("SELECT * FROM sites WHERE id = 's1'").get();

const VRIEND = 'https://vriend.example/users/v';
const ANDER = 'https://ander.example/users/a';

// Auto-boosted account + een recente auto-boost post en een oudere post.
db.prepare(`INSERT INTO ap_following (slug, actor_uri, handle, name, icon, url, inbox, status, auto_boost, created_at)
            VALUES ('dev', ?, '@v@vriend.example', 'Vriend', NULL, ?, ?, 'accepted', 1, '2026-12-01 10:00:00')`)
  .run(VRIEND, VRIEND, `${VRIEND}/inbox`);

db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, author_handle, content, url, published, visibility, created_at)
            VALUES (?, 'dev', ?, 'Vriend', '@v@vriend.example', '<p><strong>Nieuwe auto-post</strong></p><p>Vers van gisteren</p>', ?, '2026-12-08T12:00:00Z', 'public', '2026-12-08T12:00:00Z')`)
  .run(`${VRIEND}/n/nieuw`, VRIEND, `${VRIEND}/p/nieuw`);

db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, author_handle, content, url, published, visibility, created_at)
            VALUES (?, 'dev', ?, 'Vriend', '@v@vriend.example', '<p><strong>Oude parel</strong></p><p>Gepubliceerd vorige maand</p>', ?, '2026-11-10T09:00:00Z', 'public', '2026-11-10T09:00:00Z')`)
  .run(`${VRIEND}/n/oud`, VRIEND, `${VRIEND}/p/oud`);

db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, author_handle, content, url, published, visibility, created_at)
            VALUES (?, 'dev', ?, 'Vriend', '@v@vriend.example', '<p>Alleen voor vrienden</p>', ?, '2026-12-08T14:00:00Z', 'followers', '2026-12-08T14:00:00Z')`)
  .run(`${VRIEND}/n/vrienden`, VRIEND, `${VRIEND}/p/vrienden`);

test('een pas gebooste oudere post stijgt boven nieuwere auto-boost posts uit in de Cirkel', () => {
  AP.setReaction('dev', `${VRIEND}/n/oud`, 'boost', true);
  // Zet boost-tijdstip expliciet na de nieuwere auto-boost post.
  db.prepare(`UPDATE ap_my_reactions SET created_at = '2026-12-09 02:30:00' WHERE site_slug = 'dev' AND target_uri = ? AND kind = 'boost'`)
    .run(`${VRIEND}/n/oud`);

  const cirkel = AP.getCirkelPosts('dev', 20, 0);
  assert.ok(cirkel.length >= 2);
  assert.equal(cirkel[0].id, `${VRIEND}/n/oud`, 'pas gebooste post moet bovenaan de Cirkel staan');
  assert.equal(cirkel[0].boosted, 1);
  assert.equal(cirkel[1].id, `${VRIEND}/n/nieuw`);
});

test('setReaction met resolvedNote gebruikt canonieke object_uri zodat de Cirkel-join altijd raakt', () => {
  const permalink = `${ANDER}/permalink-naar-plaat`;
  const canonicalId = `${ANDER}/ap/notes/plaat-99`;
  AP.setReaction('dev', permalink, 'boost', true, {
    note: {
      object_uri: canonicalId,
      actor_uri: ANDER,
      actor_name: 'Ander',
      actor_handle: '@a@ander.example',
      url: permalink,
      content: '<p><strong>Plaat 99</strong></p><p>Heerlijke synth</p>',
      visibility: 'public',
    },
  });

  const cirkel = AP.getCirkelPosts('dev', 20, 0);
  assert.ok(cirkel.some((p) => p.id === canonicalId && p.boosted === 1),
    'gebooste post via permalink moet op canonieke object_uri in de Cirkel verschijnen');
});

test('ActivityLogService verzamelt boosts, likes, replies, posts, follows en blocks chronologisch', () => {
  // Like op nieuw + boost op vrienden-only post (niet op Cirkel).
  AP.setReaction('dev', `${VRIEND}/n/nieuw`, 'like', true);
  AP.setReaction('dev', `${VRIEND}/n/vrienden`, 'boost', true);

  // Eigen outbox reply + DM.
  db.prepare(`INSERT INTO ap_outbox (id, site_slug, post_id, post_slug, in_reply_to, to_actor, to_handle, content, visibility, created_at)
              VALUES ('ob-1', 'dev', '', NULL, ?, ?, '@v@vriend.example', '<p>Mooi nummer!</p>', 'public', '2026-12-08 18:00:00')`)
    .run(`${VRIEND}/n/nieuw`, VRIEND);
  db.prepare(`INSERT INTO ap_outbox (id, site_slug, post_id, post_slug, in_reply_to, to_actor, to_handle, content, visibility, created_at)
              VALUES ('ob-2', 'dev', '', NULL, NULL, ?, '@v@vriend.example', '<p>Hoi prive</p>', 'direct', '2026-12-08 19:00:00')`)
    .run(VRIEND);

  // Eigen post + blokkade.
  db.prepare(`INSERT INTO posts (id, site_id, slug, author_id, title, content, status, ap_visibility, published_at, created_at)
              VALUES ('p-own', 's1', 'mijn-track', 'u1', 'Mijn Track', '<p>Nieuwe beat online</p>', 'published', 'public', '2026-12-07T15:00:00Z', '2026-12-07T15:00:00Z')`).run();
  db.prepare(`INSERT INTO ap_blocks (slug, target, kind, label, created_at)
              VALUES ('dev', 'spam.example', 'domain', 'spam.example', '2026-12-06 10:00:00')`).run();

  const all = ActivityLogService.getSiteActivityLog(site, { tab: 'all' });
  assert.equal(all.counts.boosts, 3);
  assert.equal(all.counts.likes, 1);
  assert.equal(all.counts.replies, 2);
  assert.equal(all.counts.posts, 1);
  assert.equal(all.counts.follows, 1);
  assert.equal(all.counts.blocks, 1);
  assert.equal(all.counts.all, 9);

  // Chronologische volgorde (nieuwste eerst).
  for (let i = 1; i < all.items.length; i++) {
    assert.ok(all.items[i - 1].at >= all.items[i].at, 'items moeten nieuwste eerst gesorteerd zijn');
  }

  // inCirkel-status klopt voor publieke vs vrienden-only boost.
  const boosts = ActivityLogService.getSiteActivityLog(site, { tab: 'boosts' });
  const pubBoost = boosts.items.find((it) => it.targetUri === `${VRIEND}/n/oud`);
  const privBoost = boosts.items.find((it) => it.targetUri === `${VRIEND}/n/vrienden`);
  assert.equal(pubBoost.inCirkel, true);
  assert.equal(privBoost.inCirkel, false);

  // Zoekfilter.
  const search = ActivityLogService.getSiteActivityLog(site, { tab: 'all', q: 'synth' });
  assert.equal(search.items.length, 1);
  assert.equal(search.items[0].title, 'Plaat 99');
});

function buildApp(sessionUser) {
  const app = express();
  app.use(express.urlencoded({ extended: true }));
  app.use((req, res, next) => {
    req.session = sessionUser ? { user: sessionUser } : {};
    res.locals.site = site;
    res.locals.siteUrlBase = '';
    next();
  });
  app.use('/', postsRoutes);
  return app;
}

test('GET /boosts is afgeschermd voor gasten en toont Boosts-log + menu-item voor eigenaar', async () => {
  const anonApp = buildApp(null);
  const anonServer = anonApp.listen(0);
  await new Promise((r) => anonServer.once('listening', r));
  try {
    const r = await fetch(`http://127.0.0.1:${anonServer.address().port}/boosts`, { redirect: 'manual' });
    assert.notEqual(r.status, 200, 'een gast mag /boosts niet openen');
  } finally { anonServer.close(); }

  const ownerApp = buildApp({ id: 'u1', username: 'robin', role: 'god' });
  const ownerServer = ownerApp.listen(0);
  await new Promise((r) => ownerServer.once('listening', r));
  try {
    const port = ownerServer.address().port;
    const r = await fetch(`http://127.0.0.1:${port}/boosts`);
    assert.equal(r.status, 200);
    const html = await r.text();
    assert.match(html, /Boosts &amp; activiteit/);
    assert.match(html, /Plaat 99/);
    assert.match(html, /Mooi nummer!/);
    assert.match(html, /Mijn Track/);
    // Profielmenu op desktop én mobiel bevat de knop Boosts.
    assert.match(html, /href="\/boosts"[^>]*role="menuitem" class="udi"/);
    assert.match(html, /href="\/boosts" class="profile-sheet-item"/);

    // Partial (HTMX) bevat geen uitvoerbare <script>-tags.
    const rp = await fetch(`http://127.0.0.1:${port}/boosts?tab=boosts&partial=1`, { headers: { 'HX-Request': 'true' } });
    assert.equal(rp.status, 200);
    const pHtml = await rp.text();
    assert.doesNotMatch(pHtml, /<script\b/i);
    assert.match(pHtml, /Op Cirkel/);
    assert.match(pHtml, /Alleen volgers/);

    // Undo boost via POST /boosts/undo trekt boost in.
    const undo = await fetch(`http://127.0.0.1:${port}/boosts/undo`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: new URLSearchParams({ kind: 'boost', uri: `${VRIEND}/n/vrienden`, tab: 'boosts' }),
      redirect: 'manual',
    });
    assert.equal(undo.status, 302);
    assert.equal(AP.getReaction('dev', `${VRIEND}/n/vrienden`).boosted, false);
  } finally { ownerServer.close(); }
});
