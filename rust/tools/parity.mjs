#!/usr/bin/env node
// Leg de Rust-server naast de Node-server: dezelfde database, dezelfde verzoeken,
// en dan status, headers en body vergelijken.
//
// Een big-bang-herschrijving is pas klaar als hij hetzelfde antwoordt als wat
// hij vervangt. De Rust-toetsen leggen vast wat we denken dat Node doet; dit
// script vraagt het Node zelf, met de echte src/server.js en al zijn middleware
// (helmet, rate limit, ETag), op een database die initializeDatabase() maakt.
// Elke overgezette route krijgt hier zijn gevallen bij.
//
// Gebruik, vanuit de wortel van de repo (node_modules moet er zijn):
//   cargo build --manifest-path rust/Cargo.toml
//   node rust/tools/parity.mjs [pad/naar/klonkt-binary]
//
// PARITY_TMP kiest de map voor de tijdelijke databases (standaard de tmp van het
// systeem), PARITY_KEEP=1 laat ze staan. PARITY_ALLEEN=tekst draait alleen de
// profielen met die tekst in hun naam.

import { spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const binary = path.resolve(process.argv[2] || path.join(root, 'rust/target/debug/klonkt'));
if (!fs.existsSync(binary)) {
  console.error(`Geen Rust-binary op ${binary}. Eerst: cargo build --manifest-path rust/Cargo.toml`);
  process.exit(2);
}
// De opmaakblokken die Node inline meestuurt en Rust één keer uit
// rust-design.css laadt (zie de omzetregels in rust/tools/ejs2jinja/partials).
// Hun tekst is vast, dus hun grootte ook: die lezen we uit de EJS-bron.
const nodeOpmaak = [
  ['post-card', /\n<style>\n\/\* =+\n   POST-LIST-ITEM[\s\S]*?<\/style>\n?/g],
  ['search-styles', /\n<style>\n  \/\* ── Het vlak: de balk bovenaan[\s\S]*?<\/style>\n?/g],
  ['topnav', /\n<style>\n\/\* =+\n   TOP-NAV — responsive[\s\S]*?<\/style>\n?/g],
  ['profile-header', /\n<style>\n\/\* Profile header \(v9 collapse pattern\) \*\/[\s\S]*?<\/style>\n?/g],
].map(([naam, re]) => {
  const bron = fs.readFileSync(path.join(root, `src/views/partials/${naam}.ejs`), 'utf8').match(re);
  if (bron?.length !== 1 || /<%/.test(bron[0])) throw new Error(`parity: opmaakblok van ${naam}.ejs niet (vast) gevonden`);
  return { naam, re, lengte: Buffer.byteLength(bron[0]) };
});

// Past een lengteverschil (Node min Rust) precies op die blokken: elke
// kaart haar eigen blok, de andere hoogstens één keer. shells zijn de al
// gemeten Rust-shellverschillen die er nog bij mogen komen.
function opmaakVerschil(verschil, shells) {
  const [kaart, ...rest] = nodeOpmaak.map(b => b.lengte);
  for (const shell of [0, ...shells]) {
    for (let keuze = 0; keuze < 1 << rest.length; keuze++) {
      const vast = rest.reduce((som, l, i) => som + (keuze >> i & 1 ? l : 0), 0);
      const kaarten = verschil + shell - vast;
      if (kaarten >= 0 && kaarten % kaart === 0 && kaarten + vast > 0) return kaarten + vast;
    }
  }
  return undefined;
}

const work = fs.mkdtempSync(path.join(process.env.PARITY_TMP || os.tmpdir(), 'klonkt-parity-'));

// ── De database ──────────────────────────────────────────────────────
//
// Eén keer het schema via Node zelf, daarna per profiel een kopie met zijn
// eigen rijen. database.js is een singleton op DATABASE_PATH, dus het schema
// komt in deze processen maar één keer tot stand; de kopieën bewerken we met
// better-sqlite3 rechtstreeks.

const basis = path.join(work, 'basis.sqlite');
process.env.DATABASE_PATH = basis;
{
  const stil = console.log; console.log = () => {};
  const dbMod = await import(path.join(root, 'src/config/database.js'));
  dbMod.initializeDatabase();
  dbMod.default.close();
  console.log = stil;
}
const Database = (await import(path.join(root, 'node_modules/better-sqlite3/lib/index.js'))).default;
const bcrypt = (await import(path.join(root, 'node_modules/bcryptjs/index.js'))).default;
// Het wachtwoord van elke gebruiker hieronder: `geheim`, met kost 4 voor de snelheid.
const WACHTWOORD = bcrypt.hashSync('geheim', 4);
const I = await import(path.join(root, 'src/services/IdentityProof.js'));

const seedOf = (n) => Buffer.alloc(32, n);
const didOf = (n) => I.didKeyFromPublicKey(I.publicKeyFromSeed(seedOf(n)));
function verklaring(n, actor) {
  const did = didOf(n);
  const doc = { '@context': I.STATEMENT_CONTEXT, type: 'VerifiableIdentityStatement', subject: did, alsoKnownAs: actor };
  return I.signEddsaJcs2022(doc, seedOf(n), { created: '2026-10-24T10:00:00Z', verificationMethod: did, proofPurpose: 'assertionMethod' });
}

const hashToken = (t) => crypto.createHash('sha256').update(t).digest('base64url');
const TOKENS = {
  eigenaar: { token: 'eigenaar-token-van-kid-0001', client: 'shaer', user: 'u1', site: 'kid', scope: null },
  lezen: { token: 'lees-token-van-kid-00000001', client: 'lezer', user: 'u1', site: 'kid', scope: 'read' },
  deur: { token: 'deur-token-van-kid-00000001', client: 'playtime', user: 'u1', site: 'kid', scope: 'write:door' },
  oma: { token: 'token-van-oma-0000000000001', client: 'shaer', user: 'u1', site: 'oma', scope: 'c2s' },
  geschorst: { token: 'token-van-geschorst-0000001', client: 'shaer', user: 'u2', site: 'geschorst', scope: 'c2s' },
};
const bearer = (naam) => ({ authorization: `Bearer ${TOKENS[naam].token}` });

/** Een Klonkt met een hoofdsite, een tweede, een besloten, sleutels en posts. */
function vul(file, base, extra = () => {}, { leeg = false } = {}) {
  fs.copyFileSync(basis, file);
  const db = new Database(file);
  if (leeg) {
    // Een verse installatie: alleen het schema.
    extra(db);
    db.close();
    return;
  }
  const actor = (slug) => `${base}/ap/users/${slug}`;
  db.prepare('INSERT INTO users (id, username, email, password_hash, role, palette, theme) VALUES (?,?,?,?,?,?,?)')
    .run('u1', 'u1', 'u1@t', WACHTWOORD, 'god', 'sage', 'dark');
  db.prepare('INSERT INTO users (id, username, email, password_hash, role, pap_suspended_at) VALUES (?,?,?,?,?,?)')
    .run('u2', 'u2', 'u2@t', WACHTWOORD, 'member', '2026-12-01T00:00:00Z');
  db.prepare('INSERT INTO users (id, username, email, password_hash, role, avatar_url) VALUES (?,?,?,?,?,?)')
    .run('u3', 'kijk', 'kijk@t', WACHTWOORD, 'kijker', '/media/kijk.png');
  db.prepare('INSERT INTO users (id, username, email, password_hash, role, readonly) VALUES (?,?,?,?,?,?)')
    .run('u4', 'demo', 'demo@t', WACHTWOORD, 'god', 1);
  db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u5', 'google', 'g@t', '!google-oauth', 'god');
  const site = (id, slug, owner, { primary = 0, isPublic = 1, created, proofs = null } = {}) => db.prepare(
    'INSERT INTO sites (id, slug, title, owner_id, is_primary, is_public, created_at, identity_proofs) VALUES (?,?,?,?,?,?,?,?)',
  ).run(id, slug, slug, owner, primary, isPublic, created, proofs && JSON.stringify(proofs));
  site('s1', 'kid', 'u1', { primary: 1, created: '2026-01-01 00:00:00', proofs: [verklaring(7, actor('kid'))] });
  site('s2', 'oma', 'u1', { created: '2026-06-01 00:00:00', proofs: [verklaring(7, actor('oma')), { kapot: true }, 5] });
  site('s3', 'besloten', 'u1', { isPublic: 0, created: '2026-06-02 00:00:00', proofs: [verklaring(9, actor('besloten'))] });
  site('s4', 'leent', 'u1', { created: '2026-06-03 00:00:00', proofs: [verklaring(7, actor('kid'))] });
  site('s5', 'geschorst', 'u2', { created: '2026-06-04 00:00:00' });
  site('s6', 'met spatie', 'u1', { created: '2026-06-05 00:00:00' });
  site('s7', 'datum', 'u1', { created: '2026-02-30T12:00:00' });
  site('s8', 'kapot', 'u1', { created: 'garbage' });
  const post = db.prepare('INSERT INTO posts (id, site_id, author_id, slug, title, status) VALUES (?,?,?,?,?,?)');
  post.run('p1', 's1', 'u1', 'een', 'Een', 'published');
  post.run('p2', 's1', 'u1', 'twee', 'Twee', 'draft');
  post.run('p3', 's5', 'u2', 'drie', 'Drie', 'published');

  // De actor: elk veld van buildActor ergens gevuld, en ergens kapot.
  const zet = (slug, kolommen) => {
    const namen = Object.keys(kolommen);
    db.prepare(`UPDATE sites SET ${namen.map((k) => `${k} = ?`).join(', ')} WHERE slug = ?`).run(...namen.map((k) => kolommen[k]), slug);
  };
  zet('kid', {
    tagline: 'Hallo <wereld> & meer', profile_photo: '/media/kid.jpg', approve_followers: 0, layout: 'sidebar',
    mb_artist_id: ' 5B11F4CE-A62D-471E-81FC-A69A8278C7DA ',
    ap_aliases: JSON.stringify(['https://oud.example/users/kid', 'ftp://oud.example/x', 5, actor('kid'), 'HTTP://Oud.example/2']),
    profile_links: JSON.stringify([
      { platform: 'Mastodon', url: 'https://m.example/@kid' }, { url: 'http://<b>"x"</b>.example' }, { platform: 'Ftp', url: 'ftp://x' },
      'los', { platform: 7, url: ['https://lijst.example'] }, { url: 'HTTPS://Groot.example' },
      { platform: 'email', url: 'kid@klonkt.test' }, { platform: 'email', url: 'mailto:kid@klonkt.test' }, { platform: 'website', url: '' },
    ]),
  });
  zet('oma', { description: 'Een beschrijving', profile_photo: 'https://cdn.example/oma.png', moved_to: 'https://nieuw.example/users/oma', layout: 'bestaat-niet' });
  zet('leent', { tagline: '', description: '', profile_photo: 'media/zonder-slash.png', moved_to: 'ftp://nergens', profile_links: 'geen json', ap_aliases: '{"a":1}' });
  zet('met spatie', { identity_proofs: '["x"]', mb_artist_id: 'geen-uuid' });
  zet('kapot', { identity_proofs: '[]', profile_links: '[]', title: '' });
  db.prepare('INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES (?,?,?,?,?,1)').run('m1', 's1', 'a.mp3', 'audio/a.mp3', 'audio/mpeg');
  db.prepare('INSERT INTO audio_tracks (id, site_id, title, media_id, fedi_open) VALUES (?,?,?,?,?)').run('t1', 's1', 'Open', 'm1', 1);
  db.prepare('INSERT INTO audio_tracks (id, site_id, title, media_id, fedi_open) VALUES (?,?,?,?,?)').run('t2', 's2', 'Dicht', 'm1', 0);
  const voogd = db.prepare("INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at) VALUES (?,?,?,?,?)");
  voogd.run('oma', 'ward', 'https://voogd.example/users/a', 'accepted', '2026-01-01 00:00:00');
  voogd.run('oma', 'ward', 'https://voogd.example/users/b', 'accepted', '2026-02-01 00:00:00');
  voogd.run('oma', 'ward', 'https://voogd.example/users/c', 'offered', '2026-03-01 00:00:00');
  voogd.run('leent', 'guardian', 'https://pupil.example/users/p', 'accepted', '2026-01-01 00:00:00');

  // Volgers en gevolgden, met en zonder naam, en een die in PAP verdwijnt.
  const volger = db.prepare('INSERT INTO ap_followers (slug, actor_uri, name, handle, icon, created_at) VALUES (?,?,?,?,?,?)');
  volger.run('kid', 'https://m.example/users/anna', 'Anna', '@anna@m.example', 'https://m.example/a.png', '2026-03-01 00:00:00');
  volger.run('kid', 'https://m.example/users/bob', null, null, null, '2026-03-02 00:00:00');
  volger.run('kid', actor('geschorst'), null, null, null, '2026-03-03 00:00:00');
  volger.run('kid', 'https://m.example/users/cleo', '', '@cleo@m.example', null, '2026-03-04 00:00:00');
  for (let i = 0; i < 22; i++) volger.run('oma', `https://veel.example/users/v${i}`, null, null, null, `2026-04-01 00:00:${String(i).padStart(2, '0')}`);
  const gevolgd = db.prepare('INSERT INTO ap_following (slug, actor_uri, name, handle, icon, status, created_at) VALUES (?,?,?,?,?,?,?)');
  gevolgd.run('kid', 'https://m.example/users/anna', null, null, null, 'accepted', '2026-03-01 00:00:00');
  gevolgd.run('kid', 'https://m.example/users/dirk', 'Dirk', null, 'https://m.example/d.png', 'accepted', '2026-03-02 00:00:00');
  gevolgd.run('kid', 'https://m.example/users/eva', 'Eva', '@eva@m.example', null, 'pending', '2026-03-03 00:00:00');
  db.prepare('INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, created_at) VALUES (?,?,?,?,?,?)')
    .run('https://m.example/n/1', 'kid', 'https://m.example/users/bob', 'Bob', '<p>x</p>', '2026-03-05 00:00:00');

  // Bearer-tokens: het token zelf staat in TOKENS, de database kent de hash.
  const token = db.prepare('INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)');
  for (const [naam, t] of Object.entries(TOKENS)) {
    token.run(hashToken(t.token), t.client, t.user, t.site, t.scope);
  }
  vulBerichten(db, base);
  extra(db);
  db.close();
}

/**
 * Posts, antwoorden en muziek voor /ap/notes en featured: elk pad door
 * buildNote ergens gevuld, en ergens kapot.
 */
function vulBerichten(db, base) {
  const note = (id) => `${base}/ap/notes/${id}`;
  const media = db.prepare('INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES (?,?,?,?,?,?)');
  media.run('m2', 's1', 'b.flac', 'audio/b.flac', 'audio/flac', 4000000);
  media.run('m3', 's8', '', 'audio/sub/c.ogg', 'audio/ogg', 0);
  const track = db.prepare(`INSERT INTO audio_tracks (id, site_id, title, artist, duration, media_id, position, created_at, cover_url, album,
    license, link_spotify, link_youtube, fedi_open) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)`);
  track.run('t3', 's1', 'Alleen link', null, null, null, 0, '2026-01-03 00:00:00', null, null, null, 'https://open.spotify.com/track/abc', 'ftp://geen', 0);
  track.run('t4', 's1', 'Vier', 'De Band', 200, 'm2', 2, '2026-02-01 00:00:00', '/media/t4.jpg', 'Plaat', 'CC BY 4.0', null, null, 1);
  track.run('t5', 's8', 'Kapot', null, 10, 'm3', 0, '2026-02-02 00:00:00', null, null, 'eigen', null, null, 1);
  const pl = db.prepare('INSERT INTO playlists (id, site_id, title, artist, year, cover_url, kind, created_at, release_date, mb_release_id) VALUES (?,?,?,?,?,?,?,?,?,?)');
  pl.run('pl-mix', 's1', 'Bandje', 'Diverse', null, '/media/mix.jpg', 'mixtape', '2026-01-10 00:00:00', null, null);
  pl.run('pl-album', 's1', 'Plaat-pl', 'De Band', 2026, 'https://cdn.example/plaat.png', 'album', '2026-01-15 00:00:00', null, 'mb-1');
  pl.run('pl-kapot', 's8', 'Kapot', null, null, null, 'mixtape', '2026-01-10 00:00:00', null, null);
  const pt = db.prepare('INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)');
  pt.run('pl-mix', 't4', 1); pt.run('pl-mix', 't1', 2); pt.run('pl-album', 't4', 1); pt.run('pl-kapot', 't5', 1);

  const kolommen = ['id', 'site_id', 'author_id', 'slug', 'title', 'status', 'content', 'excerpt', 'cover_image_url', 'cover_video_url', 'cover_alt',
    'pinned', 'tags', 'published_at', 'created_at', 'fan_only', 'nsfw', 'content_warning', 'language', 'poll_json', 'quote_uri', 'quote_actor',
    'ap_visibility', 'paid', 'emoji_story_json', 'c2s_attachments'];
  const insert = db.prepare(`INSERT INTO posts (${kolommen.join(', ')}) VALUES (${kolommen.map(() => '?').join(', ')})`);
  const post = (id, velden) => insert.run(...kolommen.map((k) => ({
    id, site_id: 's1', author_id: 'u1', slug: id.replace(/^n-/, ''), status: 'published', pinned: 0, created_at: '2026-03-01 09:00:00', ...velden,
  })[k] ?? null));
  const story = JSON.stringify({ cells: [{ r: 1, c: 2, e: '🐱', b: 'miauw' }, { r: 0, c: 0, e: '🌳' }], render: '/media/story.png' });
  post('n-gewoon', {
    title: 'Hallo <wereld> & co',
    content: '<p>Eerste regel\nmet #Hashtag en https://voorbeeld.example/pad.</p><img src="/media/x.png" alt="Alt"><img src="relatief.png"><video src="/media/v.mp4"></video><p>(#tweede) <a href="https://al.example">https://al.example</a></p>',
    tags: JSON.stringify(['Live Music', 'hashtag', 'x y_z', 5, null]), language: 'nl', cover_image_url: '/media/cover.jpg', cover_alt: 'Omslag',
    published_at: '2026-03-01 10:00:00', nsfw: 1, content_warning: 'Let op', quote_uri: 'https://q.example/n/1', quote_actor: 'https://q.example/users/q',
    emoji_story_json: story, pinned: 2,
    c2s_attachments: JSON.stringify([{ url: '/media/v.mp4', mediaType: 'video/mp4', name: 'Clip', poster: '/media/v.jpg' }, { url: 'https://cdn.example/x.m4a', mediaType: 'audio/mp4' }, { name: 'zonder url' }]),
  });
  post('n-audio', { title: 'Muziek', content: 'Luister [[track:t1]] en [[track:t3]] [[album:Plaat]] [[album:Leeg]] [[playlist:pl-mix]]', cover_image_url: '/media/hoes.png', cover_alt: 'Hoes', pinned: 1, published_at: '2026-03-02T08:00:00Z' });
  post('n-links', { title: null, content: 'Alleen [[track:t3]] en [[embed:https://www.youtube.com/watch?v=dQw4w9WgXcQ&amp;list=PL1234567890]]', cover_image_url: 'media/c.webp' });
  post('n-mixtape', { title: 'Het bandje', content: '[[playlist:pl-mix]]' });
  post('n-album', { title: 'De Plaat', content: '[[playlist:pl-album]]', excerpt: 'Over de plaat', tags: 'plaat, band', published_at: '2026-02-20 12:00:00' });
  post('n-paid', { title: 'Betaald', content: '<p>Eerste <b>alinea</b> &amp; meer\t \n tekst</p><p>Geheim</p> [[playlist:pl-mix]] #betaald', paid: 1, nsfw: 1, pinned: 3, created_at: '2026-03-03 00:00:00' });
  post('n-paid-excerpt', { content: '<p>Geheim</p>', excerpt: '  Korte <teaser>  ', paid: 1, published_at: '2026-03-04 00:00:00' });
  post('n-paid-leeg', { content: 'geen alinea', paid: 1 });
  post('n-poll', { title: 'Peiling', content: 'Wat vind je?', poll_json: JSON.stringify({ options: ['Ja', 'Nee', { name: 'Misschien' }, { name: '' }], endTime: '2099-01-01T00:00:00Z' }), pinned: 1, c2s_attachments: JSON.stringify([{ url: '/media/p.png', mediaType: 'image/png' }]) });
  post('n-poll-dicht', { content: 'Oud', poll_json: JSON.stringify({ options: ['A', 'B'], multiple: true, endTime: '2001-01-01T00:00:00Z' }) });
  post('n-quiet', { content: 'Stil <a href="https://m.example/@anna" class="u-url mention" data-actor="https://m.example/users/anna">@anna</a> en <a href="https://m.example/@anna" class="u-url mention" data-actor="https://m.example/users/anna">@anna</a>', ap_visibility: 'quiet', pinned: 1, quote_uri: 'ftp://geen', quote_actor: 'https://q.example/users/q' });
  post('n-fans', { content: 'Voor fans', fan_only: 1, pinned: 5 });
  post('n-friends', { content: 'Vrienden', ap_visibility: 'friends' });
  post('n-direct', { content: 'Direct', ap_visibility: 'direct', pinned: 5 });
  post('n-oma', { site_id: 's2', content: 'Van oma', pinned: 1, language: 'Nederlands' });
  post('n-tags', { content: '#a tekst #A', tags: 'a, b ,,c', language: 'pt-BR' });
  post('n-kapot', { content: 'x', c2s_attachments: '{"url":"x"}', poll_json: 'kapot', emoji_story_json: '{"cells":[]}', tags: '[kapot' });
  post('n-kapot-mix', { site_id: 's8', content: '[[playlist:pl-kapot]]' });
  post('n-datum', { site_id: 's7', content: 'x', published_at: 'garbage', pinned: 1 });
  post('a b', { content: 'Met spatie in het id', slug: 'met-spatie' });
  db.prepare("UPDATE posts SET content = 'Gewoon', pinned = 1 WHERE id = 'p1'").run();

  const stem = db.prepare('INSERT INTO poll_votes (post_id, actor_uri, choice) VALUES (?,?,?)');
  stem.run('n-poll', 'https://a.example/1', 'Ja'); stem.run('n-poll', 'https://a.example/2', 'Ja'); stem.run('n-poll', 'https://a.example/2', 'Nee');
  stem.run('n-poll-dicht', 'https://a.example/1', 'A');

  const uit = db.prepare(`INSERT INTO ap_outbox (id, site_slug, post_id, post_slug, in_reply_to, to_actor, content, created_at, language, attachments,
    visibility, to_actors, help_request, wave, away_until, emoji_story_json, context) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)`);
  const antwoord = (id, v) => uit.run(id, v.site ?? 'kid', v.post ?? 'n-gewoon', v.slug ?? 'gewoon', v.op ?? note('n-gewoon'), v.aan ?? null,
    v.content ?? '<p>Antwoord</p>', v.wanneer ?? '2026-03-02 10:00:00', v.taal ?? null, v.bijlagen ?? null, v.zicht ?? null, v.aanAllen ?? null,
    v.hulp ?? null, v.zwaai ?? null, v.weg ?? null, v.story ?? null, v.context ?? null);
  antwoord('r-public', {
    content: '<p>Antwoord <a href="http://klonkt.test/tag/tag" class="mention hashtag" rel="tag">#Tag</a> <a href="https://m.example/@anna" class="u-url mention" data-actor="https://m.example/users/anna">@anna</a></p>',
    taal: 'nl', context: 'https://klonkt.example/ctx/1', story,
    bijlagen: JSON.stringify([{ url: '/media/r.png', mediaType: 'image/png', name: 'R' }, { url: 'https://cdn.example/a.mp3', mediaType: 'audio/mpeg' }, { mediaType: 'video/mp4' }]),
  });
  antwoord('r-remote', { op: 'https://elders.example/notes/9', aan: 'https://elders.example/users/e', wanneer: '2026-03-02T11:00:00Z', slug: null });
  antwoord('r-nested', { op: note('r-public'), wanneer: '2026-03-02 12:00:00' });
  antwoord('r-friends', { zicht: 'friends', bijlagen: '[{"url":"/x","mediaType":5}]' });
  antwoord('r-direct', { zicht: 'direct', aanAllen: JSON.stringify(['https://m.example/users/anna']), hulp: 1, zwaai: 1, weg: '2026-12-31T00:00:00Z', op: null });
  antwoord('r-oma', { site: 'oma', post: 'n-oma', op: note('n-oma'), bijlagen: 'geen json' });
  antwoord('r-geschorst', { site: 'geschorst', post: 'p3', op: note('p3') });
  antwoord('r-browser', { op: 'ftp://elders', post: 'n-quiet' });
  antwoord('r-quiet', { post: 'n-quiet', op: note('n-quiet') });
  antwoord('r-badurl', { post: 'n-quiet', op: `${base}/ap/notes/%E0%A4%A` });
  antwoord('r-na', { post: 'n-quiet', op: note('n-quiet') });

  const reactie = db.prepare(`INSERT INTO ap_interactions (kind, post_id, object_uri, actor_uri, parent_uri, visibility, created_at) VALUES (?,?,?,?,?,?,?)`);
  reactie.run('reply', 'n-gewoon', 'https://m.example/notes/1', 'https://m.example/users/anna', note('n-gewoon'), 'public', '2026-03-01 11:00:00');
  reactie.run('reply', 'n-gewoon', 'https://m.example/notes/2', 'https://m.example/users/bob', note('r-public'), null, '2026-03-01 12:00:00');
  reactie.run('reply', 'n-gewoon', 'https://m.example/notes/3', 'https://m.example/users/bob', 'https://m.example/notes/1', 'public', '2026-03-01 13:00:00');
  reactie.run('reply', 'n-gewoon', 'https://m.example/notes/4', 'https://m.example/users/cleo', note('n-gewoon'), 'followers', '2026-03-01 14:00:00');
  reactie.run('reply', 'n-gewoon', 'https://m.example/notes/5', `${base}/ap/users/geschorst`, note('n-gewoon'), 'public', '2026-03-01 15:00:00');
  reactie.run('reply', 'n-gewoon', '', 'https://m.example/users/dirk', note('n-gewoon'), 'public', '2026-03-01 16:00:00');
  reactie.run('like', 'n-gewoon', 'https://m.example/notes/6', 'https://m.example/users/eva', note('n-gewoon'), 'public', '2026-03-01 17:00:00');

  // De outbox: citaat- en linkkaarten voor de eigenaar, een post van voor
  // 2000 en een track zonder datum (die sorteert Node als 1 januari 2000).
  const kaart = db.prepare('UPDATE posts SET quote_json = ?, embed_json = ? WHERE id = ?');
  kaart.run(JSON.stringify({
    url: 'https://q.example/n/1', content: '<p>Geciteerd</p>', published: '2026-01-01T00:00:00Z',
    author: { name: 'Q', handle: '@q@q.example', icon: 'https://q.example/q.png', url: 'https://q.example/users/q' },
    media: [{ url: 'https://q.example/m.png', type: 'image/png' }, { url: '' }, null, { type: 'x' }, { url: 'https://q.example/v.mp4', type: '' }],
    emojis: { blob: 'https://q.example/blob.png', 2: 'https://q.example/2.png', leeg: '' },
  }), JSON.stringify({ url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ', title: 'Video', media: [{}, { url: 'https://i.ytimg.com/x.jpg' }], author: { handle: '@yt' } }), 'n-gewoon');
  kaart.run(JSON.stringify({ url: note('p3'), author: { url: `${base}/ap/users/geschorst`, name: 'G' } }),
    JSON.stringify({ url: 'https://tube.example/w/abcdef', 'shaer:playable': false, title: '' }), 'n-audio');
  kaart.run('[1,2]', '{"url":5}', 'n-links');
  kaart.run('kapot', '{"title":"zonder url"}', 'n-poll');
  kaart.run('{"author":"tekst","url":"https://x.example/n"}', '{"url":"https://vimeo.com/76979871","author":{"name":"V"},"shaer:playerUrl":"https://oud.example/speler"}', 'n-quiet');
  kaart.run('{"url":null,"emojis":"ab","author":{"handle":5}}', null, 'n-tags');
  kaart.run(JSON.stringify({ url: note('p3'), author: { name: 'Lokaal' } }), JSON.stringify({ url: 'https://youtu.be/dQw4w9WgXcQ' }), 'n-oma');
  kaart.run(JSON.stringify({ url: 'https://q.example/n/2' }), JSON.stringify({ url: 'https://open.spotify.com/track/abc' }), 'n-fans');
  db.prepare("UPDATE sites SET external_embeds = 1 WHERE slug = 'oma'").run();
  post('n-oud', { content: 'Van vroeger', published_at: '1999-06-01 00:00:00' });
  db.prepare("INSERT INTO audio_tracks (id, site_id, title, media_id, fedi_open, created_at) VALUES ('t6','s1','Zonder datum','m1',1,NULL)").run();

  // De muziekcollecties: een gesloten track MET bestand (die ziet alleen de
  // eigenaar), een gewone playlist, een onbekende soort, een id met een spatie,
  // en een post met alleen losse tracks.
  media.run('m4', 's1', 'd.mp3', 'audio/d.mp3', 'audio/mpeg', 2500);
  track.run('t7', 's1', 'Nog dicht', 'Zelf', 61.4, 'm4', 1, '2026-02-03 00:00:00', null, null, null, null, null, 0);
  pl.run('pl-lijst', 's1', 'Lijstje', null, '2025', null, 'playlist', '2026-01-12 00:00:00', null, null);
  pl.run('pl-raar', 's1', 'Raar', 'Iemand', 1999, 'raar.jpg', 'iets', '2026-01-13 00:00:00', '1999-12-31', null);
  pl.run('pl leeg', 's1', 'Leeg', null, null, null, null, '2026-01-14 00:00:00', null, null);
  pt.run('pl-album', 't7', 2); pt.run('pl-lijst', 't6', 1); pt.run('pl-lijst', 't4', 2); pt.run('pl-raar', 't1', 1);
  post('n-losse', {
    title: 'Drie losse', content: '<p>Drie losse #Nummers en issue #12 &amp; meer</p>[[track:t6]][[track:t1]][[track:t7]][[track:t2]]',
    tags: JSON.stringify(['Los Werk', 'nummers']), cover_image_url: '/media/los.jpg', published_at: '2026-03-05 00:00:00',
  });
  post('n-lijst', { title: 'Mijn lijstje', content: '[[playlist:pl-lijst]]', excerpt: '  Een lijst  ', published_at: '2026-03-06T00:00:00Z' });
  // Niet openbaar, dus geen uitgave (shaer-gbyz, sinds 429c99ed ook in Node).
  // De losse is ouder dan n-losse, zodat hij t1 niet overneemt.
  post('n-lijst-fans', { title: 'Alleen fans', content: '<p>Geheim voor fans</p>[[playlist:pl-lijst]]', fan_only: 1, published_at: '2026-03-07 00:00:00' });
  post('n-losse-fans', { title: 'Losse fans', content: '<p>Geheim</p>[[track:t1]]', fan_only: 1, published_at: '2026-02-01 00:00:00' });
}

// ── De verzoeken ─────────────────────────────────────────────────────

function wfCases(host) {
  const wf = (resource) => `/.well-known/webfinger?resource=${encodeURIComponent(resource)}`;
  return [
    '/.well-known/host-meta',
    '/.well-known/host-meta.json',
    '/.well-known/nodeinfo',
    '/nodeinfo/2.1',
    '/nodeinfo/2.1/',
    '//.well-known/nodeinfo',
    wf(`acct:kid@${host}`),
    wf(`acct:oma@${host}`),
    wf(`oma@${host}`),
    wf(`@oma@${host}`),
    wf(`  acct:oma@${host}\n`),
    wf(`acct:${host}@${host}`),
    wf(`acct:met spatie@${host}`),
    wf(`acct:nobody@${host}`),
    wf(`acct:besloten@${host}`),
    wf(`acct:geschorst@${host}`),
    wf('acct:elders.example@elders.example'),
    wf(`https://${host}/ap/users/kid`),
    wf(`https://${host}/`),
    wf(`http://${host}`),
    wf(`https://${host}/?x=1`),
    wf('kaas'),
    wf(''),
    '/.well-known/webfinger',
    `/.well-known/webfinger?resource=acct:kid@${host}&resource=x`,
    wf(didOf(7)),
    wf(didOf(9)),
    wf(didOf(1)),
    wf('did:key:zNietBase58!!'),
    { path: '/.well-known/nodeinfo', conditional: true },
    { path: wf(`acct:kid@${host}`), conditional: true },
    { path: '/nodeinfo/2.1', method: 'HEAD' },
    // Een andere methode op een bestaand pad: Express kent geen 405. OPTIONS
    // krijgt een automatisch antwoord met Allow, de rest valt door naar de 404
    // (de pagina in de shell).
    { path: '/.well-known/nodeinfo', method: 'OPTIONS' },
    { path: wf(`acct:kid@${host}`), method: 'OPTIONS' },
    { path: '/nodeinfo/2.1', method: 'POST' },
    { path: '/.well-known/webfinger', method: 'PUT' },
  ];
}

const AP_JSON = { accept: 'application/activity+json' };

/** De actor, followers en following, en de poort op /ap/users/:slug. */
function apCases({ dev = true } = {}) {
  const ap = (p, extra = {}) => ({ ...extra, path: p, headers: { ...AP_JSON, ...(extra.headers || {}) } });
  return [
    ap('/ap/users/kid'),
    ap('/ap/users/kid/'),
    ap('/ap/users/oma'),
    ap('/ap/users/leent'),
    ap('/ap/users/met%20spatie'),
    ap('/ap/users/datum'),
    ap('/ap/users/kapot'),
    ap('/ap/users/geschorst'),
    ap('/ap/users/besloten'),
    ap('/ap/users/nobody'),
    ap('/ap/users/KID'),
    ap('/ap/users/k%C3%AFd'),
    { path: '/ap/users/%E0%A4%A', headers: AP_JSON, statusOnly: dev },
    { path: '/ap/users/%E0%A4%A/followers', statusOnly: dev },
    { path: '/ap/users/oma', headers: { accept: 'application/ld+json; profile="https://www.w3.org/ns/activitystreams"' } },
    // Een browser op de actor-URL: doorverwijzen naar het profiel (niet in PAP).
    '/ap/users/kid',
    { path: '/ap/users/oma', headers: { accept: 'text/html,application/xhtml+xml,*/*;q=0.8' } },
    { path: '/ap/users/met%20spatie', headers: { accept: 'application/json' } },
    { path: '/ap/users/oma', headers: { accept: 'text/plain;q=0.5, text/html' } },
    { path: '/ap/users/oma', method: 'HEAD' },
    { ...ap('/ap/users/kid'), conditional: true },
    { ...ap('/ap/users/kid'), method: 'HEAD' },
    { path: '/ap/users/kid', method: 'OPTIONS' },
    { path: '/ap/users/kid/followers', method: 'OPTIONS' },
    { path: '/ap/users/kid', method: 'DELETE' },
    // Followers en following: openbaar alleen een aantal.
    '/ap/users/kid/followers',
    '/ap/users/kid/following',
    '/ap/users/oma/followers',
    '/ap/users/oma/followers?page=1',
    '/ap/users/oma/followers?page=2',
    '/ap/users/oma/followers?page=abc',
    '/ap/users/oma/followers?page=0x2',
    '/ap/users/oma/followers?page=1e21',
    '/ap/users/oma/followers?page=2&page=3',
    '/ap/users/oma/following',
    '/ap/users/besloten/followers',
    '/ap/users/nobody/following',
    { path: '/ap/users/oma/followers', conditional: true },
    // De eigenaar ziet de lijst, verrijkt alleen op verzoek (FEP-9876).
    { path: '/ap/users/kid/followers', headers: bearer('eigenaar') },
    { path: '/ap/users/kid/followers', headers: { ...bearer('eigenaar'), prefer: 'return=representation' } },
    { path: '/ap/users/kid/following', headers: { ...bearer('lezen'), prefer: 'return=representation' } },
    { path: '/ap/users/kid/following?page=1', headers: bearer('eigenaar') },
    { path: '/ap/users/kid/followers', headers: bearer('oma') },
    // De poort: onbekend token, verkeerde scope, kale header, ander schema.
    { path: '/ap/users/kid/followers', headers: { authorization: 'Bearer onbekend-token-dat-lang-genoeg-is' } },
    { path: '/ap/users/kid/followers', headers: { authorization: 'Bearer' } },
    { path: '/ap/users/kid/followers', headers: { authorization: 'Bearer kort' } },
    { path: '/ap/users/kid/followers', headers: { authorization: 'Basic dTE6eA==' } },
    { path: '/ap/users/kid/followers', headers: bearer('deur') },
    { path: '/ap/users/kid/nog-geen-route', headers: { authorization: 'Bearer onbekend-token-dat-lang-genoeg-is' } },
    { path: '/ap/users/kid/outbox', method: 'POST', headers: bearer('lezen') },
    { path: '/ap/users/geschorst/followers', headers: bearer('geschorst') },
    '/ap/users/kid/follow',
    '/ap/users/oma/follow',
    '/ap/users/nobody/follow',
    { path: '/ap/users/kid/follow-qr.png', lijf: false, koppen: ['content-type', 'cache-control'] },
    '/ap/users/kid/door',
    '/ap/users/kid/migration',
    '/ap/users/kid/moves',
  ];
}

/** De berichten: /ap/notes, de replies en featured. */
function noteCases({ dev = true } = {}) {
  const ap = (p, extra = {}) => ({ ...extra, path: p, headers: { ...AP_JSON, ...(extra.headers || {}) } });
  const notes = ['n-gewoon', 'n-audio', 'n-links', 'n-mixtape', 'n-album', 'n-paid', 'n-paid-excerpt', 'n-paid-leeg', 'n-poll', 'n-poll-dicht',
    'n-quiet', 'n-oma', 'n-tags', 'n-kapot', 'n-kapot-mix', 'p1', 'p3', 'a%20b', 'n-fans', 'n-friends', 'n-direct', 'p2', 'nobody', 'a%2Fb',
    'r-public', 'r-remote', 'r-nested', 'r-oma', 'r-geschorst', 'r-browser', 'r-friends', 'r-direct'];
  return [
    ...notes.map((id) => ap(`/ap/notes/${id}`)),
    ap('/ap/notes/n-gewoon/'),
    { ...ap('/ap/notes/n-gewoon'), conditional: true },
    { ...ap('/ap/notes/n-gewoon'), method: 'HEAD' },
    { path: '/ap/notes/%E0%A4%A', headers: AP_JSON, statusOnly: dev },
    // Een browser: naar de post, of naar waar een antwoord op antwoordt.
    '/ap/notes/n-gewoon',
    { path: '/ap/notes/n-gewoon', headers: { accept: 'text/html' } },
    '/ap/notes/r-public',
    '/ap/notes/r-browser',
    '/ap/notes/n-fans',
    // Een direct of friends-only antwoord: alleen de schrijver zelf.
    ap('/ap/notes/r-friends', { headers: bearer('eigenaar') }),
    ap('/ap/notes/r-direct', { headers: bearer('eigenaar') }),
    ap('/ap/notes/r-direct', { headers: bearer('lezen') }),
    ap('/ap/notes/r-direct', { headers: bearer('oma') }),
    ap('/ap/notes/r-direct', { headers: bearer('deur') }),
    ap('/ap/notes/r-direct', { headers: { authorization: 'Bearer onbekend-token-dat-lang-genoeg-is' } }),
    // De antwoorden eronder.
    '/ap/notes/n-gewoon/replies',
    '/ap/notes/n-gewoon/replies?page=2',
    '/ap/notes/r-public/replies',
    '/ap/notes/n-quiet/replies',
    '/ap/notes/nobody/replies',
    '/ap/notes/a%20b/replies',
    '/ap/notes/p3/replies',
    '/ap/notes/n-oma/replies',
    { path: '/ap/notes/%E0%A4%A/replies', statusOnly: dev },
    // Vastgezet.
    '/ap/users/kid/featured',
    '/ap/users/kid/featured?page=1',
    '/ap/users/kid/featured?page=2',
    '/ap/users/oma/featured',
    '/ap/users/besloten/featured',
    '/ap/users/nobody/featured',
    '/ap/users/kapot/featured',
    { path: '/ap/users/datum/featured', statusOnly: true },
    { path: '/ap/users/kid/featured', conditional: true },
  ];
}

/** De outbox: openbaar, voor de eigenaar, en doorbladeren. */
function outboxCases({ pap = false } = {}) {
  const kid = '/ap/users/kid/outbox';
  return [
    kid,
    ...['1', '2', '3', '0x2', 'abc', '1e17', '1e300'].map((n) => `${kid}?page=${n}`),
    // De byline van de hoofdsite wijst naar /, zoals de actor (shaer-o4xw,
    // sinds 429c99ed ook in Node).
    { path: kid, headers: bearer('eigenaar') },
    { path: `${kid}?page=2`, headers: bearer('eigenaar') },
    { path: kid, headers: bearer('lezen') },
    { path: kid, headers: bearer('deur') },
    { path: kid, headers: bearer('oma') },
    { path: '/ap/users/oma/outbox', headers: bearer('oma') },
    '/ap/users/oma/outbox',
    '/ap/users/besloten/outbox',
    { path: '/ap/users/besloten/outbox', headers: bearer('eigenaar') },
    '/ap/users/nobody/outbox',
    // Niet /ap/users/kapot/outbox: de track-Create leest daar de onleesbare
    // aanmaakdatum van de site, en Node blijft dan hangen (Rust: 500).
    '/ap/users/geschorst/outbox',
    { path: '/ap/users/geschorst/outbox', headers: bearer('geschorst') },
    '/ap/users/met%20spatie/outbox',
    `${kid}/`,
    { path: kid, conditional: true },
    { path: kid, method: 'HEAD' },
  ];
}

/** De muziek als collecties: open, voor de eigenaar, en wat ontbreekt. */
function muziekCases({ dev = true } = {}) {
  const kid = '/ap/users/kid';
  const eigen = bearer('eigenaar');
  const verrijkt = { prefer: 'return=representation' };
  return [
    `${kid}/tracks`, `${kid}/tracks?page=1`, `${kid}/tracks?page=2`, `${kid}/tracks/`,
    { path: `${kid}/tracks`, headers: eigen },
    { path: `${kid}/tracks`, headers: bearer('lezen') },
    { path: `${kid}/tracks`, headers: bearer('oma') },
    { path: `${kid}/tracks`, headers: bearer('deur') },
    { path: `${kid}/tracks`, conditional: true },
    { path: `${kid}/tracks`, method: 'HEAD' },
    '/ap/users/oma/tracks', '/ap/users/besloten/tracks', '/ap/users/nobody/tracks', '/ap/users/geschorst/tracks', '/ap/users/met%20spatie/tracks',
    // Niet /ap/users/kapot/tracks en /playlists/pl-kapot: de Audio leest daar
    // de onleesbare aanmaakdatum van de site, en die routes zijn async in
    // Node, dus die blijft hangen (Rust: 500). De synchrone geven allebei 500.
    ...['t1', 't4', 't6', 't7', 't2', 't3', 'nergens'].map((id) => `${kid}/tracks/${id}`),
    { path: `${kid}/tracks/t7`, headers: eigen },
    '/ap/users/oma/tracks/t2',
    { path: '/ap/users/kapot/tracks/t5', statusOnly: dev },
    { path: `${kid}/tracks/%E0%A4%A`, statusOnly: dev },
    `${kid}/library`, `${kid}/library?page=1`, `${kid}/library?page=2`, '/ap/users/oma/library', '/ap/users/nobody/library',
    { path: `${kid}/library`, headers: eigen },
    { path: '/ap/users/kapot/library', statusOnly: dev },
    `${kid}/library/followers`, `${kid}/library/followers?page=1`, '/ap/users/nobody/library/followers',
    `${kid}/playlists`, `${kid}/playlists?page=1`,
    { path: `${kid}/playlists`, headers: verrijkt },
    { path: `${kid}/playlists?page=1`, headers: verrijkt },
    { path: `${kid}/playlists`, conditional: true },
    '/ap/users/oma/playlists', '/ap/users/kapot/playlists', '/ap/users/nobody/playlists',
    // Node zette Vary: Prefer al voor de fout; de 500 van Rust heeft hem niet.
    { path: '/ap/users/kapot/playlists', headers: verrijkt, statusOnly: true },
    ...['pl-album', 'pl-raar', 'pl%20leeg', 'nergens'].map((id) => `${kid}/playlists/${id}`),
    // Bewust anders: Node leende het hele lijf van de betaalde n-paid (ook
    // "Geheim", achter de betaalmuur) en de titel en tekst van de fans-only
    // n-lijst-fans. Rust leent alleen wat de post zelf openbaar laat zien.
    { path: `${kid}/playlists/pl-mix` },
    { path: `${kid}/playlists/pl-lijst` },
    { path: `${kid}/playlists/pl-album`, headers: eigen },
    { path: `${kid}/playlists/pl-mix`, headers: eigen },
    `${kid}/playlists/pl-album?page=2`,
    '/ap/users/oma/playlists/pl-mix',
    { path: `${kid}/playlists/%E0%A4%A`, statusOnly: dev },
    ...['n-losse', 'n-audio', 'n-links', 'n-mixtape', 'n-album', 'p1', 'p2', 'nergens', 'a%20b'].map((id) => `${kid}/posts/${id}/tracks`),
    { path: `${kid}/posts/n-losse-fans/tracks` },
    '/ap/users/oma/posts/n-losse/tracks',
    { path: `${kid}/posts/%E0%A4%A/tracks`, statusOnly: dev },
  ];
}

/** Een server op de URL van het profiel of een post: naar de AP-vorm. */
/**
 * Sessies en inloggen. Elke server maakt bij het inloggen zijn eigen sessie in
 * dezelfde database; `bewaar` onthoudt beide cookies, en `koek: 'naam:node'`
 * stuurt daarna die van Node naar BEIDE servers (en `:rust` die van Rust).
 * Zo leest Rust een sessie van Node en Node een van Rust: bij de overstap
 * blijft iedereen ingelogd.
 *
 * `koppen`: van de headers alleen deze vergelijken (en verder de status en
 * de body); `lijf: false`: de body niet.
 */
function authCases({ pap = false, base }) {
  const form = (body, extra = {}) => ({ method: 'POST', path: '/auth/login', body, headers: { 'content-type': 'application/x-www-form-urlencoded', ...extra } });
  const host = new URL(base).host;
  const kwaad = { origin: 'https://kwaad.example' };
  return [
    { path: '/auth/login' },
    { path: '/auth/login?next=%2Fdaar' },
    { ...form('username=u1&password=geheim&next=%2Fdaar'), bewaar: 'god' },
    { path: '/auth/login?next=%2Fx', koek: 'god:node' },
    { path: '/auth/login', koek: 'god:rust' },
    { path: '/auth/login?next=%2F%2Fkwaad.example', koek: 'god:rust' },
    { path: '/auth/login?next=a&next=b', koek: 'god:node' },
    { path: '/auth/login?switch=1', koek: 'god:rust' },
    { path: '/auth/admin?next=%2Fy', koek: 'god:node' },
    { path: '/auth/register?next=%2Fz', koek: 'god:rust' },
    { path: '/auth/register?next=%2Fz' },
    { path: '/auth/reset-request', koek: 'god:node' },
    { path: '/auth/reset-request' },
    // Aanmelden kan alleen in PAP; daarbuiten is het de kale 404 van sendStatus.
    { path: '/auth/enroll' },
    // Een htmx-verzoek en ?partial=1 krijgen de pagina zonder shell, met de
    // chrome out-of-band en de titel in HX-Trigger-After-Settle.
    { path: '/nergens', headers: { 'hx-request': 'true' } },
    // Zonder sessie: de bel van een beheerder komt pas in ronde 2.
    { path: '/nergens?partial=1' },
    { path: '/auth/login', headers: { 'hx-request': 'true', 'hx-target': 'main' } },
    { path: '/owa/logout?next=%2Fterug', koek: 'god:rust' },
    { path: '/auth/login', koek: 'god:onzin' },
    { path: '/ap/users/kid', koek: 'god:rust', headers: AP_JSON },
    // Een vreemde Origin wijzigt niets; zonder Origin geen browser.
    form('username=u1&password=geheim', kwaad),
    { method: 'POST', path: '/nergens', headers: kwaad },
    { method: 'POST', path: '/nergens', headers: { origin: 'null' } },
    { method: 'DELETE', path: '/ap/users/kid', headers: kwaad },
    { method: 'PUT', path: '/.well-known/webfinger', headers: kwaad },
    { method: 'POST', path: '/nergens', headers: { origin: `http://${host}` } },
    { method: 'OPTIONS', path: '/auth/login' },
    { method: 'OPTIONS', path: '/auth/logout' },
    // Een kijker: alles zien, niets wijzigen, ook niet met een POST uitloggen.
    { ...form('username=kijk&password=geheim'), bewaar: 'kijk' },
    { method: 'POST', path: '/nergens', koek: 'kijk:node' },
    { method: 'POST', path: '/nergens', koek: 'kijk:rust', headers: { 'hx-request': 'true' } },
    { method: 'POST', path: '/auth/logout', koek: 'kijk:rust' },
    { method: 'DELETE', path: '/ap/users/kid', koek: 'kijk:node' },
    // Een GET mag wel: de 404, met het menu van een kijker.
    { path: '/nergens', koek: 'kijk:rust' },
    { path: '/auth/logout', koek: 'kijk:rust' },
    { method: 'POST', path: '/nergens', koek: 'kijk:rust' },
    { ...form('username=demo&password=geheim'), bewaar: 'demo' },
    { method: 'POST', path: '/nergens', koek: 'demo:node' },
    // Uitloggen met een POST, en de sessie is weg op beide servers.
    { method: 'POST', path: '/auth/logout', koek: 'god:node', headers: { origin: `http://${host}` } },
    { path: '/auth/admin', koek: 'god:node' },
    { path: '/auth/admin', koek: 'god:rust' },
    { path: '/auth/logout', koek: 'god:rust' },
    { path: '/auth/admin', koek: 'god:rust' },
    // Mislukte pogingen tellen, een gelukte niet; de zesde is te veel.
    form('username=u1&password=fout'),
    form('username=u1'),
    form('username=google&password=geheim'),
    { ...form('username=u2&password=geheim'), bewaar: pap ? undefined : 'lid' },
    form('', { 'content-type': 'application/json' }),
    { ...form('{"username":"u1@t","password":"geheim"}', { 'content-type': 'application/json' }), bewaar: 'json' },
    form('username=u1&password=fout'),
    form('username=u1&password=geheim'),
    form('username=u1&password=geheim', { 'hx-request': 'true' }),
  ];
}

/**
 * De Cirkel: uitgelichte accounts (auto_boost) en wat de site zelf boostte.
 * Rijen met elke zichtbaarheid, titels uit <strong>, uit tekst en uit de
 * naam, media in elke vorm, en met `veel` meer dan vijf leden (de modal).
 */
function cirkelSeed(db, { veel }) {
  const anna = 'https://m.example/users/anna', dirk = 'https://m.example/users/dirk';
  const volg = db.prepare('UPDATE ap_following SET auto_boost = 1, url = ? WHERE slug = ? AND actor_uri = ?');
  volg.run(null, 'kid', anna);
  volg.run('https://m.example/@dirk', 'kid', dirk);
  if (veel) {
    const lid = db.prepare("INSERT INTO ap_following (slug, actor_uri, name, url, icon, status, auto_boost) VALUES ('kid', ?, ?, ?, ?, 'accepted', 1)");
    lid.run('https://x.example/users/1', 'Zoë <b>', 'https://x.example/@1', 'https://x.example/1.png');
    lid.run('https://x.example/users/2', '', 'javascript:alert(1)', 'ftp://x.example/2.png');
    lid.run('https://x.example/users/3', 'émile', null, null);
    lid.run('https://x.example/users/4', '🎵 muziek', 'https://x.example/@4', null);
    lid.run('https://x.example/users/5', 'Bert', 'https://x.example/@5', null);
  }
  const rij = db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, author_handle, content, url, published, media_json, nsfw, cw, visibility, created_at)
    VALUES (?, 'kid', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`);
  const r = (id, v) => rij.run(id, v.van ?? anna, v.naam ?? null, v.handle ?? null, v.tekst ?? null, v.url ?? null, v.op ?? null, v.media ?? null,
    v.nsfw ?? 0, v.cw ?? null, v.zicht === undefined ? 'public' : v.zicht, v.gemaakt ?? '2026-01-01 00:00:00');
  r('https://m.example/n/a1', { naam: 'Anna', tekst: '<p> <STRONG>Titel &amp; <em>zo</em></STRONG></p><p>rest</p>', url: 'https://m.example/@anna/1',
    op: '2026-03-10T10:00:00Z', media: JSON.stringify([{ url: 'https://m.example/v.mp4', type: 'Video' }, { url: 'https://m.example/i.png', type: 'Image' }]) });
  r('https://m.example/n/a2', { handle: '@anna@m.example', tekst: `RE: https://x.example/n/9 <p>Een antwoord ${'lang '.repeat(30)}</p>`, url: 'javascript:alert(1)',
    op: '2026-03-09 08:00:00', media: '"[]"', nsfw: 1, cw: 'Let <op>' });
  r('https://m.example/n/a3', { naam: '', handle: '', tekst: '', op: null, gemaakt: '2026-03-08 00:00:00',
    media: JSON.stringify([{ url: 'https://m.example/x.mp3', type: 'Audio' }, { url: 'https://m.example/y.jpg' }]) });
  r('https://m.example/n/a4', { naam: 'Anna', tekst: '<p>Niet in openbare tijdlijnen</p>', zicht: 'unlisted', op: '2026-03-07T00:00:00Z' });
  r('https://m.example/n/a5', { naam: 'Anna', tekst: '<p>Nog niet nagekeken</p>', zicht: null, op: '2026-03-07T00:00:00Z' });
  r('https://m.example/n/a6', { naam: 'Anna', tekst: '<p>Vrienden</p>', zicht: 'friends', op: '2026-03-07T00:00:00Z' });
  r('https://m.example/n/d1', { van: dirk, naam: 'Dirk', tekst: `<p>${'a'.repeat(89)}😀 en verder</p>`, op: '2026-03-06T00:00:00Z',
    media: JSON.stringify([1, 'x', { url: 5 }, { url: 'https://m.example/d.gif', type: 'image/gif' }]) });
  r('https://m.example/n/d2', { van: dirk, naam: 'Dirk', tekst: 'https://kaal.example/link en tekst', op: 'geen datum', media: '{kapot' });
  // Van iemand die we niet volgen, maar wel boostten: 'unlisted' mag dan.
  r('https://o.example/n/b1', { van: 'https://o.example/users/olga', naam: 'Olga', tekst: '<p>Geboost</p>', zicht: 'unlisted', op: '2026-01-01T00:00:00Z' });
  r('https://o.example/n/b2', { van: 'https://o.example/users/olga', naam: 'Olga', tekst: '<p>Alleen geliket</p>', op: '2026-03-11T00:00:00Z' });
  const reactie = db.prepare('INSERT INTO ap_my_reactions (site_slug, target_uri, kind, created_at) VALUES (?,?,?,?)');
  reactie.run('kid', 'https://o.example/n/b1', 'boost', '2026-03-12 00:00:00');
  reactie.run('kid', 'https://o.example/n/b2', 'like', '2026-03-12 00:00:00');
  reactie.run('kid', 'https://o.example/n/weg', 'boost', '2026-03-12 00:00:00');
  // Een andere site telt niet mee.
  db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, published, visibility)
    VALUES ('https://m.example/n/oma', 'oma', ?, 'Anna', '<p>Van oma</p>', '2026-03-13T00:00:00Z', 'public')`).run(anna);
}

function cirkelCases() {
  return [
    ...['/cirkel', '/CIRKEL/', '/cirkel?append=1', '/cirkel?append=1&offset=2', '/cirkel?offset=-5', '/cirkel?offset=abc', '/cirkel?offset=3x',
      '/cirkel?offset=99999999999999999999', '/cirkel?offset=99999999999999999999&append=1', '/cirkel?append=true', '/cirkel?offset[]=1', '/cirkel/x',
    ].map((p) => ({ path: p })),
    { path: '/cirkel?partial=1', headers: { 'hx-request': 'true' } },
    { method: 'HEAD', path: '/cirkel' },
    { method: 'POST', path: '/cirkel', headers: { origin: 'http://klonkt.test' } },
    { method: 'POST', path: '/auth/login', body: 'username=u1&password=geheim', headers: { 'content-type': 'application/x-www-form-urlencoded' }, bewaar: 'cirkelbaas' },
    { path: '/cirkel', koek: 'cirkelbaas:node' },
    { path: '/cirkel', koek: 'cirkelbaas:rust' },
  ];
}

/**
 * Zoeken: posts in de FTS-index (zoals toPlainText ze schreef), met elke
 * zichtbaarheid, een betaalde, een concept en een van een andere site.
 */
function zoekSeed(db) {
  const fts = db.prepare('INSERT INTO posts_fts (content, title, author, post_id) VALUES (?,?,?,?)');
  fts.run('Eerste regel met #Hashtag en https://voorbeeld.example/pad. Hallo wereld &amp; co', 'Hallo <wereld> & co', 'u1', 'n-gewoon');
  fts.run('Luister [[track:t1]] en > een citaat over muziek ![hoes](/media/h.png) **vet** `code` ~weg~', 'Muziek', 'u1', 'n-audio');
  fts.run('Voor fans en muziek', '', 'u1', 'n-fans');
  fts.run('Vrienden en muziek', '', 'u1', 'n-friends');
  fts.run('Direct en muziek', '', 'u1', 'n-direct');
  fts.run('Eerste alinea & meer tekst Geheim muziek', 'Betaald', 'u1', 'n-paid');
  fts.run('Geheim muziek', '', 'u1', 'n-paid-excerpt');
  fts.run('Van oma muziek', '', 'u1', 'n-oma');
  fts.run('Wat < vind > je van muziek?', 'Peiling', 'u1', 'n-poll');
  fts.run('muziek', 'Leeg fragment', 'u1', 'n-leeg-fragment');
  fts.run('Concept muziek', 'Concept', 'u1', 'n-concept');
  fts.run('Zonder post muziek', 'Weg', 'u1', 'n-bestaat-niet');
  db.prepare("INSERT INTO posts (id, site_id, author_id, slug, title, status, content, excerpt) VALUES ('n-concept', 's1', 'u1', 'concept', 'Concept', 'draft', 'x', null)").run();
  db.prepare("INSERT INTO posts (id, site_id, author_id, slug, title, status, content, excerpt, published_at) VALUES ('n-leeg-fragment', 's1', 'u1', 'leeg-fragment', 'Leeg fragment', 'published', 'muziek', ?, '2026-01-05 00:00:00')")
    .run(`Een <excerpt> & ${'lang '.repeat(40)}😀`);
  // Een nummer zonder bestand telt niet; een met een % in de titel wel.
  db.prepare("INSERT INTO audio_tracks (id, site_id, title, artist, album, media_id, play_count) VALUES ('z6', 's1', '50% _korting_', 'Band\\x', null, 'm1', 3)").run();
  db.prepare("INSERT INTO audio_tracks (id, site_id, title, artist, album, media_id, play_count) VALUES ('z7', 's1', '', 'Muziekband', 'Los', 'm2', 9)").run();
  db.prepare("INSERT INTO audio_tracks (id, site_id, title, artist, media_id) VALUES ('z8', 's2', 'Open elders', 'De Band', 'm1')").run();
}

function zoekCases() {
  const login = (wie, naam) => ({ method: 'POST', path: '/auth/login', body: `username=${wie}&password=geheim`,
    headers: { 'content-type': 'application/x-www-form-urlencoded' }, bewaar: naam });
  const q = (x) => `/search?q=${encodeURIComponent(x)}`;
  const r = (x) => `/search/results?q=${encodeURIComponent(x)}`;
  return [
    ...['/search', '/search?q=', '/search?q=%20%20', q('hallo'), q('Hallo wereld'), q('muziek'), q('MUZ'), q('geheim'), q('fans'), q('vrienden'),
      q('direct'), q('oma'), q('concept'), q('weg'), q('open'), q('band'), q('vier'), q('plaat'), q('50%'), q('_'), q('\\'), q('los'),
      q('arch'), q('archive'), q('ARCHIEF'), q('!!'), q('"OR" NEAR('), q('a*b'), q('wereld!'), q('ç'), q('<script>'),
      '/search?q[]=hallo&q[]=wereld', '/search?q[x]=1', '/search?q=hallo&q=wereld', q('x'.repeat(3000)), q('😀'.repeat(1025)),
      '/SEARCH/?q=hallo', '/search/?q=hallo', '/search/x', '/search/results/x',
      q('https://nergens.example/n/1'), q('@iemand@nergens.example'), q('iemand@nergens'), q('http://localhost/x'),
      '/search/results', r('a'), r(' a '), r('ha'), r('muziek'), r('open'), r('niets hier'), r('https://nergens.example/n/1'), r('😀'),
      '/search/results/?q=ha', '/SEARCH/RESULTS?q=ha', '/search/results?q[]=muziek',
    ].map((p) => ({ path: p })),
    { method: 'HEAD', path: q('muziek') },
    { method: 'HEAD', path: r('muziek') },
    { method: 'POST', path: q('muziek'), headers: { origin: 'http://klonkt.test' } },
    { path: q('muziek') + '&partial=1', headers: { 'hx-request': 'true' } },
    { path: q('archief'), headers: { 'accept-language': 'en-US' } },
    { path: r('muziek'), headers: { 'accept-language': 'de' } },
    login('u2', 'zoeklid'),
    { path: q('muziek'), koek: 'zoeklid:node' }, { path: r('muziek'), koek: 'zoeklid:rust' },
    { path: q('https://nergens.example/n/1'), koek: 'zoeklid:node' },
    login('kijk', 'zoekkijker'),
    { path: q('muziek'), koek: 'zoekkijker:rust' },
    login('u1', 'zoekbaas'),
    { path: q('muziek'), koek: 'zoekbaas:node' }, { path: r('geheim'), koek: 'zoekbaas:rust' },
    { path: q('https://nergens.example/n/1#x'), koek: 'zoekbaas:node' },
    { path: r('@iemand@nergens.example'), koek: 'zoekbaas:rust' },
    // De taal van de pagina's in de lijst komt uit de sessie, niet uit het account.
    { path: '/lang/en', koek: 'zoekbaas:node' }, { path: r('archive'), koek: 'zoekbaas:node' },
  ];
}

/** De kleine openbare pagina's: tag, soort, auteur, changelog en taal. */
function lijstCases() {
  const ref = (r) => ({ referer: r });
  return [
    ...['/tag/Live%20Music', '/tag/livemusic', '/TAG/LiveMusic/', '/tag/%23%23plaat', '/tag/x%20y_z', '/tag/5', '/tag/a', '/tag/onbekend',
      '/tag/%20', '/tag/%23', '/tag/a/b', '/tag', '/tag/', '/tags/a',
      '/type/post', '/type/FOTO', '/type/audio/', '/type/onzin', '/type/%20foto', '/type',
      '/users/u1', '/users/kijk', '/users/onbekend', '/users/%20', '/Users/U1',
      '/changelog', '/CHANGELOG/', '/changelog?x=1', '/cirkel',
      '/feed.xml', '/manifest.webmanifest',
    ].map((p) => ({ path: p })),
    // De kapotte datums laten Atom en de sitemap gooien (de 500 met de stack).
    { path: '/atom.xml', statusOnly: true }, { path: '/sitemap.xml', statusOnly: true },
    { path: '/tag/%E0', statusOnly: true },
    { method: 'HEAD', path: '/tag/livemusic' },
    { method: 'POST', path: '/tag/livemusic', headers: { origin: 'http://klonkt.test' } },
    { path: '/tag/livemusic?partial=1', headers: { 'hx-request': 'true' } },
    { path: '/tag/livemusic', koek: 'baas:node' },
    { path: '/type/foto', koek: 'lid:rust' },
    { path: '/users/u1', koek: 'kijker:node' },
    { path: '/changelog', headers: { 'accept-language': 'de-DE,de;q=0.9' } },
    { path: '/changelog', headers: { 'accept-language': 'en-GB' } },
    { path: '/changelog', koek: 'baas:node' },
    // De taal: in de sessie, en terug naar waar je vandaan kwam (alleen een pad).
    { path: '/lang/de' },
    { path: '/lang/en?r=/archive' },
    { path: '/lang/xx?r=//kwaad.example/x' },
    { path: '/lang/de?r=https://kwaad.example/' },
    { path: '/lang/de?r[]=/a' },
    { path: '/lang/de', headers: ref('http://klonkt.test/gewoon?x=1#y') },
    { path: '/lang/de', headers: ref('https://kwaad.example/pad?q=%20a') },
    { path: '/lang/de', headers: ref('javascript:alert(1)') },
    { path: '/lang/de', headers: ref('geen url') },
    { path: '/LANG/en/' },
    { path: '/lang/%E0', statusOnly: true },
    { method: 'HEAD', path: '/lang/de' },
    { path: '/lang/de', bewaar: 'taal' },
    { path: '/changelog', koek: 'taal:eigen' },
    { path: '/tag/livemusic', koek: 'taal:eigen' },
  ];
}

/** `/` in PAP: geen site, dus naar het inloggen, het beheer (de beheerder)
 * of het eigen account (een kijker). Een gelukte login telt niet mee voor de
 * limiet van authCases. */
function papRootCases() {
  const login = (wie, naam) => ({ method: 'POST', path: '/auth/login', body: `username=${wie}&password=geheim`,
    headers: { 'content-type': 'application/x-www-form-urlencoded' }, bewaar: naam });
  return [
    { path: '/' }, { method: 'HEAD', path: '/' }, { path: '/', headers: { accept: AP_JSON.accept } },
    { path: '/?x=1', headers: { 'hx-request': 'true' } },
    login('u1', 'papbaas'), { path: '/', koek: 'papbaas:node' }, { path: '/', koek: 'papbaas:rust' },
    login('kijk', 'papkijker'), { path: '/', koek: 'papkijker:node' }, { path: '/', koek: 'papkijker:rust' },
    // De taalkeuze hangt ook in PAP; tag, soort, auteur, changelog en Cirkel niet.
    { path: '/lang/en?r=/admin' }, { path: '/lang/de', koek: 'papbaas:node' },
    ...['/tag/x', '/type/post', '/users/u1', '/changelog', '/cirkel',
      '/feed.xml', '/sitemap.xml', '/manifest.webmanifest', '/favicon.svg', '/sw.js', '/og/kid.png'].map((p) => ({ path: p })),
    // De statische bestanden hangen ook in PAP; /media daar zonder cache.
    ...statischCases({ kort: true }),
  ];
}

function mensenCases() {
  const ap = (p, accept = AP_JSON.accept) => ({ path: p, headers: { accept } });
  return [
    ap('/'), ap('/gewoon'), ap('/gewoon/'), ap('//gewoon?x=1'), ap('/een'), ap('/direct'), ap('/met-spatie'),
    ap('/gewoon', 'application/ld+json; profile="https://www.w3.org/ns/activitystreams"'),
    ap('/gewoon', 'application/activity+json, text/html'),
    ap('/gewoon', 'text/plain, application/activity+json'),
    // Wat niet naar een Note gaat, valt door naar de pagina's: de 404, de
    // vriendenpoort, de 403 van een concept.
    ap('/onbekend'),
    ap('/a/b'),
    ap('/fans'),
    ap('/twee'),
    { method: 'HEAD', path: '/gewoon', headers: { accept: AP_JSON.accept } },
  ];
}

/**
 * De pagina's van een site: de voorpagina als gast, als lid, als beheerder
 * (met de bel) en als kijker, en "meer laden". Een eigen profiel, zodat de
 * aanmeldingen hier niet tellen voor de rate limit van `authCases`.
 */
function paginaCases() {
  const login = (wie, naam) => ({ ...stuur('/auth/login', `username=${wie}&password=geheim`), bewaar: naam });
  return [
    { path: '/' },
    { method: 'HEAD', path: '/' },
    { path: '/', headers: { 'hx-request': 'true' } },
    { path: '/?append=1' },
    { path: '/?append=1&offset=1' },
    { path: '/?append=1&offset=72' },
    { path: '/?offset=abc' },
    { path: '/?offset=-5&append=1' },
    { path: '/?append=1&append=1' },
    { path: '/?offset=1e3&append=1' },
    login('u1', 'baas'),
    { path: '/', koek: 'baas:node' },
    { path: '/', koek: 'baas:rust', headers: { 'hx-request': 'true' } },
    { path: '/?append=1', koek: 'baas:rust' },
    login('u2', 'lid'),
    { path: '/', koek: 'lid:node' },
    login('kijk', 'kijker'),
    { path: '/', koek: 'kijker:rust' },
    { path: '/archive' },
    { path: '/ARCHIVE/' },
    { path: '/archive?partial=1', headers: { 'hx-request': 'true' } },
    { method: 'HEAD', path: '/archive' },
    { path: '/archive', koek: 'baas:node' },
    { path: '/archive/x' },
    // De pagina van één bericht: gewoon, met reacties, muziek, een peiling,
    // de betaalde poort en de vriendenpoort; een concept (403), een post voor
    // alleen de mensen erin en een gereserveerd woord (404).
    ...['/een', '/een/', '/gewoon', '/audio', '/links', '/mixtape', '/album', '/paid', '/paid-excerpt', '/paid-leeg', '/poll',
      '/poll-dicht', '/quiet', '/fans', '/friends', '/direct', '/twee', '/tags', '/kapot', '/met-spatie', '/oud', '/losse',
      '/lijst', '/lijst-fans', '/losse-fans', '/datum-kapot', '/datum-getal', '/oudjaar', '/onbekend', '/EEN', '/comments',
      '/a%2Fb', '/een?u=nep'].map((p) => ({ path: p })),
    // Niet te decoderen: de 400 van de router, met in ontwikkeling een stack.
    { path: '/%E0', statusOnly: true },
    { path: '/gewoon?partial=1', headers: { 'hx-request': 'true' } },
    { method: 'HEAD', path: '/gewoon' },
    { path: '/fans?owa_error=1' },
    { path: '/gewoon', koek: 'baas:node' },
    { path: '/twee', koek: 'baas:rust' },
    { path: '/direct', koek: 'baas:node' },
    { path: '/paid-excerpt', koek: 'baas:rust' },
    { path: '/fans', koek: 'lid:node' },
    { path: '/twee', koek: 'lid:rust' },
    { path: '/poll', koek: 'kijker:node' },
  ];
}

/**
 * De wardmodus: kid heeft guardians. Een bezoeker ziet op `/` alleen het
 * profiel, elke andere pagina stuurt terug, wat geen pagina is krijgt een
 * lege 404. De beheerder en een kijker zien alles.
 */
function wardCases() {
  const login = (wie, naam) => ({ ...stuur('/auth/login', `username=${wie}&password=geheim`), bewaar: naam });
  return [
    { path: '/' },
    { method: 'HEAD', path: '/' },
    { path: '/', headers: { 'hx-request': 'true' } },
    { path: '/een' },
    { path: '/een', headers: { 'hx-request': 'true' } },
    { path: '/een', headers: { accept: 'application/json' } },
    { path: '/een', headers: { accept: '*/*' } },
    { method: 'POST', path: '/een', headers: { origin: 'http://klonkt.test' } },
    { path: '/archive' },
    { path: '/auth/login' },
    { path: '/robots.txt', statusOnly: true },
    { path: '/authx' },
    // De content negotiation hangt voor de poort: ook een ward-site wijst een
    // server naar zijn actor.
    { path: '/', headers: AP_JSON },
    login('u1', 'baas'),
    { path: '/', koek: 'baas:node' },
    { path: '/onbekend', koek: 'baas:rust' },
    login('u2', 'lid'),
    { path: '/', koek: 'lid:rust' },
    { path: '/een', koek: 'lid:node' },
  ];
}

// ── Gevallen die de database veranderen ──────────────────────────────
//
// Deze profielen draaien `apart`: elke server op zijn eigen kopie van de
// database, want een account aanmaken of een token inwisselen kan maar één
// keer. Na de gevallen vergelijkt de runner wat er in de genoemde tabellen
// veranderde (zie `veranderd`).

const FORMULIER = { 'content-type': 'application/x-www-form-urlencoded' };
const stuur = (p, body, extra = {}) => ({ method: 'POST', path: p, body, headers: { ...FORMULIER, ...extra } });

// De aanvraag van een video-upload, als JSON; en een id dat er niet is.
const videoBegin = (body) => ({ method: 'POST', path: '/posts/video-upload', body, headers: { 'content-type': 'application/json', origin: 'http://klonkt.test' } });
const GEEN_VIDEO = '0f0e0d0c-0b0a-4908-8706-050403020100';

// Een upload van één bestand, als multipart. Alleen tekst: wat niet te lezen is.
const upload = (p, veld, naam, type, inhoud) => ({
  method: 'POST',
  path: p,
  body: `--parity-grens\r\nContent-Disposition: form-data; name="${veld}"; filename="${naam}"\r\nContent-Type: ${type}\r\n\r\n${inhoud}\r\n--parity-grens--\r\n`,
  headers: { 'content-type': 'multipart/form-data; boundary=parity-grens', origin: 'http://klonkt.test' },
});

// De instelcode van de profielen die een eerste account maken (shaer-jrnb).
const INSTELCODE = 'parity-instelcode';

// Een OAuth-state zoals /admin/paid/connect hem tekent (CryptoBox.signBlob),
// met het PAID_SECRET van de profielen: beide servers aanvaarden hem.
function betaaldState(payload, geheim = 'een-heel-lang-geheim-voor-cryptobox') {
  const key = crypto.scryptSync(geheim, 'klonkt-paid', 32);
  const body = { ...payload, exp: Math.floor(Date.now() / 1000) + 3600, nonce: 'parity00parity00' };
  const b = Buffer.from(JSON.stringify(body)).toString('base64url');
  return encodeURIComponent(`${b}.${crypto.createHmac('sha256', key).update(b).digest('base64url')}`);
}

function eersteCases() {
  const reg = (body, extra) => stuur('/auth/register', body ? `${body}&setupCode=${INSTELCODE}` : `setupCode=${INSTELCODE}`, extra);
  return [
    { path: '/auth/login' },
    { path: '/auth/admin?next=%2Fx' },
    { path: '/auth/register' },
    { path: '/auth/enroll' },
    reg(''),
    reg('username=ab&email=a%40b&password=geheim123'),
    reg('username=beheer&email=a%40b&password=kort'),
    { ...reg('username=Beheer&email=b%40t&password=geheim123&siteName=%20Mijn%20Klonkt%20&next=%2Fwelkom', { 'accept-language': 'de-DE,de;q=0.9' }), bewaar: 'eerste' },
    { path: '/auth/register', koek: 'eerste:eigen' },
    { path: '/auth/login?next=%2Fa', koek: 'eerste:eigen' },
    { path: '/auth/register' },
    reg('username=twee&email=c%40t&password=geheim123'),
    // De zesde poging dit uur; htmx krijgt het formulier met een 200.
    reg(''),
    reg('', { 'hx-request': 'true' }),
  ];
}

/** Zonder de code van de server wordt niemand eigenaar (shaer-jrnb). */
function instelcodeCases() {
  const velden = 'username=eigenaar&email=e%40example.test&password=example-password&siteName=Echt';
  const reg = (body) => stuur('/auth/register', body);
  return [
    { path: '/auth/register' },
    { path: `/auth/register?code=${INSTELCODE}` },
    { path: '/auth/register?code=%20PARITY%20instelcode%20&next=%2Fz' },
    { path: '/auth/register?code=0000-0000-0000' },
    { path: `/auth/register?code=${INSTELCODE}&code=${INSTELCODE}` },
    { path: `/auth/register?code[]=${INSTELCODE}` },
    reg(velden),
    reg(`${velden}&setupCode=0000-0000-0000`),
    reg(`${velden}&setupCode=${INSTELCODE}&setupCode=${INSTELCODE}`),
    reg(`setupCode=${INSTELCODE}`),
    { ...reg(`${velden}&setupCode=%20Parity-InstelCode%20`), bewaar: 'eigenaar' },
  ];
}

function herstelCases() {
  const json = { 'content-type': 'application/json' };
  return [
    { ...stuur('/auth/reset-request', 'email=%20U1%40T%20'), haal: 'u1' },
    stuur('/auth/reset-request', 'email=niemand%40t'),
    stuur('/auth/reset-request', ''),
    { path: '/auth/reset/{u1}' },
    { path: '/auth/reset/nep' },
    { path: '/auth/reset/%E0', statusOnly: true },
    stuur('/auth/reset/nep', 'new_password=nieuwgeheim&confirm=nieuwgeheim'),
    stuur('/auth/reset/{u1}', 'new_password=kort&confirm=kort'),
    stuur('/auth/reset/{u1}', 'new_password=nieuwgeheim&confirm=anders123'),
    stuur('/auth/reset/verlopen', 'new_password=nieuwgeheim&confirm=nieuwgeheim'),
    stuur('/auth/reset/{u1}', 'new_password=nieuwgeheim&confirm=nieuwgeheim'),
    stuur('/auth/reset/{u1}', 'new_password=nogeens123&confirm=nogeens123'),
    { ...stuur('/auth/login', 'username=u1&password=nieuwgeheim'), bewaar: 'nieuw' },
    stuur('/auth/login', 'username=u1&password=geheim'),
    // Twee gelijke getallen komen langs elke controle; bcrypt gooit.
    { ...stuur('/auth/reset/geldig', '{"new_password":12345678,"confirm":12345678}', json), statusOnly: true },
    // Nog drie pogingen tot de tien van resetLimiter op zijn (shaer-brtc); elfde 429, htmx 200.
    stuur('/auth/reset/nep', 'new_password=nieuwgeheim&confirm=nieuwgeheim'),
    stuur('/auth/reset/nep', 'new_password=nieuwgeheim&confirm=nieuwgeheim'),
    stuur('/auth/reset/nep', 'new_password=nieuwgeheim&confirm=nieuwgeheim'),
    stuur('/auth/reset/nep', 'new_password=nieuwgeheim&confirm=nieuwgeheim'),
    { ...stuur('/auth/reset/nep', 'new_password=nieuwgeheim&confirm=nieuwgeheim'), headers: { ...FORMULIER, 'hx-request': 'true' } },
    { path: '/auth/reset-request', koek: 'nieuw:eigen' },
    { ...stuur('/auth/reset-request', 'email=kijk%40t'), haal: 'kijk' },
    { ...stuur('/auth/reset-request', 'email=demo%40t'), haal: 'demo' },
    stuur('/auth/reset-request', 'email=u1%40t'),
  ];
}

function aanmeldCases() {
  const enroll = (body) => stuur('/auth/enroll', body);
  return [
    { path: '/auth/enroll' },
    { path: '/auth/enroll?next=%2Foauth%2Fauthorize%3Fclient_id%3Dx%26expected_actor%3Dy' },
    { path: '/auth/enroll?next=%2Foauth%2Fauthorize%3Fclient_id%3Dx' },
    enroll('username=ab&email=x%40y.z&password=geheim123'),
    enroll('username=U1&email=x%40y.z&password=geheim123'),
    enroll('username=kid&email=kid%40y.z&password=geheim123'),
    { ...enroll('username=%20Nieuw%20&email=%20Nieuw%40T.nl%20&password=geheim123&next=%2Fdaar'), bewaar: 'nieuw' },
    { path: '/auth/login', koek: 'nieuw:eigen' },
    enroll('username=ander&email=a%40b.nl&password=geheim123&next=%2Foauth%2Fauthorize%3Fexpected_actor%3Dz'),
    enroll(''),
  ];
}

function owaCases() {
  return [
    { path: '/?owt=vers&x=1&zid=a%40b.c', bewaar: 'gast' },
    { path: '/?owt=vers' },
    { path: '/auth/login?owt=oud&next=%2Fa' },
    { path: '/nergens/?owt=x&y=%20+%7e' },
    // Elke server maakt de sleutels van kid in zijn eigen database: de actor
    // telt hier alleen als antwoord. Dat vers3 blijft staan, zegt de database.
    { path: '/ap/users/kid?owt=vers3', headers: AP_JSON, koppen: ['content-type'], lijf: false },
    { path: '/ap/users/kid/onbekend?owt=x' },
    // Geen token, of geen GET: gewoon door, naar de 404.
    { path: '/ap/users/kid/onbekend?owt=' },
    { method: 'HEAD', path: '/ap/users/kid/onbekend?owt=vers3' },
    { path: '/a?owt[]=x&b=1' },
    { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'god' },
    { path: '/?owt=vers2', koek: 'god:eigen' },
    { path: '/?zid=bob%40elders.example', koek: 'gast:eigen' },
    { path: '/?zid=geen-handle' },
    { path: '/owa/token' },
    { path: '/owa/token', headers: { signature: 'keyId="https://elders.example/users/mee#main-key",signature="bm9wZQ=="' } },
    { method: 'POST', path: '/owa/token', headers: { authorization: 'Signature keyId="https://elders.example/users/mee#main-key",algorithm="rsa-sha256",headers="(request-target) host date",signature="bm9wZQ=="' } },
    { ...stuur('/owa/login', 'handle=geen-host&next=%2Fterug') },
    { ...stuur('/owa/login', 'handle=&next=%2F%2Fkwaad.example') },
    { path: '/magic?bdest=rommel' },
    { path: '/magic?bdest=68747470733a2f2f646f656c2e6578616d706c652f70' },
    { path: '/magic?bdest=68747470733a2f2f646f656c2e6578616d706c652f70', koek: 'god:eigen' },
    { ...stuur('/magic', 'bdest=rommel&slug=kid'), koek: 'god:eigen' },
    { path: '/owa/logout?next=%2Fterug&owt=vers3', koek: 'god:eigen' },
    { path: '/owa/logout?next=%2F%2Fkwaad.example' },
    { path: '/owa/logout', koek: 'gast:eigen' },
  ];
}

// ── Premium en audio ─────────────────────────────────────────────────
//
// De perskit, de nieuwsbrief, de downloads voor een e-mailadres, de
// link-in-bio, de speler voor in een iframe en de agenda (routes/epk.js,
// newsletter.js, download.js, linkbio.js, embed.js, shows.js). Ze bestaan
// alleen met premium (`patreon_entitled`); downloads en de speler ook alleen
// met audio, de agenda alleen als Beheer hem aanzette.
//
// `hangt: true` bij een geval: Node antwoordt nooit, de runner wacht drie
// seconden. Een profiel met `rust(db)` past de kopie van Rust aan (zijn eigen
// nep-SMTP); `na()` vergelijkt na de gevallen wat buiten de antwoorden
// gebeurde: de mails.

/**
 * Een nep-SMTP-server die elke mail aanneemt en bewaart: afzender,
 * ontvangers en het bericht zelf. Eén per server, zodat de mails van Node en
 * Rust naast elkaar kunnen.
 */
function nepSmtp() {
  return new Promise((resolve) => {
    const mails = [];
    const server = net.createServer((sock) => {
      let rest = '';
      let data = null;
      let login = 0;
      let mail = { van: null, aan: [] };
      const zeg = (s) => sock.write(`${s}\r\n`);
      zeg('220 nep.test ESMTP');
      sock.on('error', () => {});
      sock.on('data', (d) => {
        rest += d.toString('latin1');
        let i;
        while ((i = rest.indexOf('\r\n')) !== -1) {
          const regel = rest.slice(0, i);
          rest = rest.slice(i + 2);
          if (data !== null) {
            if (regel === '.') {
              mails.push({ ...mail, bericht: Buffer.from(data.join('\r\n'), 'latin1').toString('utf8') });
              mail = { van: null, aan: [] };
              data = null;
              zeg('250 2.0.0 aangenomen');
            } else data.push(regel.startsWith('..') ? regel.slice(1) : regel);
            continue;
          }
          if (login) { login--; zeg(login ? '334 UGFzc3dvcmQ6' : '235 2.7.0 goed'); continue; }
          const opdracht = regel.toUpperCase();
          if (opdracht.startsWith('EHLO')) zeg('250-nep.test\r\n250-AUTH PLAIN LOGIN\r\n250 8BITMIME');
          else if (opdracht.startsWith('AUTH LOGIN')) { login = 2; zeg('334 VXNlcm5hbWU6'); }
          else if (opdracht === 'AUTH PLAIN') { login = 1; zeg('334 '); }
          else if (opdracht.startsWith('AUTH')) zeg('235 2.7.0 goed');
          else if (opdracht.startsWith('MAIL FROM:')) { mail.van = regel.slice(10).replace(/^\s*<([^>]*)>.*$/, '$1'); zeg('250 2.0.0 goed'); }
          else if (opdracht.startsWith('RCPT TO:')) { mail.aan.push(regel.slice(8).replace(/^\s*<([^>]*)>.*$/, '$1')); zeg('250 2.0.0 goed'); }
          else if (opdracht === 'DATA') { data = []; zeg('354 ga je gang'); }
          else if (opdracht === 'QUIT') { zeg('221 dag'); sock.end(); }
          else zeg('250 2.0.0 goed');
        }
      });
    });
    server.unref();
    server.listen(0, '127.0.0.1', () => resolve({ port: server.address().port, mails }));
  });
}
const smtpNode = await nepSmtp();
const smtpRust = await nepSmtp();

/** Een lokale nep-AP-server voor ondertekend lezen in stap 5 (nooit naar buiten). */
function nepPeer() {
  return new Promise((resolve) => {
    const { publicKey, privateKey } = crypto.generateKeyPairSync('rsa', {
      modulusLength: 2048,
      publicKeyEncoding: { type: 'spki', format: 'pem' },
      privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
    });
    let host = '';
    const server = http.createServer((req, res) => {
      if (req.method === 'POST') {
        req.on('data', () => {});
        req.on('end', () => { res.writeHead(202); res.end(); });
        return;
      }
      const name = String(req.url || '').replace(/^\/users\/([^/?#]+).*$/, '$1');
      if (name === 'prive' && !req.headers.signature) {
        res.writeHead(401, { 'content-type': 'text/plain' });
        return res.end('need signature');
      }
      const id = `http://${host}/users/${name}`;
      res.writeHead(200, { 'content-type': 'application/activity+json' });
      res.end(JSON.stringify({
        '@context': 'https://www.w3.org/ns/activitystreams',
        id,
        type: 'Person',
        preferredUsername: name,
        inbox: `${id}/inbox`,
        endpoints: { sharedInbox: `http://${host}/inbox` },
        publicKey: { id: `${id}#main-key`, owner: id, publicKeyPem: publicKey },
      }));
    });
    server.unref();
    server.listen(0, '127.0.0.1', () => {
      host = `127.0.0.1:${server.address().port}`;
      resolve({
        host,
        base: `http://${host}`,
        signGet(name, p, datum = new Date().toUTCString()) {
          const actor = `http://${host}/users/${name}`;
          const line = `(request-target): get ${p}\nhost: klonkt.test\ndate: ${datum}`;
          const sig = crypto.sign('sha256', Buffer.from(line), privateKey).toString('base64');
          return {
            accept: 'application/activity+json',
            date: datum,
            signature: `keyId="${actor}#main-key",algorithm="rsa-sha256",headers="(request-target) host date",signature="${sig}"`,
          };
        },
        signPost(name, p, obj, datum = new Date().toUTCString()) {
          const actor = `http://${host}/users/${name}`;
          const body = JSON.stringify(obj);
          const digest = `SHA-256=${crypto.createHash('sha256').update(body).digest('base64')}`;
          const line = `(request-target): post ${p}\nhost: klonkt.test\ndate: ${datum}\ndigest: ${digest}`;
          const sig = crypto.sign('sha256', Buffer.from(line), privateKey).toString('base64');
          return {
            method: 'POST',
            path: p,
            body,
            headers: {
              'content-type': 'application/activity+json',
              accept: 'application/activity+json',
              date: datum,
              digest,
              signature: `keyId="${actor}#main-key",algorithm="rsa-sha256",headers="(request-target) host date digest",signature="${sig}"`,
            },
          };
        },
      });
    });
  });
}
const peer = await nepPeer();

/** Een mail zoals een mens hem leest: onderwerp, en de delen (tekst, HTML)
 * gedecodeerd. nodemailer en lettre coderen anders; dit is wat erin staat. */
function leesMail({ van, aan, bericht }) {
  const qp = (s) => Buffer.from(s.replace(/=\r\n/g, '').replace(/=([0-9A-Fa-f]{2})/g, (_, x) => String.fromCharCode(parseInt(x, 16))), 'latin1').toString('utf8');
  const woord = (s) => s.replace(/\?=\s+=\?/g, '?==?').replace(/=\?utf-8\?([bq])\?([^?]*)\?=/gi, (_, e, t) => (e.toLowerCase() === 'b'
    ? Buffer.from(t, 'base64').toString('utf8') : qp(t.replace(/_/g, ' '))));
  const deel = (ruw) => {
    const i = ruw.indexOf('\r\n\r\n');
    const kop = {};
    for (const r of ruw.slice(0, i).replace(/\r\n[ \t]+/g, ' ').split('\r\n')) {
      const j = r.indexOf(':');
      kop[r.slice(0, j).toLowerCase()] = r.slice(j + 1).trim();
    }
    const lijf = ruw.slice(i + 4);
    const type = kop['content-type'] || 'text/plain';
    const grens = (type.match(/boundary="?([^";]+)"?/i) || [])[1];
    if (/^multipart\//i.test(type) && grens) {
      return { kop, delen: lijf.split(`--${grens}`).slice(1, -1).flatMap((d) => deel(d.replace(/^\r\n/, '')).delen) };
    }
    const cte = (kop['content-transfer-encoding'] || '').toLowerCase();
    const tekst = cte === 'base64' ? Buffer.from(lijf, 'base64').toString('utf8') : cte === 'quoted-printable' ? qp(lijf) : lijf;
    return { kop, delen: [{ type: type.split(';')[0].trim().toLowerCase(), tekst: tekst.replace(/\r\n/g, '\n').trimEnd() }] };
  };
  const { kop, delen } = deel(bericht);
  const token = (s) => s.replace(/\b[0-9a-f]{48}\b/g, '<token>');
  return JSON.stringify({ van, aan, onderwerp: woord(kop.subject || ''), delen: delen.map((d) => ({ ...d, tekst: token(d.tekst) })) });
}

/** De mails van beide servers, naast elkaar. */
function mailVerschil() {
  const [n, r] = [smtpNode.mails.splice(0).map(leesMail).sort(), smtpRust.mails.splice(0).map(leesMail).sort()];
  if (JSON.stringify(n) === JSON.stringify(r)) return { uit: [], tel: n.length };
  return { uit: [`mails:\n        node ${n.join('\n             ')}\n        rust ${r.join('\n             ')}`], tel: n.length };
}

/**
 * Wat een premiumprofiel in de database zet: premium aan, de agenda, de
 * perskit, nummers om te downloaden (met en zonder bestand op schijf, en een
 * pad dat niet mag), optredens, inschrijvingen met een bekende token, en een
 * bericht `downloads` waar de lijst bij hoort.
 */
function premiumVul(db, { premium = true, agenda = true, smtp = null, links } = {}) {
  const zet = db.prepare('INSERT OR REPLACE INTO app_settings (key, value) VALUES (?, ?)');
  if (premium) zet.run('patreon_entitled', '1');
  if (agenda) zet.run('agenda_enabled', '1');
  zet.run('epk_contact', ' boekingen@kid.example ');
  zet.run('epk_tracks_s1', JSON.stringify(['t4', 'onbekend', 5, 't4', 't3', 't1']));
  if (smtp) {
    for (const [k, v] of Object.entries({ smtp_host: '127.0.0.1', smtp_port: String(smtp), smtp_user: 'klonkt', smtp_pass: 'geheim', smtp_from: 'Klonkt <noreply@klonkt.test>' })) zet.run(k, v);
  }
  if (links !== undefined) db.prepare("UPDATE sites SET profile_links = ? WHERE id = 's1'").run(links);
  db.prepare("UPDATE audio_tracks SET downloadable = 1 WHERE id = 't4'").run();
  const media = db.prepare('INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES (?,?,?,?,?,1)');
  media.run('m-weg', 's1', 'weg.mp3', 'audio/weg.mp3', 'audio/mpeg');
  media.run('m-pad', 's1', 'x..y.mp3', 'audio/x..y.mp3', 'audio/mpeg');
  media.run('m-ogg', 's1', 'c.OGG', 'audio/c.OGG', 'audio/ogg');
  media.run('m-kaal', 's1', 'kaal', 'audio/kaal', 'application/octet-stream');
  const track = db.prepare('INSERT INTO audio_tracks (id, site_id, title, artist, duration, media_id, position, downloadable, play_count) VALUES (?,?,?,?,?,?,?,?,?)');
  track.run('t-weg', 's1', 'Weg', null, 61, 'm-weg', 5, 1, 3);
  track.run('t-pad', 's1', 'Pad', 'X', '7 min', 'm-pad', 6, 1, 0);
  track.run('t-ogg', 's1', 'Één — "speciaal"/#1', 'De Band', 3605, 'm-ogg', 7, 1, 9);
  track.run('t-kaal', 's1', '€€€', null, null, 'm-kaal', 8, 1, 0);
  fs.mkdirSync(path.join(work, 'audio'), { recursive: true });
  fs.writeFileSync(path.join(work, 'audio', 'b.flac'), 'fLaC nep-flac');
  fs.writeFileSync(path.join(work, 'audio', 'c.OGG'), 'OggS nep-ogg');
  fs.writeFileSync(path.join(work, 'audio', 'kaal'), 'kaal');
  const show = db.prepare('INSERT INTO shows (id, site_id, date, time, city, venue, country, ticket_url, notes) VALUES (?,?,?,?,?,?,?,?,?)');
  show.run('sh-oud', 's1', '2001-02-03', '20:00', 'Vroeger', 'Oud', null, null, null);
  show.run('sh-vandaag', 's1', new Date().toISOString().slice(0, 10), null, 'Utrecht', null, 'NL', null, null);
  show.run('sh-later', 's1', '2999-05-04', '21:30', 'Gent', 'Vooruit', 'BE', 'https://tickets.example/?a=1&b=<2>', 'Met <voorprogramma>');
  show.run('sh-alleen', 's1', '2999-05-04', '19:00', 'Gent', null, null, null, null);
  show.run('sh-anders', 's2', '2999-01-01', null, 'Elders', null, null, null, null);
  const abonnee = db.prepare('INSERT INTO subscribers (id, site_id, email, status, source, token, confirmed_at) VALUES (?,?,?,?,?,?,?)');
  abonnee.run('ab-wacht', 's1', 'wacht@fan.example', 'pending', 'widget', 'tok-wacht', null);
  abonnee.run('ab-vast', 's1', 'vast@fan.example', 'confirmed', 'widget', 'tok-vast', '2026-01-01 00:00:00');
  abonnee.run('ab-weg', 's1', 'weg@fan.example', 'unsub', 'notify', 'tok-weg', '2026-01-01 00:00:00');
  db.prepare("INSERT INTO posts (id, site_id, author_id, slug, title, status, created_at) VALUES ('n-dl', 's1', 'u1', 'downloads', 'Downloads', 'published', '2026-03-01 09:30:00')").run();
}

function premiumCases() {
  const json = { 'content-type': 'application/json' };
  const nb = (body, extra) => stuur('/nieuwsbrief', body, extra);
  const dl = (id, body) => ({ ...stuur(`/download/${id}`, body), koek: 'dl:eigen' });
  return [
    // De perskit.
    { path: '/pers' },
    { path: '/PERS/' },
    { path: '//pers' },
    { method: 'HEAD', path: '/pers' },
    { method: 'OPTIONS', path: '/pers' },
    { method: 'PUT', path: '/pers' },
    { path: '/pers/x' },
    { path: '/pers?partial=1', headers: { 'hx-request': 'true' } },
    // De nieuwsbrief.
    { path: '/nieuwsbrief' },
    { method: 'OPTIONS', path: '/nieuwsbrief/' },
    nb('email=%20Nieuw%40Fan.Example%20'),
    nb('email=geen-adres'),
    nb(''),
    nb('email=vast%40fan.example'),
    nb('email=weg%40fan.example'),
    { ...nb('email=a%40b.nl&email=c%40d.nl') },
    { ...stuur('/nieuwsbrief', '{"email":5}', json) },
    stuur('/nieuwsbrief', '{"email":0}', json),
    { ...stuur('/nieuwsbrief', '{kapot', json), statusOnly: true },
    { path: '/nieuwsbrief/bevestigen/tok-wacht' },
    { path: '/nieuwsbrief/bevestigen/onbekend' },
    { path: '/nieuwsbrief/uitschrijven/tok-vast' },
    { path: '/nieuwsbrief/uitschrijven/onbekend' },
    { path: '/nieuwsbrief/Uitschrijven/tok-weg/' },
    { path: '/nieuwsbrief/bevestigen/%E0', statusOnly: true },
    { method: 'POST', path: '/nieuwsbrief/bevestigen/%E0', statusOnly: true },
    { path: '/nieuwsbrief/bevestigen/a%2Fb' },
    { method: 'HEAD', path: '/nieuwsbrief/uitschrijven/onbekend' },
    // Downloads: de lijst, het formulier, het adres en dan het bestand.
    { path: '/downloads' },
    { path: '/download/t4' },
    { path: '/download/t1' },
    { path: '/download/onbekend' },
    { path: '/download/t4/bestand' },
    { path: '/download/%E0/bestand', statusOnly: true },
    { method: 'OPTIONS', path: '/download/t4' },
    { method: 'OPTIONS', path: '/download/t4/bestand' },
    stuur('/download/t4', 'email=nee'),
    stuur('/download/t4', ''),
    stuur('/download/t1', 'email=a%40b.nl'),
    { ...stuur('/download/t4', 'email=a&email=b'), statusOnly: true },
    { ...stuur('/download/t4', 'email=Download%40Fan.Example'), bewaar: 'dl' },
    { path: '/download/t4/bestand', koek: 'dl:eigen' },
    { path: '/Download/T4/Bestand/', koek: 'dl:eigen' },
    { method: 'HEAD', path: '/download/t4/bestand', koek: 'dl:eigen' },
    { path: '/download/t4/bestand', koek: 'dl:onzin' },
    { path: '/download/t-weg/bestand', koek: 'dl:eigen' },
    dl('t-weg', 'email=download%40fan.example'),
    dl('t-pad', 'email=download%40fan.example'),
    dl('t-ogg', 'email=download%40fan.example'),
    dl('t-kaal', 'email=download%40fan.example'),
    { path: '/download/t-weg/bestand', koek: 'dl:eigen' },
    { path: '/download/t-pad/bestand', koek: 'dl:eigen' },
    { path: '/download/t-ogg/bestand', koek: 'dl:eigen' },
    { path: '/download/t-kaal/bestand', koek: 'dl:eigen' },
    { path: '/download/t-ogg', koek: 'dl:eigen' },
    // De link-in-bio: elk soort link uit de profiellinks van kid.
    { path: '/links' },
    { path: '/links/' },
    ...[0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map((i) => ({ path: `/links/go/${i}` })),
    { path: '/links/go/0' },
    ...['-0', '01', '1x', '-1', 'abc', '1e3', '%200'].map((i) => ({ path: `/links/go/${i}` })),
    { path: '/LINKS/GO/7/' },
    { path: '/links/go/%E0', statusOnly: true },
    { method: 'OPTIONS', path: '/links/go/0' },
    // De speler, ook voor één bericht.
    { path: '/embed' },
    { path: '/embed?post=audio' },
    { path: '/embed?post=links' },
    { path: '/embed?post=paid' },
    { path: '/embed?post=mixtape' },
    { path: '/embed?post=onbekend' },
    { path: '/embed?post=' },
    { path: '/embed?post[]=audio' },
    { path: '/embed?post=audio&post=x' },
    { method: 'HEAD', path: '/embed' },
    // De agenda.
    { path: '/shows' },
    { path: '/shows?ok=1' },
    { path: '/shows?check=1' },
    { path: '/shows?ok=&check=0' },
    { path: '/shows?ok[]=' },
    { path: '/shows/notify' },
    { method: 'OPTIONS', path: '/shows/notify' },
    { method: 'HEAD', path: '/shows/notify' },
    stuur('/shows/notify', 'email=Show%40Fan.Example'),
    stuur('/shows/notify', 'email=x'),
    stuur('/shows/notify', 'email=vast%40fan.example'),
    { ...stuur('/shows/notify', 'email=a&email=b') },
    // Ingelogd: het adres staat al in het formulier.
    { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'god' },
    { path: '/nieuwsbrief', koek: 'god:eigen' },
    { path: '/download/t4', koek: 'god:eigen' },
    { path: '/pers', koek: 'god:eigen' },
    { path: '/shows', koek: 'god:eigen' },
  ];
}

/** Zonder premium: alles naar de 404, behalve afmelden (dat kan altijd), de
 * router zelf (OPTIONS, een parameter die niet te decoderen is) en bodyParser. */
function premiumUitCases() {
  return [
    ...['/pers', '/nieuwsbrief', '/nieuwsbrief/bevestigen/tok-wacht', '/downloads', '/download/t4', '/download/t4/bestand', '/links', '/links/go/0', '/embed', '/shows']
      .map((p) => ({ path: p })),
    stuur('/nieuwsbrief', 'email=a%40b.nl'),
    stuur('/download/t4', 'email=a%40b.nl'),
    stuur('/shows/notify', 'email=a%40b.nl'),
    { path: '/nieuwsbrief/uitschrijven/tok-vast' },
    { path: '/nieuwsbrief/uitschrijven/onbekend' },
    { method: 'OPTIONS', path: '/pers' },
    { method: 'OPTIONS', path: '/download/t4' },
    { path: '/nieuwsbrief/bevestigen/%E0', statusOnly: true },
    { path: '/links/go/%E0', statusOnly: true },
    { ...stuur('/nieuwsbrief', '{kapot', { 'content-type': 'application/json' }), statusOnly: true },
    { ...stuur('/nieuwsbrief', 'email=a&email=b') },
  ];
}

/** Zonder audio: geen downloads en geen speler; de rest blijft. */
function zonderAudioCases() {
  return [
    ...['/embed', '/downloads', '/download/t4', '/download/t4/bestand', '/download/%E0', '/pers', '/links', '/shows'].map((p) => ({ path: p })),
    stuur('/download/t4', 'email=a%40b.nl'),
    { method: 'OPTIONS', path: '/download/t4' },
  ];
}

/** Na de gevallen: de mails die beide servers stuurden. */
function premiumMails() {
  return mailVerschil();
}

/**
 * De feeds en de vaste bestanden (ronde 4): een site met alles ingevuld,
 * posts met tekens die XML moet ontsnappen, en wat er niet in hoort (direct,
 * concept). `kapot`: geen sitemap, een titel met een emoji op de snede van
 * `short_name`, een ongeldige accentkleur en een datum die niet te lezen is.
 */
function feedSeed(db, { kapot = false } = {}) {
  const zet = db.prepare(`UPDATE sites SET title = ?, description = ?, tagline = ?, language = ?, author = ?, accent = ?,
    og_image_default = ?, profile_photo = ?, robots_index = ? WHERE id = 's1'`);
  if (kapot) zet.run('Robins band\u{1F3B8} en meer', null, 'Een <tagline> & zo', null, null, 'rood', 'https://cdn.example/og.png', null, 0);
  else zet.run('Kid & "co"', 'Over <ons> & \'zo\'', null, 'en', 'Kid Zelf', '#1A2b3c', null, '/media/kid.jpg', 1);
  const post = db.prepare(`INSERT INTO posts (id, site_id, author_id, slug, title, excerpt, status, published_at, updated_at, fan_only, ap_visibility)
    VALUES (?,?,?,?,?,?,?,?,?,?,?)`);
  post.run('f1', 's1', 'u1', 'feed-een', 'Rock & <roll>', 'Kort "en" krachtig', 'published', '2026-05-01T10:00:00.000Z', '2026-05-02T11:00:00.000Z', 0, null);
  post.run('f2', 's1', 'u2', 'feed-fans', null, null, 'published', '2026-04-01 09:30:00', null, 1, null);
  post.run('f3', 's1', 'u1', 'feed-direct', 'Direct', null, 'published', '2026-06-01T00:00:00Z', null, 0, 'direct');
  post.run('f4', 's1', 'u1', 'feed-concept', 'Concept', null, 'draft', '2026-06-02T00:00:00Z', null, 0, null);
  post.run('f5', 's1', 'u1', 'feed vrienden', 'Vrienden', 'x', 'published', '2026-03-01T00:00:00+02:00', null, 0, 'friends');
  if (kapot) post.run('f6', 's1', 'u1', 'feed-kapot', 'Kapot', null, 'published', 'geen datum', null, 0, null);
  // Sinds 429c99ed leest Atom de publicatietijd met dbDate: een post zonder
  // gooit dan (de 500). Buiten 'kapot' krijgt elke post er een, zodat de
  // inhoud van de Atom-feed vergeleken blijft.
  else db.prepare("UPDATE posts SET published_at = '2026-01-15 08:00:00' WHERE published_at IS NULL").run();
  db.prepare("INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES ('fm1', 's1', '', 'audio/sub/met spatie.mp3', '', '2048')").run();
  db.prepare(`INSERT INTO audio_tracks (id, site_id, title, artist, duration, media_id, position, created_at, cover_url, fedi_open)
    VALUES ('ft1', 's1', '', 'A & B', '61.5', 'fm1', 3, '2026-05-01T12:00:00Z', 'https://cdn.example/c.jpg', 1)`).run();
}

function feedCases({ kapot = false } = {}) {
  const fw = { 'x-forwarded-host': 'proxy.example', 'x-forwarded-proto': 'https' };
  // Een datum die niet te lezen is, laat Atom gooien: de 500, en in de
  // ontwikkelmodus met de stack van Node erin. Dan telt alleen de status.
  const gooit = (p) => kapot && /atom/i.test(p);
  return [
    ...['/feed.xml', '/tracks.xml', '/atom.xml', '/sitemap.xml', '/FEED.XML/', '/Atom.xml/', '/feed.xml?x=1', '/feed.xml/x', '/sitemap.xml//',
      '/manifest.webmanifest', '/favicon.svg', '/favicon.ico', '/sw.js', '/SW.JS/', '/Manifest.webmanifest/', '/robots.txt']
      .map((p) => (gooit(p) ? { path: p, statusOnly: true } : { path: p })),
    { method: 'HEAD', path: '/feed.xml' }, { method: 'HEAD', path: '/sw.js' }, { method: 'HEAD', path: '/sitemap.xml' },
    { path: '/feed.xml', headers: fw }, { path: '/atom.xml', headers: fw, statusOnly: kapot }, { path: '/sitemap.xml', headers: fw },
    { path: '/tracks.xml', headers: { 'x-forwarded-proto': 'https' } },
    { path: '/manifest.webmanifest', headers: { accept: AP_JSON.accept } },
    { path: '/feed.xml', headers: { accept: AP_JSON.accept } },
    { method: 'POST', path: '/feed.xml', headers: { origin: 'http://klonkt.test' } },
    { method: 'POST', path: '/sw.js' },
  ];
}

/**
 * De statische bestanden (ronde 4): /assets, /media en /themes zoals
 * express.static en sendFile ze stuurden, met de voorwaarden (304), een
 * bereik (206), de map-redirect en wat doorvalt naar de rest van de app.
 * De verkleinde plaatjes (/media/thumb, /img/a) alleen waar Node ook niet
 * verkleinde: een breedte of handtekening die niet klopt.
 */
function statischSeed() {
  const media = path.join(work, 'media');
  fs.mkdirSync(path.join(media, 'avatars'), { recursive: true });
  fs.mkdirSync(path.join(media, 'map'), { recursive: true });
  fs.writeFileSync(path.join(media, 'avatars', 'a.png'), Buffer.from('89504e470d0a1a0a0000000d49484452', 'hex'));
  fs.writeFileSync(path.join(media, 'doc.pdf'), '%PDF-1.4 klonkt');
  fs.writeFileSync(path.join(media, '.verborgen'), 'geheim');
  fs.writeFileSync(path.join(media, 'met spatie.txt'), 'hallo');
}

function statischCases({ kort = false } = {}) {
  statischSeed();
  const css = path.join(root, 'src/assets/css/audio.css');
  const st = fs.statSync(css);
  const etag = `W/"${st.size.toString(16)}-${st.mtime.getTime().toString(16)}"`;
  const paden = ['/assets/css/audio.css', '/media/avatars/a.png', '/themes/sidebar/1.0.0/layout.css', '/assets/css', '/media/map'];
  if (kort) return paden.map((p) => ({ path: p }));
  return [
    ...paden,
    ...['/ASSETS/css/audio.css', '/assets/js/htmx.min.js', '/assets/fonts/OFL.txt', '/assets/fonts/fraunces-latin-full-italic.woff2',
      '/assets/spinner.svg', '/assets', '/assets/', '/assets/css?x=1', '/assets/css/', '/assets/bestaat-niet.css', '/assets/css/../css/audio.css',
      '/assets/%2e%2e/package.json', '/assets/css/%2e%2e/%2e%2e/package.json', '/assets/%E0', '/assets/css/audio.css?v=3',
      '/themes/sidebar/1.0.0/theme.json', '/themes/sidebar/2.0.0/layout.css', '/themes/sidebar/1.0.0/geheim.txt', '/themes/onbekend/1/x.css',
      '/Themes/sidebar/1.0.0/layout.css/', '/themes/sidebar/1.0.0',
      '/media/doc.pdf', '/media/.verborgen', '/media/map/', '/media/bestaat-niet.png', '/media/met%20spatie.txt', '/MEDIA/doc.pdf',
      '/img/a/96?u=https%3A%2F%2Fx.example%2Fa.png&s=fout', '/img/a/97?u=x&s=y', '/img/a/96', '/media/thumb/97/a.png'],
  ].map((p) => ({ path: p })).concat([
    { method: 'HEAD', path: '/assets/css/audio.css' },
    { method: 'HEAD', path: '/media/doc.pdf' },
    { method: 'POST', path: '/assets/css/audio.css', headers: { origin: 'http://klonkt.test' } },
    { path: '/assets/css/audio.css', headers: { 'if-none-match': etag } },
    { path: '/assets/css/audio.css', headers: { 'if-none-match': `"x", ${etag}` } },
    { path: '/assets/css/audio.css', headers: { 'if-none-match': '"anders"' } },
    { path: '/assets/css/audio.css', headers: { 'if-modified-since': st.mtime.toUTCString() } },
    { path: '/assets/css/audio.css', headers: { 'if-modified-since': 'Thu, 01 Jan 1970 00:00:00 GMT' } },
    { path: '/assets/css/audio.css', headers: { 'if-none-match': etag, 'cache-control': 'no-cache' } },
    { path: '/assets/css/audio.css', headers: { range: 'bytes=0-9' } },
    { path: '/assets/css/audio.css', headers: { range: 'bytes=-5' } },
    { path: '/assets/css/audio.css', headers: { range: 'bytes=0-1,5-6' } },
    { path: '/assets/css/audio.css', headers: { range: 'bytes=0-5,3-9' } },
    { path: '/assets/css/audio.css', headers: { range: 'bytes=0-9', 'if-range': '"anders"' } },
    { path: '/assets/css/audio.css', headers: { range: 'bytes=0-9', 'if-range': etag } },
    { path: '/assets/css/audio.css', headers: { range: 'items=0-9' } },
    { path: '/media/doc.pdf', headers: { range: 'bytes=2-4' } },
  ]);
}

const profielen = [
  {
    naam: 'ontwikkeling, basis uit het verzoek',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    cases: [...wfCases('klonkt.test'), ...apCases(), ...noteCases(), ...outboxCases(), ...muziekCases(), ...mensenCases(), ...authCases({ base: 'http://klonkt.test' })],
  },
  {
    naam: 'productie achter een proxy',
    env: { NODE_ENV: 'production', PUBLIC_BASE_URL: 'https://test.example/' },
    host: 'test.example',
    base: 'https://test.example',
    headers: { 'x-forwarded-proto': 'https', 'x-forwarded-for': '203.0.113.7' },
    cases: [...wfCases('test.example'), ...apCases({ dev: false }), ...noteCases({ dev: false }), ...outboxCases(), ...muziekCases({ dev: false }), ...mensenCases(), ...authCases({ base: 'https://test.example' }),
      // Achter de proxy: de feed neemt het protocol uit X-Forwarded-Proto.
      { path: '/feed.xml' }, { path: '/sitemap.xml' }, { path: '/manifest.webmanifest' },
      // In productie een jaar in de cache, /media ook immutable.
      ...statischCases({ kort: true }),
      // OG-kaart in productie (en ongeldige encoding geeft exact dezelfde 400 zonder stack).
      { path: '/og/%E0.png' }],
  },
  {
    naam: 'PAP',
    env: { KLONKT_MODE: 'pap', PUBLIC_BASE_URL: 'https://pap.example' },
    host: 'pap.example',
    base: 'https://pap.example',
    cases: [...wfCases('pap.example'), ...apCases(), ...noteCases(), ...outboxCases({ pap: true }), ...muziekCases(), ...papRootCases(), ...authCases({ pap: true, base: 'https://pap.example' })],
  },
  {
    naam: 'federatie uit',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("INSERT INTO app_settings (key, value) VALUES ('ap_enabled', '0')").run();
      cirkelSeed(db, { veel: false });
    },
    // Zonder federatie zijn de routes weg: de 404-pagina.
    cases: [
      ...['/.well-known/nodeinfo', '/nodeinfo/2.1', '/.well-known/webfinger?resource=acct:kid@klonkt.test', '/ap/users/kid', '/ap/users/kid/followers',
        '/ap/notes/n-gewoon', '/ap/users/kid/featured', '/ap/users/kid/outbox', '/ap/users/kid/tracks', '/ap/users/kid/library',
        '/ap/users/kid/playlists/pl-mix', '/ap/users/kid/posts/n-losse/tracks']
        .map((p) => ({ path: p })),
      // De content negotiation hangt niet aan de federatie: het profiel wijst
      // nog naar een actor die er niet meer is.
      ...mensenCases(),
      // Zonder federatie komt een AP-pad bij de rest van de app, en dus langs de poorten.
      { method: 'DELETE', path: '/ap/users/kid', headers: { origin: 'https://kwaad.example' } },
      { method: 'POST', path: '/nodeinfo/2.1', headers: { origin: 'https://kwaad.example' } },
      { method: 'POST', path: '/nodeinfo/2.1' },
      // De Cirkel is er dan ook niet, ook met uitgelichte accounts.
      { path: '/cirkel' },
    ],
  },
  {
    naam: 'pagina\'s van de site',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    // Datums waar het archief over kan struikelen: ongeldig, een getal, de
    // jaarwisseling, en een lege.
    extra: (db) => {
      const post = db.prepare("INSERT INTO posts (id, site_id, author_id, slug, title, status, published_at) VALUES (?, 's1', 'u1', ?, ?, 'published', ?)");
      post.run('d-kapot', 'datum-kapot', 'Kapotte datum', 'garbage');
      post.run('d-getal', 'datum-getal', 'Datum als getal', 1700000000000);
      post.run('d-oudjaar', 'oudjaar', 'Oudjaar', '2024-12-31 23:30:00');
      post.run('d-leeg', 'datum-leeg', 'Lege datum', '');
      post.run('d-iso', 'datum-iso', 'ISO met zone', '2025-01-01T00:30:00+02:00');
      // Voor /tag en /type: een tag op een post voor fans, vrienden en alleen
      // de mensen erin (die horen er niet bij), en een paar soorten.
      db.prepare("UPDATE posts SET type = 'foto', tags = '[\"Live Music\"]' WHERE id = 'n-fans'").run();
      db.prepare("UPDATE posts SET type = 'audio' WHERE id = 'n-audio'").run();
      db.prepare("UPDATE posts SET tags = 'livemusic' WHERE id = 'n-friends'").run();
      db.prepare("UPDATE posts SET type = 'foto', tags = '#LiveMusic' WHERE id = 'n-direct'").run();
      db.prepare("UPDATE posts SET type = 'foto', tags = '[\"live-music\", \"Plaat\"]' WHERE id = 'n-album'").run();
      db.prepare("UPDATE users SET bio = 'Over <mij> & zo' WHERE id = 'u1'").run();
    },
    cases: [...paginaCases(), ...lijstCases()],
  },
  {
    naam: 'feeds',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => feedSeed(db),
    cases: feedCases(),
  },
  {
    naam: 'feeds, kapot',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => feedSeed(db, { kapot: true }),
    cases: feedCases({ kapot: true }),
  },
  {
    naam: 'statische bestanden',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    cases: [
      ...statischCases(),
      // OG-kaart: eerst zonder cache (vers getekend per server: status + koppen),
      // daarna nog eens uit de gedeelde cache byte voor byte met If-None-Match.
      { path: '/og/kid.png', koppen: ['content-type', 'cache-control'], lijf: false },
      { path: '/og/kid.png', conditional: true },
      { path: '/og/oma.png', koppen: ['content-type', 'cache-control'], lijf: false },
      { path: '/OG/oma.PNG/', conditional: true },
      { method: 'HEAD', path: '/og/kid.png' },
      { method: 'OPTIONS', path: '/og/kid.png' },
      { method: 'POST', path: '/og/kid.png', headers: { origin: 'http://klonkt.test' } },
      { path: '/og/bestaat-niet.png' },
      { path: '/og/.png' },
      { path: '/og/a/b.png' },
      { path: '/og/%E0.png', statusOnly: true },
    ],
  },
  {
    naam: 'zoeken',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => zoekSeed(db),
    cases: zoekCases(),
  },
  {
    naam: 'zoeken met premium en agenda',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      zoekSeed(db);
      const zet = db.prepare('INSERT OR REPLACE INTO app_settings (key, value) VALUES (?, ?)');
      zet.run('patreon_entitled', '1');
      zet.run('patreon_token_exp', '4102444800');
      zet.run('agenda_enabled', '1');
      db.prepare("UPDATE sites SET show_archive_link = 0 WHERE id = 's1'").run();
      const show = db.prepare('INSERT INTO shows (id, site_id, date, time, city, venue, country, notes) VALUES (?,?,?,?,?,?,?,?)');
      show.run('sh1', 's1', '2026-05-01', '20:00', 'Utrecht', 'Tivoli <Ronda>', 'NL', 'met band');
      show.run('sh2', 's1', '2026-04-01', null, 'Gent', '', null, null);
      show.run('sh3', 's1', '2026-06-01', '', 'Keulen', 'Club', 'DE', '50% korting');
      show.run('sh4', 's2', '2026-05-02', '21:00', 'Utrecht', 'Elders', 'NL', null);
    },
    cases: [
      ...['/search?q=utrecht', '/search?q=band', '/search?q=50%25', '/search?q=2026-04', '/search?q=agenda', '/search?q=a',
        '/search?q=pers', '/search?q=links', '/search?q=downloads', '/search?q=archief', '/search/results?q=utrecht', '/search/results?q=gent'].map((p) => ({ path: p })),
      { path: '/search?q=agenda', headers: { 'accept-language': 'en' } },
      { path: '/search/results?q=agenda', headers: { 'accept-language': 'de' } },
    ],
  },
  {
    naam: 'de Cirkel',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => cirkelSeed(db, { veel: true }),
    cases: cirkelCases(),
  },
  {
    naam: 'de Cirkel, klein en kapot',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      cirkelSeed(db, { veel: false });
      // De nieuwste rij heeft een null in zijn media: Node valt om op
      // `m.url`. Alleen 'geen datum' staat ervoor (als tekst sorteert hij
      // boven elke datum), dus met ?offset=2 valt hij erbuiten.
      db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, published, media_json, visibility)
        VALUES ('https://m.example/n/null', 'kid', 'https://m.example/users/anna', 'Anna', '<p>Leeg</p>', '2026-12-31T00:00:00Z', '[null]', 'public')`).run();
    },
    cases: [
      { path: '/cirkel' },
      { path: '/cirkel?append=1' },
      { path: '/cirkel?offset=2' },
      { path: '/cirkel?offset=2&append=1' },
    ],
  },
  {
    naam: 'de Cirkel, alleen boosts',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare(`INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, published, visibility)
        VALUES ('https://o.example/n/b1', 'kid', 'https://o.example/users/olga', 'Olga', '<p>Geboost</p>', '2026-03-01T00:00:00Z', 'unlisted')`).run();
      db.prepare("INSERT INTO ap_my_reactions (site_slug, target_uri, kind, created_at) VALUES ('kid', 'https://o.example/n/b1', 'boost', '2026-03-02 00:00:00')").run();
    },
    cases: [{ path: '/cirkel' }, { path: '/cirkel?append=1' }, { path: '/Cirkel/' }],
  },
  {
    naam: 'wardmodus',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      const voogd = db.prepare("INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at) VALUES (?,?,?,?,?)");
      voogd.run('kid', 'ward', 'https://voogd.example/users/a', 'accepted', '2026-01-01 00:00:00');
      voogd.run('kid', 'ward', 'https://voogd.example/users/z', 'offered', '2026-01-02 00:00:00');
    },
    cases: wardCases(),
  },
  {
    naam: 'kapotte profiellinks',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => db.prepare('UPDATE sites SET profile_links = ? WHERE slug = ?').run(JSON.stringify([{ platform: 'Mastodon', url: 'https://m.example/@kid' }, null]), 'kid'),
    cases: [
      { path: '/' },
    ],
  },
  {
    naam: 'eerste installatie',
    apart: true,
    leeg: true,
    env: { KLONKT_SETUP_CODE: INSTELCODE },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    tabellen: ['users', 'sites', 'site_members', 'app_settings', 'sessions'],
    cases: eersteCases(),
  },
  {
    naam: 'instelcode',
    apart: true,
    leeg: true,
    env: { KLONKT_SETUP_CODE: INSTELCODE },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    tabellen: ['users', 'sites'],
    cases: instelcodeCases(),
  },
  {
    naam: 'wachtwoord herstellen',
    apart: true,
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      const zet = db.prepare('UPDATE users SET reset_token = ?, reset_token_expires = ? WHERE id = ?');
      zet.run(crypto.createHash('sha256').update('verlopen').digest('hex'), '2026-01-01T00:00:00.000Z', 'u4');
      zet.run(crypto.createHash('sha256').update('geldig').digest('hex'), '2999-01-01T00:00:00.000Z', 'u3');
      // Een ingelogde websessie en een OAuth-code van u1 moeten bij resetten weg (shaer-az0y).
      db.prepare('INSERT INTO sessions (sid, expiresAt, data) VALUES (?, ?, ?)')
        .run('sessie-indringer-u1', '2999-01-01T00:00:00.000Z', JSON.stringify({ user: { id: 'u1', username: 'u1' } }));
      db.prepare('INSERT INTO oauth_codes (code, client_id, user_id, site_slug, redirect_uri, expires_at) VALUES (?, ?, ?, ?, ?, ?)')
        .run('code-indringer-u1', 'c1', 'u1', 'kid', 'http://localhost/cb', '2999-01-01T00:00:00Z');
    },
    tabellen: ['users', 'sessions', 'oauth_tokens', 'oauth_codes'],
    cases: herstelCases(),
  },
  {
    naam: 'PAP, vertrek en opgeheven',
    env: { KLONKT_MODE: 'pap', PUBLIC_BASE_URL: 'https://pap.example' },
    host: 'pap.example',
    base: 'https://pap.example',
    extra: (db) => {
      db.prepare('INSERT INTO users (id, username, email, password_hash, role, pap_closing_at) VALUES (?,?,?,?,?,?)')
        .run('u-sluit', 'sluit', 'sluit@t', WACHTWOORD, 'member', '2026-12-10T00:00:00Z');
      db.prepare('INSERT INTO sites (id, slug, title, description, owner_id) VALUES (?,?,?,?,?)')
        .run('s-sluit', 'sluit', 'Vertrekt', 'Geheime omschrijving', 'u-sluit');
      db.prepare('INSERT INTO pap_departed (slug, held) VALUES (?, ?), (?, ?)')
        .run('opgeheven', 0, 'bewaard', 1);
      db.prepare('INSERT INTO ap_keys (slug, public_pem, private_pem) VALUES (?, ?, ?)')
        .run('opgeheven', 'PUBLIC-KEY-PEM', 'PRIVATE-KEY-PEM');
    },
    cases: [
      { path: '/.well-known/webfinger?resource=acct:sluit@pap.example' },
      { path: '/.well-known/webfinger?resource=acct:opgeheven@pap.example' },
      { path: '/.well-known/webfinger?resource=acct:bewaard@pap.example' },
      { path: '/ap/users/sluit', headers: AP_JSON },
      { path: '/ap/users/sluit/followers' },
      { path: '/ap/users/sluit', headers: { authorization: 'Bearer onbekend-token-van-twintig' } },
      { path: '/ap/users/opgeheven', headers: AP_JSON },
      { path: '/ap/users/opgeheven/outbox' },
      { path: '/ap/users/bewaard', headers: AP_JSON },
      { ...stuur('/auth/login', 'username=opgeheven&password=geheim') },
      { ...stuur('/auth/login', 'username=sluit&password=geheim'), bewaar: 'sluitend' },
      { path: '/', koek: 'sluitend:eigen' },
      { path: '/account', koek: 'sluitend:eigen' },
      { path: '/lang/en', koek: 'sluitend:eigen' },
    ],
  },
  {
    naam: 'federatie: ondertekend lezen',
    env: { PUBLIC_BASE_URL: 'http://klonkt.test', AP_ALLOW_HOSTS: peer.host },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      const moved = `${peer.base}/users/verhuisd`;
      const volger = `${peer.base}/users/volger`;
      const prive = `${peer.base}/users/prive`;
      const geblokt = `${peer.base}/users/geblokt`;
      db.prepare("UPDATE sites SET moved_to = ? WHERE slug IN ('kid', 'oma')").run(moved);
      db.prepare('INSERT INTO ap_followers (slug, actor_uri, created_at) VALUES (?, ?, ?), (?, ?, ?), (?, ?, ?)')
        .run('kid', volger, '2026-03-01 00:00:00', 'kid', prive, '2026-03-01 00:00:00', 'oma', volger, '2026-03-01 00:00:00');
      db.prepare("INSERT INTO ap_blocks (slug, target, kind, label, created_at) VALUES ('kid', ?, 'actor', ?, '2026-03-01 00:00:00')")
        .run(geblokt, geblokt);
      db.prepare(`INSERT INTO ap_outbox (id, site_slug, post_id, in_reply_to, to_actor, to_actors, content, visibility, created_at)
        VALUES ('r-dm-peer', 'oma', 'n-oma', '', ?, ?, '<p>Voor de volger</p>', 'direct', '2026-03-02 10:00:00')`)
        .run(volger, JSON.stringify([volger]));
      db.prepare("INSERT INTO posts (id, site_id, author_id, slug, title, content, fan_only, ap_visibility, status, published_at) VALUES ('n-oma-fans', 's2', 'u1', 'oma-fans', 'Oma Fans', 'Alleen vrienden van oma', 1, 'public', 'published', '2026-03-05 10:00:00'), ('n-oma-direct', 's2', 'u1', 'oma-direct', 'Oma Direct', '[[track:t2]] Geheim van oma', 1, 'direct', 'published', '2026-03-06 10:00:00')").run();
      db.prepare("INSERT INTO playlists (id, site_id, title, created_at) VALUES ('pl-oma', 's2', 'Oma Plaat', '2026-01-10 00:00:00')").run();
      db.prepare("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES ('pl-oma', 't2', 1)").run();
      db.prepare("INSERT INTO ap_migration (slug, origin, target, source_actor, is_public) VALUES ('kid', 'https://oud.example/n/1', 'http://klonkt.test/ap/notes/n-gewoon', ?, 1), ('kid', 'https://oud.example/n/2', 'http://klonkt.test/ap/notes/n-fans', ?, 0)")
        .run(moved, moved);
      db.prepare("INSERT INTO ap_moves (slug, move_id, source_actor, target_actor, activity_json, actor_json) VALUES ('kid', 'https://oud.example/move-1', ?, 'http://klonkt.test/ap/users/kid', ?, ?)")
        .run(moved, JSON.stringify({ published: '2026-03-01T00:00:00Z' }), JSON.stringify({ id: moved, type: 'Person' }));
    },
    cases: [
      { path: '/ap/notes/n-fans', headers: peer.signGet('vreemde', '/ap/notes/n-fans') },
      { path: '/ap/notes/n-fans', headers: peer.signGet('geblokt', '/ap/notes/n-fans') },
      { path: '/ap/notes/n-fans', headers: peer.signGet('volger', '/ap/notes/n-fans') },
      // Tweede keer als volger: sleutel zit in cache.
      { path: '/ap/notes/n-fans', headers: peer.signGet('volger', '/ap/notes/n-fans') },
      // Authorized fetch: /users/prive geeft 401 zonder Signature, 200 zodra Klonkt tekent.
      { path: '/ap/notes/n-fans', headers: peer.signGet('prive', '/ap/notes/n-fans') },
      // Verlopen Date wordt geweigerd.
      { path: '/ap/notes/n-fans', headers: peer.signGet('volger', '/ap/notes/n-fans', 'Thu, 01 Jan 1970 00:00:00 GMT') },
      { path: '/ap/notes/n-gewoon', headers: peer.signGet('geblokt', '/ap/notes/n-gewoon') },
      { path: '/ap/notes/n-direct', headers: peer.signGet('volger', '/ap/notes/n-direct') },
      { path: '/ap/notes/n-direct', headers: peer.signGet('verhuisd', '/ap/notes/n-direct') },
      { path: '/ap/notes/r-dm-peer', headers: peer.signGet('vreemde', '/ap/notes/r-dm-peer') },
      { path: '/ap/notes/r-dm-peer', headers: peer.signGet('volger', '/ap/notes/r-dm-peer') },
      { path: '/ap/notes/n-gewoon/replies', headers: peer.signGet('volger', '/ap/notes/n-gewoon/replies') },
      { path: '/ap/notes/n-gewoon/replies', headers: peer.signGet('geblokt', '/ap/notes/n-gewoon/replies') },
      { path: '/ap/users/oma/outbox', headers: peer.signGet('geblokt', '/ap/users/oma/outbox') },
      { path: '/ap/users/oma/outbox', headers: peer.signGet('volger', '/ap/users/oma/outbox') },
      { path: '/ap/users/oma/outbox', headers: peer.signGet('verhuisd', '/ap/users/oma/outbox') },
      { path: '/ap/users/oma/tracks', headers: peer.signGet('volger', '/ap/users/oma/tracks') },
      { path: '/ap/users/oma/tracks', headers: peer.signGet('verhuisd', '/ap/users/oma/tracks') },
      { path: '/ap/users/oma/playlists/pl-oma', headers: peer.signGet('volger', '/ap/users/oma/playlists/pl-oma') },
      { path: '/ap/users/oma/playlists/pl-oma', headers: peer.signGet('verhuisd', '/ap/users/oma/playlists/pl-oma') },
      '/ap/users/kid/migration',
      '/ap/users/kid/migration?page=1',
      { path: '/ap/users/kid/migration?page=1', headers: bearer('eigenaar') },
      { path: '/ap/users/kid/migration?page=1', headers: peer.signGet('volger', '/ap/users/kid/migration?page=1') },
      '/ap/users/kid/moves',
    ],
  },
  {
    naam: 'federatie: binnenkomende inbox',
    apart: true,
    env: { PUBLIC_BASE_URL: 'http://klonkt.test', AP_ALLOW_HOSTS: peer.host },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("UPDATE sites SET approve_followers = 0 WHERE slug = 'kid'").run();
      db.prepare("INSERT INTO ap_blocks (slug, target, kind, label, created_at) VALUES ('kid', ?, 'actor', ?, '2026-03-01 00:00:00')")
        .run(`${peer.base}/users/geblokt`, `${peer.base}/users/geblokt`);
      db.prepare("INSERT INTO ap_following (slug, actor_uri, handle, name, inbox, status, created_at) VALUES ('kid', ?, '@volger@peer', 'Volger', ?, 'accepted', '2026-03-01 00:00:00'), ('kid', ?, '@fw@peer', 'Fw', ?, 'pending', '2026-03-01 00:00:00')")
        .run(`${peer.base}/users/volger`, `${peer.base}/users/volger/inbox`, `${peer.base}/users/fw`, `${peer.base}/users/fw/inbox`);
    },
    tabellen: ['ap_followers', 'ap_following', 'ap_timeline', 'ap_interactions', 'ap_reports', 'notifications'],
    cases: [
      { method: 'POST', path: '/ap/users/kid/inbox', headers: { 'content-type': 'application/activity+json' }, body: JSON.stringify({ type: 'Follow', actor: `${peer.base}/users/volger`, object: 'http://klonkt.test/ap/users/kid' }), koppen: ['ratelimit-limit'] },
      { method: 'POST', path: '/ap/inbox', headers: { 'content-type': 'application/activity+json' }, body: '{kapot', statusOnly: true },
      peer.signPost('geblokt', '/ap/users/kid/inbox', { '@context': 'https://www.w3.org/ns/activitystreams', id: `${peer.base}/act/g1`, type: 'Follow', actor: `${peer.base}/users/geblokt`, object: 'http://klonkt.test/ap/users/kid' }),
      peer.signPost('volger', '/ap/users/kid/inbox', { '@context': 'https://www.w3.org/ns/activitystreams', id: `${peer.base}/act/f1`, type: 'Follow', actor: `${peer.base}/users/volger`, object: 'http://klonkt.test/ap/users/kid' }),
      peer.signPost('fw', '/ap/inbox', {
        '@context': 'https://www.w3.org/ns/activitystreams',
        id: `${peer.base}/act/fw-acc`,
        type: 'Accept',
        actor: `${peer.base}/users/fw`,
        object: { id: `http://klonkt.test/ap/users/kid#follows/uuid-1`, type: 'Follow', actor: 'http://klonkt.test/ap/users/kid', object: `${peer.base}/users/fw` },
      }),
      peer.signPost('volger', '/ap/inbox', {
        '@context': 'https://www.w3.org/ns/activitystreams',
        id: `${peer.base}/act/c1`,
        type: 'Create',
        actor: `${peer.base}/users/volger`,
        object: {
          id: `${peer.base}/notes/p1`,
          type: 'Note',
          attributedTo: `${peer.base}/users/volger`,
          to: ['https://www.w3.org/ns/activitystreams#Public'],
          content: '<p>Pariteitstekst</p>',
          published: '2026-03-10T12:00:00Z',
        },
      }),
      peer.signPost('volger', '/ap/inbox', {
        '@context': 'https://www.w3.org/ns/activitystreams',
        id: `${peer.base}/act/c2`,
        type: 'Create',
        actor: `${peer.base}/users/volger`,
        object: {
          id: `${peer.base}/notes/p2`,
          type: 'Note',
          attributedTo: `${peer.base}/users/volger`,
          to: ['https://www.w3.org/ns/activitystreams#Public'],
          content: '<p>Blijvende post</p>',
          published: '2026-03-10T12:05:00Z',
        },
      }),
      peer.signPost('volger', '/ap/users/kid/inbox', {
        '@context': 'https://www.w3.org/ns/activitystreams',
        id: `${peer.base}/act/l1`,
        type: 'Like',
        actor: `${peer.base}/users/volger`,
        object: 'http://klonkt.test/ap/notes/n-gewoon',
      }),
      peer.signPost('volger', '/ap/inbox', {
        '@context': 'https://www.w3.org/ns/activitystreams',
        id: `${peer.base}/act/fl1`,
        type: 'Flag',
        actor: `${peer.base}/users/volger`,
        content: '<p>Melding</p>',
        object: ['http://klonkt.test/ap/users/kid', 'http://klonkt.test/ap/notes/n-gewoon'],
      }),
      peer.signPost('volger', '/ap/inbox', {
        '@context': 'https://www.w3.org/ns/activitystreams',
        id: `${peer.base}/act/d1`,
        type: 'Delete',
        actor: `${peer.base}/users/volger`,
        object: `${peer.base}/notes/p1`,
      }),
      peer.signPost('volger', '/ap/users/kid/inbox', {
        '@context': 'https://www.w3.org/ns/activitystreams',
        id: `${peer.base}/act/u1`,
        type: 'Undo',
        actor: `${peer.base}/users/volger`,
        object: { id: `${peer.base}/act/f1`, type: 'Follow', actor: `${peer.base}/users/volger`, object: 'http://klonkt.test/ap/users/kid' },
      }),
    ],
  },
  {
    naam: 'gerelateerde posts en cirkel',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => cirkelSeed(db, { veel: false }),
    cases: [
      { path: '/een' },
      { path: '/tags' },
      { path: '/gewoon' },
      { path: '/album' },
    ],
  },
  {
    naam: 'PAP, aanmelden',
    apart: true,
    env: { KLONKT_MODE: 'pap', PUBLIC_BASE_URL: 'https://pap.example' },
    host: 'pap.example',
    base: 'https://pap.example',
    tabellen: ['users', 'sites', 'site_members', 'pap_audit_events', 'sessions'],
    cases: aanmeldCases(),
  },
  {
    naam: 'OpenWebAuth',
    apart: true,
    env: { PUBLIC_BASE_URL: 'http://klonkt.test' },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      const nu = Date.now();
      const token = db.prepare('INSERT INTO owa_tokens (token, actor_uri, created_at) VALUES (?,?,?)');
      for (const [t, oud] of [['vers', 0], ['vers2', 0], ['vers3', 0], ['oud', 4 * 60_000], ['heel-oud', 3_600_000]]) {
        token.run(t, 'https://elders.example/users/gast', nu - oud);
      }
    },
    tabellen: ['owa_tokens', 'sessions'],
    cases: owaCases(),
  },
  {
    naam: 'premium: pagina\'s en formulieren',
    apart: true,
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => premiumVul(db),
    tabellen: ['subscribers', 'link_clicks', 'sessions'],
    cases: premiumCases(),
  },
  {
    naam: 'premium: uit',
    apart: true,
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => premiumVul(db, { premium: false }),
    tabellen: ['subscribers', 'link_clicks', 'sessions'],
    cases: premiumUitCases(),
  },
  {
    naam: 'premium: zonder audio',
    env: { KLONKT_AUDIO: 'off' },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => premiumVul(db),
    cases: zonderAudioCases(),
  },
  {
    naam: 'premium: agenda uit, links als object',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => premiumVul(db, { agenda: false, links: JSON.stringify({ 0: { platform: 'Mastodon', url: 'https://obj.example/' }, x: { url: 'https://x.example' } }) }),
    cases: [
      { path: '/shows' },
      stuur('/shows/notify', 'email=a%40b.nl'),
      { method: 'OPTIONS', path: '/shows' },
      { path: '/links' },
      { path: '/links/go/0' },
      { path: '/links/go/1' },
      { path: '/pers' },
    ],
  },
  {
    naam: 'premium: links met null, titel met script',
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      premiumVul(db, { links: JSON.stringify([{ platform: 'Mastodon', url: 'https://m.example/@kid' }, null, { url: 'https://twee.example' }]) });
      db.prepare("UPDATE audio_tracks SET title = ? WHERE id = 't4'").run('Vier </script><script>alert(1)</script>');
    },
    cases: [
      { path: '/links' },
      { path: '/links/go/1' },
      { path: '/links/go/2' },
      { path: '/embed' },
      { path: '/embed?post=links' },
      { path: '/pers' },
      { path: '/downloads' },
    ],
  },
  {
    naam: 'premium: met SMTP',
    apart: true,
    env: {},
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => premiumVul(db, { smtp: smtpNode.port }),
    // Elke server zijn eigen nep-SMTP, zodat de mails naast elkaar kunnen.
    rust: (db) => db.prepare("UPDATE app_settings SET value = ? WHERE key = 'smtp_port'").run(String(smtpRust.port)),
    tabellen: ['subscribers', 'sessions'],
    cases: [
      stuur('/nieuwsbrief', 'email=%20Post%40Fan.Example'),
      stuur('/nieuwsbrief', 'email=vast%40fan.example'),
      stuur('/nieuwsbrief', 'email=wacht%40fan.example'),
      stuur('/nieuwsbrief', 'email=fout'),
      stuur('/shows/notify', 'email=show%40fan.example'),
      stuur('/shows/notify', 'email=vast%40fan.example'),
      stuur('/download/t4', 'email=dl%40fan.example'),
      { ...stuur('/nieuwsbrief', 'email=proxy%40fan.example'), headers: { ...FORMULIER, host: 'Elders.Example:8080' } },
    ],
    na: premiumMails,
  },
  {
    naam: 'premium: SMTP onbereikbaar',
    apart: true,
    env: { PUBLIC_BASE_URL: 'https://kid.example/' },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    // Een poort waar niemand luistert.
    extra: (db) => premiumVul(db, { smtp: 9 }),
    tabellen: ['subscribers'],
    cases: [
      stuur('/nieuwsbrief', 'email=post%40fan.example'),
      stuur('/shows/notify', 'email=show%40fan.example'),
    ],
  },
  {
    naam: 'OAuth en C2S',
    apart: true,
    tabellen: ['sites', 'identity_proof_clients'],
    env: { PUBLIC_BASE_URL: 'http://klonkt.test' },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("INSERT INTO ap_mentions (slug, object_uri, actor_uri, actor_name, content, published) VALUES ('kid', 'https://m.example/m/1', 'https://m.example/users/anna', 'Anna', '<p>Hoi prive</p>', '2026-03-10T10:00:00Z')").run();
      db.prepare("INSERT INTO ap_my_reactions (site_slug, target_uri, kind) VALUES ('kid', 'https://m.example/m/1', 'like')").run();
      db.prepare("INSERT INTO ap_blocks (slug, target, kind, label, created_at) VALUES ('kid', 'spam.example', 'domain', 'spam.example', '2026-03-01 00:00:00')").run();
    },
    cases: [
      '/.well-known/oauth-authorization-server',
      {
        method: 'POST',
        path: '/oauth/register',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ client_name: 'Bad', redirect_uris: ['javascript:alert(1)'] }),
      },
      '/oauth/authorize?client_id=onbekend&redirect_uri=https%3A%2F%2Fapp.example%2Fcb',
      {
        method: 'POST',
        path: '/oauth/token',
        headers: FORMULIER,
        body: 'grant_type=authorization_code&code=ongeldig&client_id=x&redirect_uri=https%3A%2F%2Fapp.example%2Fcb&code_verifier=y',
      },
      { path: '/ap/users/kid/inbox', headers: bearer('lezen') },
      { path: '/ap/users/kid/inbox?changes=1&since=0', headers: bearer('lezen') },
      { path: '/ap/users/kid/conversations', headers: bearer('lezen') },
      { path: '/ap/users/kid/messages', headers: bearer('lezen') },
      { path: '/ap/users/kid/messages?with=nonsens', headers: bearer('lezen') },
      { path: '/ap/users/kid/liked', headers: bearer('lezen') },
      { path: '/ap/users/kid/blocked', headers: bearer('lezen') },
      { path: '/ap/users/kid/follow-requests', headers: bearer('lezen') },
      '/ap/users/kid/follow-requests',
      { path: '/ap/users/kid/sent-follow-requests', headers: bearer('lezen') },
      '/ap/users/kid/sent-follow-requests',
      { path: '/ap/users/kid/queues/offers', headers: bearer('lezen') },
      { path: '/ap/users/kid/queues/follows', headers: bearer('lezen') },
      { path: '/ap/users/kid/queues/outgoing-follows', headers: bearer('lezen') },
      { path: '/ap/users/kid/queues/wards', headers: bearer('lezen') },
      { path: '/ap/users/kid/queues/guardians', headers: bearer('lezen') },
      { path: '/ap/users/kid/queues/help', headers: bearer('lezen') },
      { path: '/ap/users/kid/log', headers: bearer('lezen') },
      { path: '/ap/users/kid/openDoors', headers: bearer('lezen'), statusOnly: true },
      { path: '/ap/users/kid/openDoors', headers: bearer('deur') },
      {
        method: 'POST',
        path: '/ap/users/kid/actors/refresh',
        headers: { ...bearer('lezen'), 'content-type': 'application/json' },
        body: JSON.stringify({ actors: ['http://m.example/u/x', 'https://m.example/users/onbekend'] }),
      },
      { method: 'POST', path: '/ap/users/kid/actors/refresh', headers: { 'content-type': 'application/json' }, body: '{}' },
      {
        method: 'POST',
        path: '/ap/users/kid/identityProofs',
        headers: { ...bearer('deur'), 'content-type': 'application/json' },
        body: JSON.stringify(verklaring(9, 'http://klonkt.test/ap/users/kid')),
      },
      {
        method: 'DELETE',
        path: `/ap/users/kid/identityProofs?subject=${encodeURIComponent(didOf(9))}`,
        headers: bearer('deur'),
      },
      {
        method: 'POST',
        path: '/ap/users/kid/outbox',
        headers: { ...bearer('lezen'), 'content-type': 'application/activity+json' },
        body: JSON.stringify({ type: 'Note', content: 'x', to: [] }),
      },
      {
        method: 'POST',
        path: '/ap/users/kid/outbox',
        headers: { ...bearer('eigenaar'), 'content-type': 'application/activity+json' },
        body: JSON.stringify({ type: 'Follow' }),
      },
    ],
  },
  {
    naam: 'Guardian en Live',
    apart: true,
    tabellen: ['ap_guardianships', 'ap_guardian_events'],
    env: { PUBLIC_BASE_URL: 'http://klonkt.test' },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare('INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, created_at) VALUES (?,?,?,?,?,?), (?,?,?,?,?,?)').run(
        'kid', 'guardian', 'http://klonkt.test/ap/users/oma', '@oma@klonkt.test', 'accepted', '2026-03-01 00:00:00',
        'oma', 'ward', 'http://klonkt.test/ap/users/kid', '@kid@klonkt.test', 'accepted', '2026-03-01 00:00:00',
      );
      db.prepare('INSERT INTO ap_mentions (slug, object_uri, actor_uri, actor_name, actor_handle, content, help_request, published, created_at) VALUES (?,?,?,?,?,?,?,?,?)').run(
        'kid', 'http://klonkt.test/ap/notes/h1', 'http://klonkt.test/ap/users/oma', 'Oma', '@oma@klonkt.test', '<p>Help gevraagd</p>', 1, '2026-03-02T10:00:00Z', '2026-03-02 10:00:00',
      );
    },
    cases: [
      '/guardian',
      '/guardian/manifest.webmanifest',
      '/guardian/icon.svg',
      '/guardian/app.js',
      '/guardian/app.css',
      '/media/thumb/999/test.png',
      '/img/a/96?u=https%3A%2F%2Fx.example%2Fa.png&s=ongeldig',
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'eigenaar' },
      { path: '/guardian?site=kid', koek: 'eigenaar:eigen' },
      { path: '/guardian/api/state?site=kid', koek: 'eigenaar:eigen', conditional: true },
      { path: '/guardian/api/feed?site=kid', koek: 'eigenaar:eigen' },
      { path: '/guardian/api/follow-requests?site=kid', koek: 'eigenaar:eigen' },
      { path: '/guardian/api/events?site=kid', koek: 'eigenaar:eigen' },
      { path: '/guardian/wards/release-check?site=kid&uri=http%3A%2F%2Fklonkt.test%2Fap%2Fusers%2Foma', koek: 'eigenaar:eigen' },
      { path: '/guardian/wards/guardians?site=kid&uri=http%3A%2F%2Fklonkt.test%2Fap%2Fusers%2Foma', koek: 'eigenaar:eigen' },
      {
        method: 'POST',
        path: '/guardian/wards/embeds?site=kid',
        koek: 'eigenaar:eigen',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ uri: 'http://klonkt.test/ap/users/oma', feature: 'shaer:onzin', allow: true }),
      },
      {
        method: 'POST',
        path: '/guardian/wards/embeds?site=kid',
        koek: 'eigenaar:eigen',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ uri: 'http://klonkt.test/ap/users/oma', feature: 'shaer:externalEmbeds', allow: true }),
        statusOnly: true,
      },
    ],
  },
  {
    // shaer-rfp1 en shaer-hyak: de stand van een volgverzoek in de wachtrij, en
    // een antwoord langs elke weg (C2S, PWA, een guardian elders). kid is
    // guardian van oma, net als hierboven; opa op de nep-server ook.
    naam: 'Guardian: volgverzoeken beantwoorden',
    apart: true,
    tabellen: [],
    env: { PUBLIC_BASE_URL: 'http://klonkt.test', AP_ALLOW_HOSTS: peer.host },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      const opa = `${peer.base}/users/opa`;
      db.prepare('INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, created_at) VALUES (?,?,?,?,?,?), (?,?,?,?,?,?), (?,?,?,?,?,?)').run(
        'kid', 'guardian', 'http://klonkt.test/ap/users/oma', '@oma@klonkt.test', 'accepted', '2026-03-01 00:00:00',
        'oma', 'ward', 'http://klonkt.test/ap/users/kid', '@kid@klonkt.test', 'accepted', '2026-03-01 00:00:00',
        'oma', 'ward', opa, '@opa@peer', 'accepted', '2026-03-01 00:00:00',
      );
      const inkomend = db.prepare(`INSERT INTO ap_pending_follows (id, ward_slug, follower_uri, follower_inbox, follower_handle, activity_json, quorum, status, created_at)
        VALUES (?, 'oma', ?, ?, ?, ?, 'any', 'pending', '2026-03-02 10:00:00')`);
      for (const [id, wie] of [['f-in-1', 'anna'], ['f-in-2', 'boris'], ['f-in-3', 'carla']]) {
        const uri = `${peer.base}/users/${wie}`;
        inkomend.run(id, uri, `${uri}/inbox`, `@${wie}@peer`, JSON.stringify({ id, type: 'Follow', actor: uri, object: 'http://klonkt.test/ap/users/oma' }));
      }
      const uitgaand = db.prepare(`INSERT INTO ap_pending_outgoing_follows (id, ward_slug, target_uri, target_inbox, target_handle, quorum, status, created_at)
        VALUES (?, 'oma', ?, ?, ?, 'any', 'pending', '2026-03-02 11:00:00')`);
      for (const [id, wie] of [['f-uit-1', 'band'], ['f-uit-2', 'band2']]) {
        const uri = `${peer.base}/users/${wie}`;
        uitgaand.run(id, uri, `${uri}/inbox`, `@${wie}@peer`);
      }
      db.prepare("INSERT INTO ap_pending_follow_approvals (follow_id, guardian_uri, decision, created_at) VALUES ('f-in-3', ?, 'approve', '2026-03-02 12:00:00')").run(opa);
    },
    cases: (() => {
      const c2s = (tok, type, object) => ({
        method: 'POST',
        path: `/ap/users/${TOKENS[tok].site}/outbox`,
        headers: { ...bearer(tok), 'content-type': 'application/activity+json' },
        body: JSON.stringify({ type, object }),
      });
      const pwa = (pad, decision) => ({
        method: 'POST',
        path: `/guardian/api/${pad}?site=kid`,
        koek: 'eigenaar:eigen',
        headers: { 'content-type': 'application/json', origin: 'http://klonkt.test' },
        body: JSON.stringify({ decision }),
      });
      const wachtrijen = (tok) => ['follows', 'outgoing-follows', 'wards'].map((q) => ({ path: `/ap/users/${TOKENS[tok].site}/queues/${q}`, headers: bearer(tok) }));
      return [
        ...wachtrijen('eigenaar'),
        ...wachtrijen('oma'),
        c2s('eigenaar', 'Accept', 'f-in-1'),
        c2s('eigenaar', 'Accept', 'f-in-1'),
        c2s('oma', 'Accept', 'f-in-3'),
        c2s('oma', 'Accept', 'f-uit-1'),
        c2s('eigenaar', 'Reject', 'f-uit-1'),
        c2s('eigenaar', 'Accept', 'f-uit-1'),
        c2s('eigenaar', 'Accept', { id: 'https://elders.example/offer/1', type: 'Offer' }),
        { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'eigenaar' },
        pwa('follow/f-in-2', 'reject'),
        pwa('follow/f-in-2', 'approve'),
        pwa('outgoing-follow/onbekend', 'approve'),
        peer.signPost('opa', '/ap/users/oma/inbox', {
          '@context': 'https://www.w3.org/ns/activitystreams',
          id: `${peer.base}/users/opa#akkoord-1`,
          type: 'Accept',
          actor: `${peer.base}/users/opa`,
          to: ['http://klonkt.test/ap/users/oma'],
          object: { id: 'f-uit-2', type: 'Follow' },
          'shaer:followApproval': true,
        }),
        ...wachtrijen('eigenaar'),
        ...wachtrijen('oma'),
      ];
    })(),
  },
  {
    // shaer-21r2: een emoji-domein met een ZWJ. Node 20 en de url-crate van
    // Rust weigeren het in hun URL-parser; Node 24 (deze toets) neemt het aan.
    // Formulieren, de volgpagina en ?owt= moeten er gewoon werken.
    naam: 'Emoji-domein',
    apart: true,
    tabellen: [],
    env: { PUBLIC_BASE_URL: 'https://xn--1ug26vqu9rgp9h.is.wildenvrij.nl' },
    host: 'xn--1ug26vqu9rgp9h.is.wildenvrij.nl',
    base: 'https://xn--1ug26vqu9rgp9h.is.wildenvrij.nl',
    cases: [
      '/ap/users/kid/follow',
      '/?owt=onbekend-token',
      { ...stuur('/auth/login', 'username=u1&password=geheim', { origin: 'https://kwaad.example' }) },
      { ...stuur('/auth/login', 'username=u1&password=geheim', { origin: 'https://xn--1ug26vqu9rgp9h.is.wildenvrij.nl' }), bewaar: 'god' },
      { ...stuur('/auth/login', 'username=u1&password=geheim', { origin: 'https://xn--1ug26vqu9rgp9h.is.wildenvrij.nl.kwaad.example' }) },
      { path: '/guardian/api/follow-requests?site=kid', koek: 'god:eigen' },
    ],
  },
  {
    // shaer-5c9y: een direct bericht waarvan het vinkje 'alleen voor fans' al af
    // is, staat niet in de outbox, niet bij de vastgezette posts en krijgt geen
    // omleiding naar zijn noot.
    naam: 'Direct bericht zonder fan_only',
    apart: true,
    tabellen: [],
    env: { PUBLIC_BASE_URL: 'http://klonkt.test' },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      const post = db.prepare(`INSERT INTO posts (id, site_id, author_id, slug, title, content, status, fan_only, ap_visibility, pinned, published_at, created_at)
        VALUES (?, 's1', 'u1', ?, '', ?, 'published', ?, ?, 1, '2026-12-20T10:00:00Z', '2026-12-20T10:00:00Z')`);
      post.run('p-open', 'open-5c9y', '<p>voor iedereen</p>', 0, 'public');
      post.run('p-direct', 'n-direct', '<p>alleen voor jou</p>', 1, 'direct');
      post.run('p-oud', 'n-oud', '<p>alleen voor jou, ooit bewerkt</p>', 0, 'direct');
    },
    cases: [
      ...['/outbox', '/outbox?page=1', '/featured', '/featured?page=1'].map((p) => ({ path: `/ap/users/kid${p}`, headers: { accept: 'application/activity+json' } })),
      ...['p-open', 'p-direct', 'p-oud'].map((id) => ({ path: `/${id}`, headers: { accept: 'application/activity+json' } })),
      { path: '/ap/notes/p-oud', headers: { accept: 'application/activity+json' } },
    ],
  },
  {
    naam: 'Accountbeheer (niet-PAP)',
    apart: true,
    tabellen: ['users', 'sites', 'oauth_tokens', 'sessions'],
    env: { PUBLIC_BASE_URL: 'http://klonkt.test' },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("INSERT OR IGNORE INTO oauth_clients (client_id, client_name, redirect_uris) VALUES ('c-acct', 'AccountApp', '[]')").run();
      db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES ('tok-acct-1', 'c-acct', 'u1', 'kid', 'read write')").run();
    },
    cases: [
      '/account',
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'u1' },
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'u1_b' },
      { path: '/account', koek: 'u1:eigen' },
      { ...stuur('/account/profile', 'username=u1_nieuw&email=u1%40t.test&bio=Hallo'), koek: 'u1:eigen' },
      { ...stuur('/account/lang', 'lang=de'), koek: 'u1:eigen' },
      { ...stuur('/account/site', 'site_title=Nieuwe%20Site&site_tagline=Sub'), koek: 'u1:eigen' },
      { ...stuur('/account/links', 'profile_link_platform=website&profile_link_url=https%3A%2F%2Fklonkt.example'), koek: 'u1:eigen' },
      { ...stuur('/account/oauth/revoke', 'token_hash=tok-acct-1'), koek: 'u1:eigen' },
      { ...stuur('/account/password', 'current=geheim&new_password=geheim22&confirm=geheim22'), koek: 'u1:eigen' },
      { path: '/account', koek: 'u1_b:eigen' },
      { path: '/account', koek: 'u1:eigen' },
    ],
  },
  {
    naam: 'PAP account, actor, vertrek en admin',
    apart: true,
    tabellen: ['users', 'sites', 'pap_audit_events', 'ap_reports', 'pap_moderation_actions', 'ap_following'],
    env: { KLONKT_MODE: 'pap', PUBLIC_BASE_URL: 'http://klonkt.test' },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("UPDATE users SET role = 'god', pap_status = 'approved' WHERE id = 'u1'").run();
      db.prepare("UPDATE users SET role = 'member', pap_status = 'approved', pap_moderator = 1, pap_suspended_at = NULL WHERE id = 'u2'").run();
      db.prepare("UPDATE users SET role = 'member', pap_status = 'pending' WHERE id = 'u3'").run();
      db.prepare("UPDATE users SET role = 'member', pap_status = 'approved', readonly = 0 WHERE id = 'u4'").run();
      db.prepare("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s-vier', 'vier', 'Vier', 'u4', 0)").run();
      db.prepare("UPDATE sites SET owner_id = 'u3' WHERE id = 's4'").run();
      db.prepare("INSERT INTO posts (id, site_id, author_id, slug, title, content, status, created_at) VALUES ('n-leent', 's4', 'u3', 'leent-p', 'Meldingtekst', '<p>Inhoud</p>', 'published', '2026-03-01 00:00:00')").run();
      db.prepare("INSERT INTO ap_reports (id, slug, actor_uri, content, objects, seen) VALUES (1, 'leent', 'https://other.example/u', 'spam', ?, 0)")
        .run(JSON.stringify(['http://klonkt.test/ap/notes/n-leent']));
    },
    cases: [
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'baas' },
      { ...stuur('/auth/login', 'username=u2&password=geheim'), bewaar: 'modo' },
      { ...stuur('/auth/login', 'username=demo&password=geheim'), bewaar: 'vier' },
      { path: '/account', koek: 'baas:eigen' },
      { ...stuur('/account/actor/settings', 'aliases=https%3A%2F%2Fold.example%2Fu&approve_followers=1', { origin: 'http://klonkt.test' }), koek: 'baas:eigen' },
      { path: '/account/actor/following.csv', koek: 'baas:eigen' },
      { path: '/admin', koek: 'modo:eigen' },
      { path: '/admin', koek: 'baas:eigen' },
      { path: '/admin/activity', koek: 'baas:eigen' },
      { path: '/admin/accounts', koek: 'baas:eigen' },
      { ...stuur('/admin/accounts/u3/review', 'status=approved', { origin: 'http://klonkt.test' }), koek: 'baas:eigen' },
      { ...stuur('/admin/users/u3/suspension', 'action=suspend', { origin: 'http://klonkt.test' }), koek: 'baas:eigen' },
      { ...stuur('/admin/users/u3/suspension', 'action=restore', { origin: 'http://klonkt.test' }), koek: 'baas:eigen' },
      { path: '/admin/reports?status=pending', koek: 'modo:eigen' },
      { ...stuur('/admin/reports/1/posts/n-leent', 'action=hide', { origin: 'http://klonkt.test' }), koek: 'modo:eigen' },
      { ...stuur('/admin/reports/1/review', 'seen=1', { origin: 'http://klonkt.test' }), koek: 'modo:eigen' },
      { path: '/admin/audit', koek: 'baas:eigen' },
      { path: '/admin/stats', koek: 'baas:eigen' },
      { path: '/admin/updates', koek: 'baas:eigen' },
      { path: '/admin/manual', koek: 'baas:eigen' },
      { path: '/admin/storage', koek: 'baas:eigen', lijf: false },
      { path: '/account/delete', koek: 'vier:eigen' },
      { ...stuur('/account/delete', 'password=geheim', { origin: 'http://klonkt.test' }), koek: 'vier:eigen' },
      { ...stuur('/account/delete', 'saved=1&moved=1&final=1&password=fout', { origin: 'http://klonkt.test' }), koek: 'vier:eigen' },
      { ...stuur('/account/delete', 'saved=1&moved=1&final=1&password=geheim', { origin: 'http://klonkt.test' }), koek: 'vier:eigen' },
      { path: '/account', koek: 'vier:eigen' },
      { path: '/account/download/posts', koek: 'vier:eigen', lijf: false, koppen: ['content-type', 'cache-control'] },
      { ...stuur('/account/delete/cancel', '', { origin: 'http://klonkt.test' }), koek: 'vier:eigen' },
      { ...stuur('/account/delete', 'saved=1&moved=1&final=1&password=geheim', { origin: 'http://klonkt.test' }), koek: 'vier:eigen' },
      { ...stuur('/account/delete/now', 'final=1', { origin: 'http://klonkt.test' }), koek: 'vier:eigen' },
    ],
  },
  {
    naam: 'Admin beheer, sites, users, instellingen, SEO, stats, paid en push',
    apart: true,
    tabellen: ['users', 'sites', 'site_members', 'app_settings', 'shows', 'push_subscriptions'],
    env: {
      PUBLIC_BASE_URL: 'http://klonkt.test',
      KLONKT_PREMIUM_ENABLED: 'off',
      PAID_SECRET: 'een-heel-lang-geheim-voor-cryptobox',
      VAPID_PUBLIC_KEY: 'BBK1yMvn1EwQUDudBzzdXl8NE4RQhAtoAe0coiQiPjx6FP9FO8g7gbt5LBWyuSYrFzZam1AeoICjoR8X1Qefu7s',
      VAPID_PRIVATE_KEY: 'GMI4eYxYW-taZlITG89-QbxVleJbd5J8vPRUaoAMu3E',
      VAPID_SUBJECT: 'mailto:admin@klonkt.test',
      KLONKT_GIT_DIR: '/nonexistent-klonkt-git',
    },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("UPDATE users SET pap_suspended_at = NULL WHERE id = 'u2'").run();
      db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u-zonder', 'zonder', 'zonder@t', ?, 'member')").run(WACHTWOORD);
      db.prepare("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u-weg', 'weg', 'weg@t', ?, 'member')").run(WACHTWOORD);
      db.prepare("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s-weg', 'weg-site', 'WegSite', 'u-weg', 0)").run();
      db.prepare("INSERT INTO shows (id, site_id, date, time, city, country, venue, ticket_url, notes) VALUES ('sh-1', 's1', '2026-12-25', '20:00', 'Utrecht', 'NL', 'Tivoli', 'https://t.example', 'Noot')").run();
      db.prepare("INSERT INTO subscribers (id, site_id, email, status, source, token) VALUES ('sub-1', 's1', 'fan@t', 'confirmed', 'newsletter', 'tok-nl-1')").run();
      db.prepare("INSERT INTO stat_daily (site_id, day, pageviews) VALUES ('s1', date('now', '-1 day'), 5)").run();
      db.prepare("INSERT INTO stat_visitor_day (site_id, day, visitor_hash) VALUES ('s1', date('now', '-1 day'), 'v1')").run();
      db.prepare("INSERT INTO stat_referrer (site_id, host, count) VALUES ('s1', 'ref.example', 2)").run();
    },
    cases: [
      { path: '/admin' },
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'god' },
      { ...stuur('/auth/login', 'username=u2&password=geheim'), bewaar: 'lid' },
      { ...stuur('/auth/login', 'username=zonder&password=geheim'), bewaar: 'zonder' },
      { path: '/admin', koek: 'zonder:eigen' },
      { path: '/admin', koek: 'lid:eigen' },
      { path: '/admin', koek: 'god:eigen' },
      { path: '/admin/handleiding', koek: 'god:eigen' },
      { path: '/admin/users', koek: 'lid:eigen' },
      { path: '/admin/users', koek: 'god:eigen' },
      { ...stuur('/admin/users/u1/role', 'role=member', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/users/u2/role', 'role=admin', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/users/u-weg/delete', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/sites', koek: 'god:eigen' },
      { path: '/admin/sites/new', koek: 'god:eigen' },
      { ...stuur('/admin/sites/create', 'slug=admin&title=Fout', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/sites/create', 'slug=tweede&title=Tweede%20Site&owner_id=u2', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/sites/tweede/edit', koek: 'god:eigen' },
      { ...stuur('/admin/sites/tweede/save', 'title=Bijgewerkt&palette=forest&accent=%2316a34a&feed_alt_view=timeline&is_public=1', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/sites/tweede/make-primary', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/sites/kid/make-primary', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/sites/tweede/delete', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/settings', koek: 'god:eigen' },
      { ...stuur('/admin/settings', 'hub_tagline=Nieuw&timezone=Europe%2FAmsterdam&default_lang=nl', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/settings/footer', 'footer_newsletter=1', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/settings/ap', 'mode=solo', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/settings/ap', 'mode=fedi', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/seo', koek: 'god:eigen' },
      { ...stuur('/admin/seo', 'robots_index=1&schema_type=Organization&title_template=X&mb_artist_id=123e4567-e89b-12d3-a456-426614174000&mb_artist_name=Band', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/seo/api/musicbrainz/terugweg?mbid=geen-uuid', koek: 'god:eigen' },
      { path: '/admin/stats?days=7', koek: 'god:eigen' },
      { ...stuur('/admin/stats/exclude-ip', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/updates', koek: 'god:eigen' },
      { path: '/admin/patreon/disconnect', koek: 'god:eigen' },
      { path: '/admin/paid', koek: 'god:eigen' },
      // Koppelen met een knop (shaer-bfa8): eerst client id en secret.
      { path: '/admin/paid/connect', koek: 'lid:eigen' },
      { path: '/admin/paid/connect', koek: 'god:eigen' },
      { path: '/admin/paid?fail=unconfigured', koek: 'god:eigen' },
      { ...stuur('/admin/paid', 'client_id=cid1&client_secret=supersecret&campaign_id=camp1&default_min_eur=4.50&patreon_url=https%3A%2F%2Fpatreon.com%2Fx', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      // De state is elke keer anders: alleen dat het naar Patreon gaat.
      { path: '/admin/paid/connect', koek: 'god:eigen', statusOnly: true },
      { path: '/admin/paid?connected=1&fail=no_campaign', koek: 'god:eigen' },
      { path: '/admin/paid?fail=onzin&fail=token', koek: 'god:eigen' },
      // Terug van Patreon: alleen de god die begon, en weigeren komt terug.
      { path: `/paid/callback?error=access_denied&state=${betaaldState({ purpose: 'owner', siteId: 's1', user: 'u1' })}`, koek: 'god:eigen' },
      { path: `/paid/callback?state=${betaaldState({ purpose: 'owner', siteId: 's1', user: 'u1' })}`, koek: 'god:eigen' },
      { path: `/paid/callback?code=x&state=${betaaldState({ purpose: 'owner', siteId: 's1', user: 'u1' })}`, koek: 'lid:eigen' },
      { path: `/paid/callback?code=x&state=${betaaldState({ purpose: 'owner', siteId: 's1', user: 'u1' })}` },
      { path: `/paid/callback?code=x&state=${betaaldState({ purpose: 'owner', siteId: 's-weg', user: 'u1' })}`, koek: 'god:eigen' },
      { path: '/admin/paid?saved=1', koek: 'god:eigen' },
      { ...stuur('/admin/paid/disconnect', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/epk', koek: 'god:eigen' },
      { ...stuur('/admin/epk', 'epk_bio=Bio&epk_contact=pers%40t.test&epk_tracks=t1', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/newsletter', koek: 'god:eigen' },
      { ...stuur('/admin/newsletter/send', 'subject=Hoi&body=Dag', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { path: '/admin/shows', koek: 'god:eigen' },
      { ...stuur('/admin/shows/toggle', 'enabled=1', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/shows/sh-1/delete', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/admin/shows', 'date=2026-12-30&city=Amsterdam&venue=Paradiso&ticket_url=https%3A%2F%2Ft.example', { origin: 'http://klonkt.test' }), koek: 'god:eigen', lijf: false },
      { path: '/push/vapid' },
      { path: '/admin/push', koek: 'god:eigen' },
      {
        method: 'POST',
        path: '/push/subscribe',
        headers: { 'content-type': 'application/json', origin: 'http://klonkt.test' },
        body: JSON.stringify({ subscription: { endpoint: 'https://push.example/ep1', keys: { p256dh: 'k1', auth: 'a1' } }, alerts: { follow: 0 }, uaLabel: 'Firefox' }),
        koek: 'god:eigen',
      },
      {
        method: 'POST',
        path: '/push/alerts',
        headers: { 'content-type': 'application/json', origin: 'http://klonkt.test' },
        body: JSON.stringify({ endpoint: 'https://push.example/ep1', alerts: { like: 1 } }),
        koek: 'god:eigen',
      },
      { path: '/admin/push', koek: 'god:eigen' },
      {
        method: 'POST',
        path: '/push/unsubscribe',
        headers: { 'content-type': 'application/json', origin: 'http://klonkt.test' },
        body: JSON.stringify({ endpoint: 'https://push.example/ep1' }),
        koek: 'god:eigen',
      },
    ],
  },
  {
    naam: 'Media, migrate, audio, playlists, listeners, paid en post-CRUD',
    apart: true,
    tabellen: ['posts', 'audio_tracks', 'playlists', 'playlist_tracks'],
    env: {
      PUBLIC_BASE_URL: 'http://klonkt.test',
      KLONKT_AUDIO: 'on',
      KLONKT_PREMIUM_ENABLED: 'off',
      PAID_SECRET: 'een-heel-lang-geheim-voor-cryptobox',
    },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("UPDATE users SET pap_suspended_at = NULL WHERE id = 'u2'").run();
      db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status, type, published_at) VALUES ('p-r4', 's1', 'r4-post', 'u1', 'R4 Post', '<p>tekst [[track:tr-r4]]</p>', 'published', 'post', '2026-01-01T00:00:00.000Z')").run();
      db.prepare("INSERT INTO audio_tracks (id, site_id, title, artist, album, media_id, fedi_open, position) VALUES ('tr-r4', 's1', 'R4 Track', 'Artiest', 'AlbumX', NULL, 0, 0)").run();
    },
    cases: [
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'god' },
      { ...stuur('/auth/login', 'username=u2&password=geheim'), bewaar: 'lid' },
      { path: '/admin/media', koek: 'lid:eigen' },
      { path: '/admin/media', koek: 'god:eigen' },
      { path: '/admin/media/videos', koek: 'god:eigen' },
      { path: '/admin/listeners', koek: 'god:eigen' },
      { path: '/admin/audio', koek: 'god:eigen' },
      { path: '/admin/audio/api/albums', koek: 'god:eigen' },
      { path: '/admin/audio/api/tr-r4', koek: 'god:eigen' },
      { path: '/admin/audio/cleanup', koek: 'god:eigen' },
      { path: '/admin/playlists', koek: 'god:eigen' },
      { path: '/admin/playlists/api/list', koek: 'god:eigen' },
      { path: '/admin/playlists/api/tracks', koek: 'god:eigen' },
      { path: '/admin/migrate', koek: 'god:eigen' },
      { path: '/audio/track/tr-r4/post' },
      { path: '/audio/track/bad$id/post' },
      { path: '/audio/stream/niet-bestaand.mp3' },
      { path: '/paid/link?post=r4-post' },
      { path: '/posts/new', koek: 'god:eigen' },
      { path: '/posts/r4-post/edit', koek: 'god:eigen' },
      { ...stuur('/posts/r4-post/delete', '', { origin: 'http://klonkt.test' }), koek: 'lid:eigen' },
      // Een foto die niet te lezen is wordt niet bewaard (shaer-5la3).
      { ...upload('/posts/upload-image', 'image', 'kapot.jpg', 'image/jpeg', 'geen foto'), koek: 'god:eigen' },
      { ...upload('/posts/upload-reply-media', 'media', 'film.mp4', 'video/mp4', 'geen film'), koek: 'god:eigen' },
      { ...upload('/admin/sites/upload-photo', 'photo', 'ik.png', 'image/png', 'geen png'), koek: 'god:eigen' },
      { ...upload('/admin/audio/api/tr-r4/cover', 'cover', 'hoes.webp', 'image/webp', 'RIFF'), koek: 'god:eigen' },
      { ...upload('/account/avatar', 'avatar', 'ik.jpg', 'image/jpeg', 'geen jpeg'), koek: 'god:eigen' },
      // Een eigen video in een post (shaer-3y5a.1). Alleen wat niets aanmaakt:
      // een nieuwe upload krijgt een willekeurig id.
      videoBegin('{"size":5}'),
      { ...videoBegin('{"size":0}'), koek: 'god:eigen' },
      { ...videoBegin('{"name":"x.mov"}'), koek: 'god:eigen' },
      { ...videoBegin('{"size":99999999999}'), koek: 'god:eigen' },
      { ...videoBegin('{"size":5}'), koek: 'lid:eigen' },
      { path: `/posts/video-upload/${GEEN_VIDEO}`, koek: 'god:eigen' },
      { path: `/posts/Video-Upload/${GEEN_VIDEO}/`, koek: 'god:eigen' },
      { method: 'PATCH', path: `/posts/video-upload/${GEEN_VIDEO}`, body: 'abc', headers: { 'content-type': 'application/offset+octet-stream', 'upload-offset': '0', origin: 'http://klonkt.test' }, koek: 'god:eigen' },
      { method: 'DELETE', path: `/posts/video-upload/${GEEN_VIDEO}`, headers: { origin: 'http://klonkt.test' }, koek: 'god:eigen' },
      { path: `/media/video/${GEEN_VIDEO}.mp4` },
      { path: `/media/video/${GEEN_VIDEO}.mp4.poster.jpg?e=1&s=x` },
      { path: `/media/VIDEO/${GEEN_VIDEO}.mp4/` },
      // Node zet in ontwikkeling de stack in de 400; alleen de status telt.
      { path: '/media/video/%zz.mp4', statusOnly: true },
      { path: '/media/video/kat.txt' },
      { method: 'POST', path: '/media/video/kat.mp4', headers: { origin: 'http://klonkt.test' } },
      { ...stuur('/admin/media/videos/delete', `file=${GEEN_VIDEO}.mp4`, { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
    ],
  },
  {
    naam: 'Fediverse redirects, blokkades, activiteitenlog en interacties (ronde 5a)',
    apart: true,
    tabellen: ['sites', 'ap_blocks', 'ap_my_reactions', 'ap_followers'],
    env: {
      PUBLIC_BASE_URL: 'http://klonkt.test',
      KLONKT_HUB_URL: 'http://127.0.0.1:9',
    },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("UPDATE users SET pap_suspended_at = NULL WHERE id = 'u2'").run();
      db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status, type, published_at) VALUES ('p-r5a', 's1', 'r5a-post', 'u1', 'R5a Post', '<p>hallo</p>', 'published', 'post', '2026-12-10T10:00:00.000Z')").run();
      db.prepare("INSERT INTO ap_blocks (slug, kind, target, label) VALUES ('kid', 'domain', 'blok.example', 'blok.example')").run();
      db.prepare("INSERT INTO ap_my_reactions (site_slug, target_uri, kind, created_at) VALUES ('kid', 'https://other.example/notes/9', 'boost', '2026-12-18 12:00:00')").run();
      db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, visibility, published) VALUES ('https://other.example/notes/9', 'kid', 'https://other.example/users/a', '@a@other.example', 'Alice', '<p>gedeeld</p>', 'https://other.example/notes/9', 'public', '2026-12-18T11:55:00.000Z')").run();
    },
    cases: [
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'god' },
      { ...stuur('/auth/login', 'username=u2&password=geheim'), bewaar: 'lid' },
      { path: '/fediverse', koek: 'lid:eigen' },
      { path: '/fediverse', koek: 'god:eigen' },
      { path: '/notifications', koek: 'god:eigen' },
      { path: '/following', koek: 'god:eigen' },
      { path: '/followers', koek: 'god:eigen' },
      { path: '/blocking', koek: 'god:eigen' },
      { path: '/boosts', koek: 'god:eigen' },
      { path: '/boosts?tab=boosts&q=gedeeld', koek: 'god:eigen' },
      { path: '/boosts?tab=blocks', koek: 'god:eigen' },
      { path: '/authorize_interaction', koek: 'god:eigen' },
      { path: '/authorize_interaction?sent=1&uri=https%3A%2F%2Fother.example%2Fnotes%2F9', koek: 'god:eigen' },
      { path: '/authorize_interaction?voted=1&uri=https%3A%2F%2Fother.example%2Fnotes%2F9', koek: 'god:eigen' },
      { path: '/authorize_interaction?reported=1&uri=https%3A%2F%2Fother.example%2Fnotes%2F9', koek: 'god:eigen' },
      { path: '/authorize_interaction?followed=1&uri=https%3A%2F%2Fother.example%2Fusers%2Fa', koek: 'god:eigen' },
      { ...stuur('/connect/approve-followers', 'on=1', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/connect/approve-followers', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
    ],
  },
  {
    naam: 'Connect en News tijdlijn (ronde 5b)',
    apart: true,
    tabellen: ['ap_following', 'ap_followers', 'ap_timeline'],
    env: {
      PUBLIC_BASE_URL: 'http://klonkt.test',
      KLONKT_HUB_URL: 'http://127.0.0.1:9',
    },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("UPDATE users SET pap_suspended_at = NULL WHERE id = 'u2'").run();
      db.prepare("INSERT INTO ap_following (slug, actor_uri, inbox, handle, name, auto_boost, status) VALUES ('kid', 'https://other.example/users/alice', 'http://127.0.0.1:9/inbox', '@alice@other.example', 'Alice', 0, 'accepted')").run();
      db.prepare("INSERT INTO ap_following (slug, actor_uri, inbox, handle, name, auto_boost, status, follow_id) VALUES ('kid', 'https://other.example/users/carol', 'http://127.0.0.1:9/inbox', '@carol@other.example', 'Carol', 0, 'pending', 'https://klonkt.test/f/1')").run();
      db.prepare("INSERT INTO ap_followers (slug, actor_uri, inbox, handle, name, last_delivery_at) VALUES ('kid', 'https://other.example/users/alice', 'http://127.0.0.1:9/inbox', '@alice@other.example', 'Alice', '2026-12-18 10:00:00')").run();
      db.prepare("INSERT INTO ap_followers (slug, actor_uri, inbox, handle, name, last_delivery_at, last_error_at) VALUES ('kid', 'https://other.example/users/bob', 'http://127.0.0.1:9/inbox', '@bob@other.example', 'Bob', '2026-12-17 10:00:00', '2026-12-18 09:00:00')").run();
      db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, media_json, embed_json, poll_json, visibility, published) VALUES ('https://other.example/notes/1', 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice', '<p>Hallo wereld <a href=\"https://www.youtube.com/watch?v=dQw4w9WgXcQ\">video</a></p>', 'https://other.example/notes/1', '[]', '{\"url\":\"https://www.youtube.com/watch?v=dQw4w9WgXcQ\",\"kind\":\"oembed\",\"provider\":\"YouTube\",\"title\":\"Demo video\",\"author\":{\"name\":\"Alice\",\"handle\":\"YouTube\",\"icon\":null},\"media\":[]}', NULL, 'public', '2026-12-18T11:55:00Z')").run();
      db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, media_json, poll_json, visibility, published) VALUES ('https://other.example/notes/poll', 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice', '<p>Wat kies je?</p>', 'https://other.example/notes/poll', '[]', '{\"multiple\":false,\"options\":[{\"name\":\"A\",\"count\":2},{\"name\":\"B\",\"count\":1}],\"closed\":false,\"voters\":3,\"voted\":null}', 'public', '2026-12-18T11:45:00Z')").run();
    },
    cases: [
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'god' },
      { ...stuur('/auth/login', 'username=u2&password=geheim'), bewaar: 'lid' },
      { path: '/connect', koek: 'lid:eigen' },
      { path: '/connect', koek: 'god:eigen' },
      { path: '/news', koek: 'lid:eigen' },
      { path: '/news', koek: 'god:eigen' },
      { path: '/news?append=1&offset=0', koek: 'god:eigen' },
      { path: '/news/following.csv', koek: 'god:eigen' },
      { path: '/news/media', koek: 'god:eigen' },
      { path: '/news/media?note=https%3A%2F%2Fother.example%2Fnotes%2F1&track=0', koek: 'god:eigen' },
      { ...stuur('/news/autoboost', 'actor_uri=https%3A%2F%2Fother.example%2Fusers%2Falice&auto_boost=1', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/news/autoboost', 'actor_uri=https%3A%2F%2Fother.example%2Fusers%2Falice', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/news/following/import', 'csv=&next=%2Fadmin%2Fmigrate', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
    ],
  },
  {
    naam: 'Berichten en desktopdashboard (ronde 5c)',
    apart: true,
    tabellen: ['app_settings', 'ap_thread_read_markers'],
    env: {
      PUBLIC_BASE_URL: 'http://klonkt.test',
      KLONKT_HUB_URL: 'http://127.0.0.1:9',
    },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("UPDATE users SET pap_suspended_at = NULL WHERE id = 'u2'").run();
      db.prepare("INSERT INTO posts (id, site_id, slug, author_id, title, content, status, type, published_at) VALUES ('p-r5c', 's1', 'r5c-post', 'u1', 'Welkom 5c', '<p>Hoi</p>', 'published', 'post', '2026-12-10T10:00:00.000Z')").run();
      db.prepare("INSERT INTO ap_following (slug, actor_uri, inbox, handle, name, auto_boost, status) VALUES ('kid', 'https://other.example/users/alice', 'http://127.0.0.1:9/inbox', '@alice@other.example', 'Alice', 0, 'accepted')").run();
      db.prepare("INSERT INTO ap_followers (slug, actor_uri, inbox, handle, name, last_delivery_at) VALUES ('kid', 'https://other.example/users/alice', 'http://127.0.0.1:9/inbox', '@alice@other.example', 'Alice', '2026-12-18 10:00:00')").run();
      db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, media_json, visibility, published) VALUES ('https://other.example/notes/r5c-1', 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice', '<p>Hallo dashboard</p>', 'https://other.example/notes/r5c-1', '[]', 'public', '2026-12-18T11:55:00Z')").run();
      // Een item met een speler: de liveHash telt de hele vondst mee (shaer-1lt4).
      db.prepare("INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, media_json, embed_json, visibility, published) VALUES ('https://other.example/notes/r5c-yt', 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice', '<p>Kijk <a href=\"https://www.youtube.com/watch?v=dQw4w9WgXcQ\">video</a></p>', 'https://other.example/notes/r5c-yt', '[]', '{\"url\":\"https://www.youtube.com/watch?v=dQw4w9WgXcQ\",\"kind\":\"oembed\",\"provider\":\"YouTube\",\"title\":\"Demo video\",\"media\":[{\"url\":\"https://i.ytimg.com/vi/dQw4w9WgXcQ/hq.jpg\"}]}', 'public', '2026-12-18T11:50:00Z')").run();
      db.prepare("INSERT INTO ap_interactions (id, post_id, kind, actor_uri, actor_handle, actor_name, object_uri, content, created_at) VALUES (501, 'p-r5c', 'reply', 'https://other.example/users/alice', '@alice@other.example', 'Alice', 'https://other.example/notes/r5c-r1', '<p>Leuke post!</p>', '2026-12-18 12:00:00')").run();
      db.prepare("INSERT INTO ap_mentions (id, slug, actor_uri, actor_handle, actor_name, object_uri, note_url, content, visibility, wave, created_at) VALUES (501, 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice', 'https://other.example/notes/r5c-m1', 'https://other.example/notes/r5c-m1', '<p>Hoi DM</p>', 'direct', 1, '2026-12-18 12:05:00')").run();
      // Node ververst bij het laden de namen van volgers zonder display_at;
      // Rust doet dat in parity niet (KLONKT_NO_BG). Vers, dan hoeft geen van
      // beide iets en tellen de revisies van de panelen hetzelfde.
      db.prepare("UPDATE ap_followers SET display_at = CURRENT_TIMESTAMP").run();
      db.prepare("UPDATE ap_following SET display_at = CURRENT_TIMESTAMP").run();
    },
    cases: [
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'god' },
      { ...stuur('/auth/login', 'username=u2&password=geheim'), bewaar: 'lid' },
      { path: '/messages', koek: 'lid:eigen' },
      { path: '/messages?append=1&offset=0', koek: 'god:eigen', headers: { 'hx-request': 'true' } },
      { path: '/messages', koek: 'god:eigen' },
      { path: '/news/preview/revisions', koek: 'god:eigen' },
      { path: '/news/preview/revisions?since=0', koek: 'god:eigen' },
      { path: '/news/preview/revisions?since=999999', koek: 'god:eigen' },
      { path: '/news/preview/revisions?since=-1', koek: 'god:eigen' },
      { path: '/news/preview/revisions?since=1.5', koek: 'god:eigen' },
      { path: '/news/preview/revisions?since=abc', koek: 'god:eigen' },
      { path: '/news/preview?hub=1&hubBefore=42', koek: 'god:eigen' },
      { path: '/news/preview', koek: 'god:eigen' },
      { path: '/news/preview', koek: 'god:eigen', headers: { 'hx-request': 'true', 'hx-target': 'fd-contacts' } },
      { path: '/news/preview', koek: 'god:eigen', headers: { 'hx-request': 'true', 'hx-target': 'reader-feed' } },
      { path: '/news/preview', koek: 'god:eigen', headers: { 'hx-request': 'true', 'hx-target': 'fd-message-pane' } },
      { ...stuur('/messages/read', '', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/messages/guardianship', 'answer=accept&offer=', { origin: 'http://klonkt.test' }), koek: 'god:eigen' },
      { ...stuur('/messages/quick-reply', 'to=not-a-url&text=hoi', { origin: 'http://klonkt.test', 'x-requested-with': 'fetch' }), koek: 'god:eigen' },
      { ...stuur('/messages/reply', 'message_type=reply&message_id=501&text=', { origin: 'http://klonkt.test', 'x-requested-with': 'fetch' }), koek: 'god:eigen' },
    ],
  },
  {
    naam: 'Klonkt Hub pagina en proxies (ronde 5d)',
    apart: true,
    tabellen: [],
    env: {
      PUBLIC_BASE_URL: 'http://klonkt.test',
      KLONKT_HUB_URL: 'http://127.0.0.1:9',
    },
    host: 'klonkt.test',
    base: 'http://klonkt.test',
    extra: (db) => {
      db.prepare("UPDATE users SET pap_suspended_at = NULL WHERE id = 'u2'").run();
    },
    cases: [
      { ...stuur('/auth/login', 'username=u1&password=geheim'), bewaar: 'god' },
      { ...stuur('/auth/login', 'username=u2&password=geheim'), bewaar: 'lid' },
      { path: '/hub', koek: 'lid:eigen' },
      { path: '/hub', koek: 'god:eigen' },
      { path: '/hub', koek: 'god:eigen', headers: { 'hx-request': 'true', 'hx-target': 'fd-hub-channels' } },
      { path: '/hub', koek: 'god:eigen', headers: { 'hx-request': 'true', 'hx-target': 'reader-feed' } },
      { path: '/hub/recent', koek: 'god:eigen' },
      { path: '/hub/audio', koek: 'god:eigen' },
      { path: '/hub/audio?post=https%3A%2F%2Fother.example%2Fp1&track=0', koek: 'god:eigen' },
      { ...stuur('/hub/played', JSON.stringify({ post: '', track: 0 }), { origin: 'http://klonkt.test', 'content-type': 'application/json' }), koek: 'god:eigen' },
      { ...stuur('/hub/played', JSON.stringify({ post: 'https://other.example/p1', track: 0 }), { origin: 'http://klonkt.test', 'content-type': 'application/json' }), koek: 'god:eigen' },
    ],
  },
];

// ── Servers ──────────────────────────────────────────────────────────

function vrijePoort() {
  return new Promise((resolve, reject) => {
    const s = net.createServer();
    s.once('error', reject);
    s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => resolve(port)); });
  });
}

function vraag(port, { method = 'GET', path: p, headers = {}, body }, wacht = 0) {
  return new Promise((resolve, reject) => {
    const h = body === undefined ? headers : { ...headers, 'content-length': Buffer.byteLength(body) };
    const req = http.request({ host: '127.0.0.1', port, method, path: p, headers: h, agent: false }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ method, status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks).toString('utf8') }));
    });
    // `wacht`: een server die na zoveel ms niets zei, blijft hangen.
    if (wacht) req.setTimeout(wacht, () => { req.destroy(); resolve({ method, status: 'geen antwoord', headers: {}, body: '' }); });
    req.on('error', (e) => (req.destroyed && wacht ? null : reject(e)));
    req.end(body);
  });
}

// De begintekens van de berichten die direct in een <ul class="msg-thread-msgs">
// staan (diepte 1), vanaf het einde van de openingstag. Een bericht kan zelf
// lijsten bevatten (een peiling); die tellen niet mee.
function lijstBerichten(html, vanaf) {
  const tag = /<(\/?)(li|ul)\b[^>]*>/g;
  tag.lastIndex = vanaf;
  const begin = [];
  let diepte = 0;
  for (let m; (m = tag.exec(html));) {
    if (m[1]) {
      if (diepte === 0) return { begin, einde: m.index };
      diepte--;
    } else {
      if (diepte === 0 && m[2] === 'li') begin.push(m.index);
      diepte++;
    }
  }
  throw new Error('lijst zonder einde');
}

/** Laat in beide bodies de inhoud weg van de berichtenlijsten die Rust als
 * ingeklapt stuurt (data-thread-folded, 45a479ea: zonder de gelezen
 * berichten). De lijst zelf en de rest van de pagina tellen gewoon mee. */
function zonderIngeklapt(node, rust) {
  const ids = [...rust.matchAll(/<ul class="msg-thread-msgs" id="([^"]+)"[^>]* data-thread-folded="[^"]*"[^>]*>/g)].map((m) => m[1]);
  const leeg = (html) => {
    for (const id of ids) {
      const open = new RegExp(`<ul class="msg-thread-msgs" id="${id.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}"[^>]*>`).exec(html);
      if (!open) continue;
      const van = open.index + open[0].length;
      html = html.slice(0, open.index) + `<ul class="msg-thread-msgs" id="${id}">` + html.slice(lijstBerichten(html, van).einde);
    }
    return html;
  };
  return { node: leeg(node), rust: leeg(rust) };
}

async function start(naam, cmd, args, env) {
  const port = await vrijePoort();
  const log = [];
  const child = spawn(cmd, args, { cwd: work, env: { ...env, PORT: String(port) }, stdio: ['ignore', 'pipe', 'pipe'] });
  child.stdout.on('data', (d) => log.push(d));
  child.stderr.on('data', (d) => log.push(d));
  let gestopt = null;
  child.once('exit', (code) => { gestopt = code; });
  const tot = Date.now() + 30_000;
  for (;;) {
    if (gestopt !== null) throw new Error(`${naam} stopte (${gestopt}):\n${Buffer.concat(log)}`);
    // Een pad buiten de rate limit, zodat de tellers van beide servers gelijk beginnen.
    try { await vraag(port, { path: '/parity-klaar', headers: { host: 'klonkt.test' } }); break; } catch { /* nog niet */ }
    if (Date.now() > tot) { child.kill(); throw new Error(`${naam} kwam niet op:\n${Buffer.concat(log)}`); }
    await new Promise((r) => setTimeout(r, 150));
  }
  return { port, stop: () => new Promise((r) => { child.once('exit', r); child.kill('SIGTERM'); }) };
}

// ── Vergelijken ──────────────────────────────────────────────────────

// Tijd en verbinding, niet het antwoord. RateLimit-Reset en Retry-After hangen
// aan de klok; die moeten er bij beide zijn, de waarde mag een seconde schelen.
const NEGEER = new Set(['date', 'connection', 'keep-alive', 'transfer-encoding']);
const KLOK = new Set(['ratelimit-reset', 'retry-after']);
// Een sessiecookie heeft per server een eigen sid en een vervaldatum van nu
// plus dertig dagen; de rest moet gelijk zijn (zie ook verlooptGelijk).
const koekVorm = (c) => c.replace(/^([^=]+)=s%3A[^;]*/, '$1=s%3A…').replace(/; Expires=[^;]+/, '; Expires=…');
const normaal = (name, v) => {
  if (name === 'content-security-policy') return String(v).replace(/'nonce-[^']+'/, "'nonce-…'");
  if (name === 'set-cookie') return [].concat(v).map(koekVorm).join('\n');
  return String(v);
};
const verloopt = (v) => [].concat(v || []).map((c) => Date.parse((c.match(/; Expires=([^;]+)/) || [])[1]));
function verlooptGelijk(x, y) {
  const [a, b] = [verloopt(x), verloopt(y)];
  return a.length === b.length && a.every((t, i) => Math.abs(t - b[i]) <= 5000);
}

/** Waar twee JSON-bodies verschillen, per pad, of null als het geen JSON is. */
function jsonVerschil(x, y) {
  let a, b;
  try { a = JSON.parse(x); b = JSON.parse(y); } catch { return null; }
  const uit = [];
  const kort = (v) => { const t = JSON.stringify(v); return t === undefined ? '(geen)' : t.length > 160 ? `${t.slice(0, 160)}…` : t; };
  const loop = (p, u, v) => {
    if (uit.length >= 8) return;
    if (u && v && typeof u === 'object' && typeof v === 'object' && Array.isArray(u) === Array.isArray(v)) {
      const ka = Object.keys(u), kb = Object.keys(v);
      if (!Array.isArray(u) && ka.join() !== kb.join() && ka.length === kb.length && ka.every((k) => k in v)) uit.push(`${p || '.'}: volgorde node ${ka.join(',')} rust ${kb.join(',')}`);
      for (const k of new Set([...ka, ...kb])) loop(`${p}/${k}`, u[k], v[k]);
    } else if (JSON.stringify(u) !== JSON.stringify(v)) uit.push(`${p}: node ${kort(u)}, rust ${kort(v)}`);
  };
  loop('', a, b);
  if (!uit.length) uit.push('zelfde waarden, andere bytes');
  return uit;
}

/** De nonce uit de CSP van een antwoord, of null. */
const nonceVan = (r) => (String(r.headers['content-security-policy'] || '').match(/'nonce-([^']+)'/) || [])[1] || null;

/** Een HTML-body zonder wat per verzoek nieuw is: de nonce (in elke
 * <script>) en het DOM-id van een albumblok, dat AudioEmbedService met
 * Math.random() maakt. Die ids worden `album-~1`, `album-~2` ... in de volgorde
 * waarin ze voor het eerst staan. */
function zonderNonce(r) {
  const n = nonceVan(r);
  let body = n && r.body.includes(n) ? r.body.split(n).join('…') : r.body;
  const ids = [...body.matchAll(/<div class="post-album" id="(album-[0-9a-z]{1,8})" data-pcms-album='/g)].map((m) => m[1]);
  [...new Set(ids)].forEach((id, k) => { body = body.split(`"${id}"`).join(`"album-~${k + 1}"`); });
  return body.replace(/(#follow-)\d+-[0-9a-f]{8}\b/g, '$1~');
}

/** Waar twee teksten verschillen, als regels: het eerste en het laatste
 * verschil, met twee regels eromheen. */
function regelVerschil(x, y) {
  const a = x.split('\n'), b = y.split('\n');
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
  let ea = a.length - 1, eb = b.length - 1;
  while (ea > i && eb > i && a[ea] === b[eb]) { ea--; eb--; }
  const stuk = (rs, van, tot) => rs.slice(Math.max(0, van - 2), Math.min(rs.length, tot + 3))
    .slice(0, 14).map((r, k) => `        ${String(Math.max(0, van - 2) + k + 1).padStart(4)} ${r.length > 220 ? `${r.slice(0, 220)}…` : r}`).join('\n');
  return `vanaf regel ${i + 1} (node tot ${ea + 1}, rust tot ${eb + 1}):\n      node\n${stuk(a, i, ea)}\n      rust\n${stuk(b, i, eb)}`;
}

function verschillen(a, b, statusOnly, koppen, zonderLijf = false) {
  const uit = [];
  if (a.status !== b.status) uit.push(`status: node ${a.status}, rust ${b.status}`);
  // Met een nonce in de body is ook de ETag per verzoek anders: dan telt
  // alleen dat hij er bij beide is. Een HEAD heeft geen body, maar de ETag
  // is die van de pagina, nonce en al.
  const metNonce = zonderNonce(a) !== a.body || zonderNonce(b) !== b.body
    || (a.method === 'HEAD' && /html/.test(a.headers['content-type'] || ''));
  if (statusOnly) return uit;
  const lijf = () => (zonderLijf ? [] : bodyVerschil(a, b));
  if (koppen) {
    for (const n of koppen) {
      const [x, y] = [a.headers[n], b.headers[n]];
      if ((x === undefined) !== (y === undefined) || (x !== undefined && normaal(n, x) !== normaal(n, y))) uit.push(`${n}: node ${x ?? '(geen)'}, rust ${y ?? '(geen)'}`);
    }
    return uit.concat(lijf());
  }
  const namen = new Set([...Object.keys(a.headers), ...Object.keys(b.headers)]);
  for (const n of [...namen].sort()) {
    if (NEGEER.has(n)) continue;
    const [x, y] = [a.headers[n], b.headers[n]];
    if (KLOK.has(n)) {
      if ((x === undefined) !== (y === undefined) || Math.abs(Number(x) - Number(y)) > 1) uit.push(`${n}: node ${x}, rust ${y}`);
      continue;
    }
    if (n === 'etag' && metNonce && x !== undefined && y !== undefined) continue;
    if (x === undefined || y === undefined || normaal(n, x) !== normaal(n, y)) uit.push(`${n}: node ${x ?? '(geen)'}, rust ${y ?? '(geen)'}`);
    else if (n === 'set-cookie' && !verlooptGelijk(x, y)) uit.push(`${n}: vervaldatum node ${x}, rust ${y}`);
  }
  return uit.concat(lijf());
}

/** Waar de bodies verschillen, zonder de nonce. */
function bodyVerschil(a, b) {
  const [bx, by] = [zonderNonce(a), zonderNonce(b)];
  if (bx === by) return [];
  const paden = jsonVerschil(bx, by);
  if (paden) return [`body (JSON):\n${paden.map((r) => `      ${r}`).join('\n')}`];
  if (/html/.test(a.headers['content-type'] || '') && /html/.test(b.headers['content-type'] || '')) return [`body (HTML), ${regelVerschil(bx, by)}`];
  return [`body:\n      node ${JSON.stringify(bx.slice(0, 600))}\n      rust ${JSON.stringify(by.slice(0, 600))}`];
}

// ── De database na de gevallen ───────────────────────────────────────

/** Een kopie van een database die een server open heeft: VACUUM INTO leest
 * één vaste stand, met wat nog in de WAL staat. */
function kopie(van, naar) {
  const db = new Database(van);
  db.prepare('VACUUM INTO ?').run(naar);
  db.close();
}

/** Elke rij van de tabellen, als JSON. */
function stand(file, tabellen) {
  const db = new Database(file);
  const uit = {};
  for (const t of tabellen) uit[t] = db.prepare(`SELECT * FROM ${t} ORDER BY rowid`).all().map((r) => JSON.stringify(r));
  db.close();
  return uit;
}

/** Wat er tussen twee standen veranderde: rijen erbij en rijen weg (een
 * gewijzigde rij is beide). */
function veranderd(voor, na) {
  const uit = {};
  for (const t of Object.keys(voor)) {
    const tel = new Map();
    for (const r of voor[t]) tel.set(r, (tel.get(r) || 0) + 1);
    const erbij = [];
    for (const r of na[t]) {
      if (tel.get(r)) tel.set(r, tel.get(r) - 1);
      else erbij.push(r);
    }
    uit[t] = { erbij, weg: [...tel].flatMap(([r, n]) => Array(n).fill(r)) };
  }
  return uit;
}

/** Wat per server verschilt zonder iets te zeggen: uuid's (genummerd in
 * volgorde van verschijnen, dus zet de tabel die ze maakt vooraan), bcrypt-
 * en sha256-hashes, sid's, tijden (als minuten vanaf nu), en `originalMaxAge`
 * op hele seconden: express-session rekent hem uit als `expires - now`, en
 * verliest zo soms een milliseconde. */
function gelijkgetrokken(diff, t0) {
  const ids = new Map();
  const id = (u) => {
    if (!ids.has(u)) ids.set(u, `<id${ids.size + 1}>`);
    return ids.get(u);
  };
  const tijd = (ms) => `<nu${Math.round((ms - t0) / 60000) || 0}m>`;
  const maak = (r) => r
    .replace(/[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}/g, id)
    .replace(/(\$2[aby]\$\d\d\$)[./A-Za-z0-9]{53}/g, '$1<hash>')
    .replace(/\b[0-9a-f]{64}\b/g, '<sha256>')
    .replace(/\b[0-9a-f]{48}\b/g, '<token>')
    .replace(/"sid":"[^"]+"/g, '"sid":"<sid>"')
    .replace(/(originalMaxAge\\?":)(\d+)/g, (_, k, n) => `${k}${Math.round(n / 1000)}s`)
    .replace(/\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?Z/g, (t) => tijd(Date.parse(t)))
    .replace(/\d{4}-\d\d-\d\d \d\d:\d\d:\d\d/g, (t) => tijd(Date.parse(`${t.replace(' ', 'T')}Z`)))
    .replace(/(#follow-)\d+-[0-9a-f]{8}\b/g, '$1<id>')
    .replace(/\b1[6-9]\d{11}\b/g, (t) => tijd(Number(t)));
  const uit = {};
  for (const [t, { erbij, weg }] of Object.entries(diff)) uit[t] = { erbij: erbij.map(maak).sort(), weg: weg.map(maak).sort() };
  return uit;
}

/** Wat Node en Rust in de database deden, naast elkaar. */
function databaseVerschil(node, rust, tabellen) {
  const uit = [];
  const tel = [];
  for (const t of tabellen) {
    for (const kant of ['erbij', 'weg']) {
      const [x, y] = [node[t][kant], rust[t][kant]];
      if (x.length) tel.push(`${t} ${kant === 'erbij' ? '+' : '-'}${x.length}`);
      if (JSON.stringify(x) === JSON.stringify(y)) continue;
      const rij = (rs) => (rs.length ? rs.map((r) => `\n          ${r}`).join('') : ' (niets)');
      uit.push(`${t}, ${kant}:\n        node${rij(x)}\n        rust${rij(y)}`);
    }
  }
  return { uit, tel };
}

const basisEnv = {
  // Rust leest een databasetijd zonder zone als UTC (bewust: zo schrijft
  // SQLite hem); Node las hem als lokale tijd. In UTC is dat hetzelfde, dus
  // daar vergelijken we de rest. Het verschil zelf staat in de Rust-toetsen.
  TZ: 'UTC',
  PATH: process.env.PATH,
  HOME: process.env.HOME,
  ...(process.env.NODE_OPTIONS ? { NODE_OPTIONS: process.env.NODE_OPTIONS } : {}),
  HOST: '127.0.0.1',
  SESSION_SECRET: 'p'.repeat(64),
  MEDIA_PATH: path.join(work, 'media'),
  AUDIO_PATH: path.join(work, 'audio'),
  RUST_LOG: 'warn',
  // De servers draaien in de tijdelijke map; de lay-outpakketten staan in de repo.
  THEMES_DIR: path.join(root, 'src/themes'),
  ASSETS_DIR: path.join(root, 'src/assets'),
};

let fouten = 0;
let getoetst = 0;
let bewust = 0;
try {
  for (const [i, p] of profielen.entries()) {
    if (process.env.PARITY_ALLEEN && !p.naam.includes(process.env.PARITY_ALLEEN)) continue;
    const db = path.join(work, `profiel-${i}.sqlite`);
    vul(db, p.base, p.extra, { leeg: p.leeg });
    const env = { ...basisEnv, DATABASE_PATH: db, ...p.env };
    const node = await start('node', process.execPath, [path.join(root, 'src/server.js')], env);
    // `apart`: Rust op een eigen kopie. Node schrijft bij het opstarten in de
    // database (backfills), dus de kopie komt van daarna.
    const dbRust = p.apart ? path.join(work, `profiel-${i}-rust.sqlite`) : db;
    if (p.apart) kopie(db, dbRust);
    if (p.apart && p.rust) {
      const d = new Database(dbRust);
      p.rust(d);
      d.close();
    }
    const rust = await start('rust', binary, [], { ...env, DATABASE_PATH: dbRust, KLONKT_NO_BG: '1' });
    const voor = p.apart && { node: stand(db, p.tabellen), rust: stand(dbRust, p.tabellen) };
    console.log(`\n${p.naam}${p.apart ? ' (elk een eigen database)' : ''}`);
    const koeken = {};
    const cassetteLengtes = new Map();
    const rustHtmlLengtes = new Map();
    const rustShellLengtes = new Set();
    // Wat een server in een body teruggaf (een token), per server.
    const vangsten = {};
    const vervang = (pad, wie) => pad.replace(/\{(\w+)\}/g, (_, n) => {
      if (!vangsten[n]?.[wie]) throw new Error(`${pad}: niets gevangen voor {${n}} bij ${wie}`);
      return vangsten[n][wie];
    });
    try {
      for (const c of p.cases) {
        const geval = typeof c === 'string' ? { path: c } : c;
        const headers = { host: p.host, ...(p.headers || {}), ...(geval.headers || {}) };
        let label = `${geval.method || 'GET'} ${geval.path}`;
        const verzoekVoor = (wie) => {
          const h = { ...headers };
          if (geval.koek) {
            const [naam, van] = geval.koek.split(':');
            // Een cookie die geen sessie is (verkeerd ondertekend): voor beide
            // gelijk. `eigen`: elke server zijn eigen (bij een eigen database).
            h.cookie = van === 'onzin' ? `${p.env.KLONKT_MODE === 'pap' ? 'pap' : 'pcms'}.sid=s%3Anep.handtekening` : koeken[naam]?.[van === 'eigen' ? wie : van];
            if (!h.cookie) throw new Error(`${label}: geen cookie ${geval.koek}`);
          }
          return { method: geval.method || 'GET', path: vervang(geval.path, wie), headers: h, body: geval.body };
        };
        if (geval.koek) label += ` [${geval.koek}]`;
        if (geval.body !== undefined) label += ` ${geval.body || '(leeg)'}`;
        const verzoek = { node: verzoekVoor('node'), rust: verzoekVoor('rust') };
        // `hangt`: een verzoek waar Node nooit op antwoordt.
        const wacht = geval.hangt ? 3000 : 0;
        let [a, b] = await Promise.all([vraag(node.port, verzoek.node, wacht), vraag(rust.port, verzoek.rust, wacht)]);
        if (geval.bewaar) {
          const eerste = (r) => [].concat(r.headers['set-cookie'] || [])[0]?.split(';')[0];
          koeken[geval.bewaar] = { node: eerste(a), rust: eerste(b) };
        }
        if (geval.haal) {
          const vang = (r) => (r.body.match(/\/auth\/reset\/([0-9a-f]{64})/) || [])[1];
          vangsten[geval.haal] = { node: vang(a), rust: vang(b) };
        }
        // Een gevangen token is per server anders (elk zijn eigen database):
        // in de body staat het als {naam}, zoals in het pad van een geval.
        for (const [n, v] of Object.entries(vangsten)) {
          const [x, y] = [a.body, b.body];
          if (v.node) a = { ...a, body: a.body.split(v.node).join(`{${n}}`) };
          if (v.rust) b = { ...b, body: b.body.split(v.rust).join(`{${n}}`) };
          if (a.body !== x || b.body !== y) for (const r of [a, b]) for (const k of ['content-length', 'etag']) delete r.headers[k];
        }
        // Node stuurt de opmaak van postkaart, zoeken, topnav en profielkop inline
        // mee; Rust laadt die één keer uit rust-design.css (zie ejs2jinja/partials).
        if (/html/.test(a.headers['content-type'] || '')) {
          const sleutel = JSON.stringify([verzoek.node.path, verzoek.node.headers]);
          const vast = a.body;
          let body = a.body;
          for (const { re } of nodeOpmaak) body = body.replace(re, '');
          a = { ...a, body };
          if (verzoek.node.method === 'GET') {
            cassetteLengtes.set(sleutel, Buffer.byteLength(vast) - Buffer.byteLength(a.body));
          }
          // HEAD bevat geen HTML. Gebruik het aantal verwijderde bytes
          // uit de voorafgaande GET van hetzelfde verzoek. Zonder zo'n GET
          // (een HEAD met andere koppen) mag Node precies een aantal vaste
          // opmaakblokken langer zijn, eventueel op de al gemeten Rust-shell na.
          const delta = cassetteLengtes.get(sleutel) ?? (verzoek.node.method === 'HEAD'
            ? opmaakVerschil(Number(a.headers['content-length']) - Number(b.headers['content-length']), rustShellLengtes)
            : undefined);
          if (verzoek.node.method === 'HEAD' && delta && a.headers['content-length'] !== undefined) {
            a.headers['content-length'] = String(Number(a.headers['content-length']) - delta);
            label += ' (≈ Node-opmaak)';
          }
          if (a.body !== vast) {
            label += ' (≈ Node-opmaak)';
            for (const r of [a, b]) for (const k of ['content-length', 'etag']) delete r.headers[k];
          }
        }
        // De rustweergave van gesprekken heeft eigen opmaak. Alleen dat
        // gemarkeerde stijlblok valt weg bij de HTML-vergelijking met Node.
        if (/html/.test(b.headers['content-type'] || '')) {
          const sleutel = JSON.stringify([verzoek.rust.path, verzoek.rust.headers]);
          // De lokale AV1-keuze, kaartopmaak, paginaovergang en de
          // navigatie-swap zonder settle-wachttijd horen alleen bij Rust.
          const zonderShell = b.body
            .replace(/<script(?: nonce="[^"]*")? defer src="\/assets\/js\/rust-video-av1\.js\?v=[^"]*"><\/script>\n/g, '')
            .replace(/^[ \t]*<link data-rust-design rel="stylesheet" href="\/assets\/css\/rust-design\.css\?v=[^"]*">\n/gm, '')
            .replace(/<script(?: nonce="[^"]*")? defer src="\/assets\/js\/rust-navigation\.js\?v=[^"]*"><\/script>/g, '')
            .replaceAll("{ target: '#pcms-main', swap: 'innerHTML settle:0ms' }", "{ target: '#pcms-main', swap: 'innerHTML' }");
          const html = zonderShell.replaceAll(
            '<div class="alert msg-guardian-offer" style="display:flex;align-items:center;gap:12px;flex-wrap:wrap;">',
            '<div class="alert" style="display:flex;align-items:center;gap:12px;flex-wrap:wrap;border-left:3px solid #ff6b35;">'
          );
          if (verzoek.rust.method === 'GET') {
            rustHtmlLengtes.set(sleutel, Buffer.byteLength(b.body) - Buffer.byteLength(html));
            const shellLengte = Buffer.byteLength(b.body) - Buffer.byteLength(zonderShell);
            if (shellLengte) rustShellLengtes.add(shellLengte);
          }
          // HEAD met ActivityPub Accept kan een HTML-shell geven waar GET
          // doorverwijst. Alleen de eerder gemeten shellverschillen tellen.
          const kopLengte = Number(b.headers['content-length']) - Number(a.headers['content-length']);
          const delta = rustHtmlLengtes.get(sleutel) || (rustShellLengtes.has(kopLengte) ? kopLengte : 0);
          if (verzoek.rust.method === 'HEAD' && delta && b.headers['content-length'] !== undefined) {
            b.headers['content-length'] = String(Number(b.headers['content-length']) - delta);
            label += ' (≈ Rust-shell)';
          }
          if (html !== b.body) {
            b = { ...b, body: html };
            label += ' (≈ Rust-shell)';
            for (const r of [a, b]) for (const k of ['content-length', 'etag']) delete r.headers[k];
          }
          // Alleen de Rust-dashboardpaginering heeft een lijst-id, kaart-id's
          // en synchronisatie tussen een filter en een laadactie.
          if (/^\/(?:news\/preview|hub)(?:\?|$)/.test(verzoek.rust.path)) {
            const voor = b.body;
            const na = voor
              .replace(/(<li class="tl-item") data-fd-note="[^"]*"/g, '$1')
              .replace('<ol id="fd-hub-feed-list" class="tl-feed">', '<ol class="tl-feed">')
              .replace(/(<nav class="fd-filters"[^>]* hx-swap="outerHTML") hx-sync="#reader-feed:replace"/g, '$1')
              .replace(/(<p class="fd-reset">[^<]*<a [^>]* hx-swap="outerHTML") hx-sync="#reader-feed:replace"/g, '$1');
            if (na !== voor) {
              b = { ...b, body: na };
              label += ' (≈ Rust-paginering)';
              for (const r of [a, b]) for (const k of ['content-length', 'etag']) delete r.headers[k];
            }
          }
          // Alleen Rust stuurt een ingeklapt gesprek zonder zijn gelezen
          // berichten (data-thread-folded). De chatopmaak, de emoji-knop, de
          // zwaaimelding en de ingekorte gesprekken heeft Node sinds 3e9f9093
          // en ddb7ae90 zelf.
          if (b.body.includes(' data-thread-folded="')) {
            const gelijk = zonderIngeklapt(a.body, b.body);
            a = { ...a, body: gelijk.node };
            b = { ...b, body: gelijk.rust };
            label += ' (≈ Rust-inklappen)';
            for (const r of [a, b]) for (const k of ['content-length', 'etag']) delete r.headers[k];
          }
        }
        if (geval.bewust) {
          // Een fout in Node die Rust wel repareert: niet vergelijken, wel tonen.
          bewust++;
          const zelfde = !verschillen(a, b, false).length;
          console.log(`  ≈ ${label} → node ${a.status}, rust ${b.status}: bewust anders, ${geval.bewust}${zelfde ? ' (MAAR GELIJK)' : ''}`);
          for (const r of (a.status === b.status && jsonVerschil(a.body, b.body)) || []) console.log(`      ${r}`);
          continue;
        }
        let uit = verschillen(a, b, geval.statusOnly, geval.koppen, geval.lijf === false);
        if (geval.conditional && !uit.length) {
          // Nog eens, met de ETag die elke server zelf gaf.
          [a, b] = await Promise.all([
            vraag(node.port, { ...verzoek.node, headers: { ...verzoek.node.headers, 'if-none-match': a.headers.etag } }),
            vraag(rust.port, { ...verzoek.rust, headers: { ...verzoek.rust.headers, 'if-none-match': b.headers.etag } }),
          ]);
          label += ' (If-None-Match)';
          uit = verschillen(a, b, false);
          if (a.status !== 304) uit.push(`verwacht 304, kreeg ${a.status}`);
        }
        if (geval.haal && !(vangsten[geval.haal].node && vangsten[geval.haal].rust)) {
          uit.push(`geen resetlink in de body: node ${!!vangsten[geval.haal].node}, rust ${!!vangsten[geval.haal].rust}`);
        }
        getoetst++;
        if (uit.length) {
          fouten++;
          console.log(`  ✗ ${label} → ${a.status}`);
          for (const r of uit) console.log(`      ${r}`);
        } else {
          console.log(`  ✓ ${label} → ${a.status}`);
        }
      }
      if (p.na) {
        // Wat buiten de antwoorden gebeurde (de mails), naast elkaar.
        const { uit, tel } = await p.na();
        getoetst++;
        if (uit.length) {
          fouten++;
          console.log('  ✗ na de gevallen');
          for (const u of uit) console.log(`      ${u}`);
        } else {
          console.log(`  ✓ na de gevallen (${tel} mails)`);
        }
      }
      if (p.apart) {
        // Wat beide servers in hun eigen database deden, moet hetzelfde zijn.
        const t0 = Date.now();
        const n = gelijkgetrokken(veranderd(voor.node, stand(db, p.tabellen)), t0);
        const r = gelijkgetrokken(veranderd(voor.rust, stand(dbRust, p.tabellen)), t0);
        const { uit, tel } = databaseVerschil(n, r, p.tabellen);
        getoetst++;
        if (uit.length) {
          fouten++;
          console.log('  ✗ de database na de gevallen');
          for (const u of uit) console.log(`      ${u}`);
        } else {
          console.log(`  ✓ de database na de gevallen (${tel.join(', ') || 'onveranderd'})`);
        }
      }
    } finally {
      await Promise.all([node.stop(), rust.stop()]);
    }
  }
} finally {
  if (process.env.PARITY_KEEP !== '1') fs.rmSync(work, { recursive: true, force: true });
  else console.log(`\n(databases staan in ${work})`);
}

console.log(`\n${getoetst - fouten}/${getoetst} gelijk${fouten ? `, ${fouten} verschillend` : ''}${bewust ? `; ${bewust} bewust anders` : ''}`);
process.exit(fouten ? 1 : 0);
