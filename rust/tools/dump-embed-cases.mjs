#!/usr/bin/env node
// Schrijf wat src/services/AudioEmbedService.js (en paidTeaser en
// renderPostBodyHtml) van een vaste verzameling invoer maakt naar
// rust/tests/fixtures/embed-cases.json. rust/tests/embed.rs legt Rust ernaast,
// record voor record, byte voor byte.
//
// Draaien vanuit de wortel van de repo (daar staan src/ en node_modules):
//   node rust/tools/dump-embed-cases.mjs
//
// Het uitvoerbestand komt naast dit script, in ../tests/fixtures.
//
// Elk record is { fn, args, out }. Een opzoeker die Node als functie meekrijgt
// staat in args als een vast object: id of naam -> wat hij teruggeeft. Het
// albumblok krijgt in Node een id uit Math.random(); dat wordt hier vastgezet,
// en de id's die zo ontstaan staan in het record als `domIds`.
//
// renderPostBodyHtml draait op een echte database in het geheugen. De rijen
// staan als `seed` in het bestand, zodat de Rust-toets precies dezelfde rijen
// invoegt.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = process.cwd();
if (!fs.existsSync(path.join(root, 'src/services/AudioEmbedService.js'))) {
  console.error('Draai dit vanuit de wortel van de repo (waar src/ staat).');
  process.exit(1);
}
const uit = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../tests/fixtures/embed-cases.json');

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';
const dbMod = await import(path.join(root, 'src/config/database.js'));
const db = dbMod.default;
dbMod.initializeDatabase();

const AES = (await import(path.join(root, 'src/services/AudioEmbedService.js'))).default;
const { paidTeaser } = await import(path.join(root, 'src/services/PostAccessService.js'));
const { renderPostBodyHtml } = await import(path.join(root, 'src/routes/posts.js'));

// Math.random vast: een eenvoudige reeks, en elke id die het albumblok ervan
// maakt wordt bijgehouden.
let seedRand = 7;
let domIds = [];
Math.random = () => {
  seedRand = (seedRand * 48271) % 2147483647;
  const v = seedRand / 2147483647;
  domIds.push('album-' + v.toString(36).slice(2, 10));
  return v;
};

const cases = [];
function rec(fn, args, out, extra = {}) {
  cases.push({ fn, args, ...extra, out: out === undefined ? null : out });
}
const lookup = (map) => (k) => (Object.prototype.hasOwnProperty.call(map, k) ? map[k] : undefined);

// ─── detectProvider / generateIframe ─────────────────────────────────
const L = 'PLx0sYbCqOb8TBPRdmBHs5Iftvv9TPboYG';
const urls = [
  'https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC',
  'https://open.spotify.com/album/1DFixLWuPkv3KT3TnV35m3?si=abc',
  'https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M',
  'https://open.spotify.com/episode/512ojhOuo1ktJprKbVcKyQ',
  'https://open.spotify.com/show/abc123',
  'HTTPS://OPEN.SPOTIFY.COM/TRACK/AbC',
  'https://open.spotify.com/intl-nl/track/xyz',
  'https://x.example/album/zzz?u=open.spotify.com/track/abc',
  '  https://open.spotify.com/track/abc \n',
  'https://open.spotify.com/track/ab\u212Acd',
  'https://open.spotify.com/track/"onmouseover="x',
  'https://artist.bandcamp.com/track/song',
  'https://artist.bandcamp.com/album/record?from=x&y=1',
  'https://bandcamp.com/artist',
  'https://soundcloud.com/artist/track',
  'https://on.soundcloud.com/x',
  'http://m.soundcloud.com/a/b?x=1&amp;y=2',
  'HTTPS://SOUNDCLOUD.COM/X',
  'http\u017F://soundcloud.com/x',
  'https://music.apple.com/nl/album/some-album/1234567890',
  'https://music.apple.com/us/playlist/the-mixtape/pl.u-LdbqzVvI3go5g',
  'https://music.apple.com/gb/song/name/123?i=4',
  'https://MUSIC.APPLE.COM/NL/SONG/Naam/99',
  'https://music.apple.com/nl/artist/x/1',
  'https://music.apple.com/nl/album/x',
  'https://music.apple.com/nl/album/caf\u00e9-\u2615/77',
  'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
  'https://youtu.be/dQw4w9WgXcQ',
  'https://youtu.be/dQw4w9WgXcQ?t=42',
  'https://www.youtube.com/shorts/abcdefghijk',
  'https://www.youtube.com/live/abcdefghijk?feature=share',
  'https://www.youtube.com/embed/dQw4w9WgXcQ',
  'https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ',
  `https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=${L}`,
  `https://www.youtube.com/watch?v=dQw4w9WgXcQ&amp;list=${L}`,
  `https://www.youtube.com/watch?list=${L}&v=dQw4w9WgXcQ`,
  `https://www.youtube.com/playlist?list=${L}`,
  'https://www.youtube.com/embed/videoseries?list=PL1234567890',
  'https://www.youtube.com/embed/videoseries?list=PL1234567890&v=dQw4w9WgXcQ',
  'https://www.youtube.com/watch?v=dQw4w9WgXcQx',
  'https://youtu.be/xx?v=dQw4w9WgXcQ',
  'https://www.youtube.com/watch?feature=x&amp;v=dQw4w9WgXcQ',
  'https://www.youtube.com/watch?v=short',
  'https://m.youtube.com/watch?v=dQw4w9WgXcQ',
  'https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=' + 'L'.repeat(70),
  'https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=short',
  'https://youtu.be/dQw4w9WgXcQ\u00e9',
  'https://YOUTU.BE/dQw4w9WgXcQ',
  'https://www.youtube.com/watch?v=dQw4w9WgXcQ"><script>',
  'https://vimeo.com/123456789',
  'https://vimeo.com/video/42',
  'https://player2.vimeo.com/video/55',
  'https://vimeo.com/channels/staffpicks/123',
  'https://www.youtube.com/watch?v=dQw4w9WgXcQ&v=abcdefghijk',
  'https://www.youtube.com/watch?v=dQw4w9WgXcQx&v=abcdefghijk',
  'https://youtu.be/dQw4w9WgXcQ-',
  'https://www.youtube.com/watch?x=1&vimeo.com/5',
  'https://www.youtube.com/watch?V=dQw4w9WgXcQ&LIST=PLx0sYbCqOb8TBPRdmBHs5I',
  'https://www.youtube.com/embed/VideoSeries?list=PL1234567890',
  'https://example.com/x',
  'ftp://soundcloud.com/x',
  'javascript:alert(1)//youtu.be/dQw4w9WgXcQ',
  '',
  'not a url',
  'https://',
];
for (const u of urls) {
  const d = AES.detectProvider(u);
  rec('detectProvider', [u], d);
  if (d) rec('generateIframe', [u], AES.generateIframe(d.provider, d));
}

// ─── detectMediaFile / mediaFileEmbed ────────────────────────────────
const media = [
  'https://cdn.example/clip.webm',
  'https://x.example/song.MP3?dl=1',
  'https://x.example/a.flac#t=1',
  'https://x.example/a.txt',
  'https://x.example/',
  'https://x.example',
  'https://x.example/a.mp4/',
  'http://x.example/dir.mp3/file',
  'https://x.example/%C3%A9.ogg',
  'https://x.example/\u00e9t\u00e9.m4a',
  'https://x.example/a b.mp3',
  'https://[::1]/a.mp3',
  'https://exa mple.com/a.mp3',
  'ftp://x.example/a.mp3',
  'https://x.example/a.mp3"onerror="x',
  'https://x.example/A.OPUS',
  'https://x.example/v.mov', 'https://x.example/v.m4v', 'https://x.example/v.ogv',
  'https://x.example/a.oga', 'https://x.example/a.wav', 'https://x.example/a.aac', 'https://x.example/a.ogg',
  'https://x.example/a/../b.mp3',
  'https://x.example\\a.mp3',
  'https://x.example:99999/a.mp3',
  'https://user:pw@x.example/a.webm',
  'https://x.example/a%2Emp3',
  'HTTP://X.EXAMPLE/A.MP4',
  ' https://x.example/a.mp3',
  'https://x.example/a.mp3 ',
  '',
];
for (const u of media) {
  rec('detectMediaFile', [u], AES.detectMediaFile(u));
  rec('mediaFileEmbed', [u], AES.mediaFileEmbed(u));
}

// ─── de losse iframes en de placeholder ──────────────────────────────
for (const c of [{ type: 'track', id: 'abc' }, { type: 'album', id: 'x"y' }]) rec('spotifyIframe', [c], AES.spotifyIframe(c));
for (const u of ['https://artist.bandcamp.com/album/x?a=b c&d=\u00e9', 'https://bandcamp.com/track/y']) {
  rec('bandcampIframe', [{ url: u }], AES.bandcampIframe({ url: u }));
  rec('soundcloudIframe', [{ url: u }], AES.soundcloudIframe({ url: u }));
}
rec('soundcloudIframe', [{ url: "https://soundcloud.com/a/b?x=1&y=*-._~!'() " }], AES.soundcloudIframe({ url: "https://soundcloud.com/a/b?x=1&y=*-._~!'() " }));
for (const u of [
  'https://music.apple.com/nl/album/some-album/1234567890',
  'https://music.apple.com/us/playlist/the-mixtape/pl.u-LdbqzVvI3go5g',
  'https://music.apple.com/gb/SONG/name/123',
  'https://music.apple.com/nl/album/x',
  'https://music.apple.com/nl/album/a?b/1',
  'https://x.example/?music.apple.com/de/playlist/p/pl.abc_DEF-1#frag',
  'https://music.apple.com/de/playlist/p/PL.abc',
  'https://music.apple.com/de/album/\u00e9\u00e9/12x',
]) rec('applemusicIframe', [{ url: u }], AES.applemusicIframe({ url: u }));
for (const c of [
  { id: 'dQw4w9WgXcQ' },
  { id: 'dQw4w9WgXcQ', ref: `dQw4w9WgXcQ?list=${L}` },
  { ref: `list:${L}` },
  { ref: 'a?list=b?list=c' },
  { id: '', ref: '' },
  {},
  { ref: 'x y/\u00e9' },
]) rec('youtubeIframe', [c], AES.youtubeIframe(c));
for (const id of ['123', '9"']) rec('vimeoIframe', [{ id }], AES.vimeoIframe({ id }));
for (const a of [
  ['youtube', 'dQw4w9WgXcQ', 'video', 'https://youtu.be/dQw4w9WgXcQ'],
  ['soundcloud', 'https://soundcloud.com/a?b=1&c=2', '', 'https://soundcloud.com/a?b=1&c=2'],
  ['x"<y>', "r'", 'track', 'u&'],
]) rec('embedPlaceholder', a, AES.embedPlaceholder(...a));

// ─── autoembed ───────────────────────────────────────────────────────
const auto = [
  '<p>https://youtu.be/dQw4w9WgXcQ</p>',
  '<p><a href="https://open.spotify.com/track/abc">https://open.spotify.com/track/abc</a></p>',
  '<p>  https://soundcloud.com/a/b \n</p>',
  '<p>see https://youtu.be/dQw4w9WgXcQ here</p>',
  '<p><a href="https://youtu.be/dQw4w9WgXcQ">watch this</a></p>',
  '<p><a href="https://vimeo.com/1" rel="nofollow noopener" target="_blank">https://vimeo.com/1</a></p>',
  '<P><A HREF="https://youtu.be/dQw4w9WgXcQ">x</A></P>',
  '<p>https://example.com/page</p>',
  '<p>https://cdn.example/clip.webm</p>',
  '<p>https://cdn.example/song.mp3</p>',
  '<p>https://music.apple.com/nl/album/x</p>',
  '<p>https://music.apple.com/nl/album/naam/123</p>',
  '<p>https://artist.bandcamp.com/album/plaat</p>',
  '<p>https://open.spotify.com/episode/xyz</p>',
  `<p>https://www.youtube.com/playlist?list=${L}</p>`,
  `<p><a href="https://www.youtube.com/watch?v=dQw4w9WgXcQ&amp;list=${L}">x</a></p>`,
  'intro\n<p>https://youtu.be/dQw4w9WgXcQ</p>\n<p>mid</p>\n<p>https://vimeo.com/77</p> outro',
  '<p><a href="https://youtu.be/dQw4w9WgXcQ"><b>x</b></a></p>',
  '<p>\u00a0https://youtu.be/dQw4w9WgXcQ\u3000</p>',
  '<p>\ufeffhttps://youtu.be/dQw4w9WgXcQ</p>',
  '<p>\u0085https://youtu.be/dQw4w9WgXcQ</p>',
  '<p><a data-x="1"href="https://youtu.be/dQw4w9WgXcQ">y</a></p>',
  '<p><a title=" href="x" href="https://youtu.be/dQw4w9WgXcQ">y</a></p>',
  '<p><a\thref="https://youtu.be/dQw4w9WgXcQ">y</a></p>',
  '<p><abbr href="https://youtu.be/dQw4w9WgXcQ">y</abbr></p>',
  '<p><a href="https://youtu.be/dQw4w9WgXcQ">a</a></p><p>https://vimeo.com/2</p>',
  '<p>https://youtu.be/dQw4w9WgXcQ&quot;onload=&quot;x</p>',
  "<p>https://open.spotify.com/track/abc'x</p>",
  '<p>javascript:alert(1)//youtu.be/dQw4w9WgXcQ</p>',
  '<p><a href="javascript:alert(1)//youtu.be/dQw4w9WgXcQ">x</a></p>',
  '<p>https://soundcloud.com/a/b?x=1&amp;y=2</p>',
  '<p>https://youtu.be/dQw4w9WgXcQ?t=\u00e9</p>',
  '<p>http\u017F://soundcloud.com/x</p>',
  '<p><p>https://youtu.be/dQw4w9WgXcQ</p></p>',
  '<p>https://youtu.be/dQw4w9WgXcQ</p ><p>https://youtu.be/dQw4w9WgXcQ</P>',
  '<p class="x">https://youtu.be/dQw4w9WgXcQ</p>',
  '<p><a href="https://x.example/a b.mp3">x</a></p>',
  '<p><a href=" https://youtu.be/dQw4w9WgXcQ ">x</a></p>',
  '',
  'geen alinea https://youtu.be/dQw4w9WgXcQ',
  '<p><a href="x" href="https://youtu.be/dQw4w9WgXcQ>z<i">y</a></p>',
  '<p><a\u00e9 href="https://youtu.be/dQw4w9WgXcQ">x</a></p>',
  '<p><a href="https://youtu.be/dQw4w9WgXcQ">$& $1 $$</a></p>',
  '<p>https://cdn.example/a.mp3?x=1&amp;y=$&</p>',
];
for (const h of auto) rec('autoembed', [h], AES.autoembed(h));

// ─── [[embed:…]] ─────────────────────────────────────────────────────
const emb = [
  '[[embed:https://youtu.be/dQw4w9WgXcQ]]',
  '[[EMBED: https://open.spotify.com/album/abc ]]',
  `[[embed:https://www.youtube.com/watch?v=dQw4w9WgXcQ&amp;list=${L}]]`,
  '[[embed:https://example.com]]',
  '[[embed:javascript:alert(1)//youtu.be/dQw4w9WgXcQ]]',
  '[[embed:https://music.apple.com/nl/album/x]]',
  '[[embed:https://music.apple.com/us/playlist/the-mixtape/pl.u-LdbqzVvI3go5g]]',
  '[[embed:https://cdn.example/a.mp3]]',
  '[[embed:https://cdn.example/b.MP4?x=1]]',
  'tekst [[embed:https://vimeo.com/5]] meer [[embed:x]y]] en [[embed:https://soundcloud.com/a]]',
  '[[embed:]]',
  '[[embed:https://bandcamp.com/album/x?a=b c]]',
  '[[embed:https://soundcloud.com/a?x=&amp;amp;y]]',
  '[[embed:\u00a0https://youtu.be/dQw4w9WgXcQ\ufeff]]',
  '[[embed:https://youtu.be/dQw4w9WgXcQ]][[embed:https://youtu.be/dQw4w9WgXcQ]]',
  '[[embed:[[embed:https://youtu.be/dQw4w9WgXcQ]]]]',
  '[[embed:https://cdn.example/a.mp3?x=1&amp;y=2]]',
  '[[embed:https://soundcloud.com/$&]]',
  '',
];
for (const h of emb) rec('embedMediaShortcodes', [h], AES.embedMediaShortcodes(h));

// ─── [[link:…]] ──────────────────────────────────────────────────────
const links = [
  '[[link:https://open.spotify.com/artist/x]]',
  '[[link:https://artist.bandcamp.com|Koop op Bandcamp]]',
  '[[link: https://tidal.com/browse/track/1 | Luister op Tidal ]]',
  '[[link:https://www.deezer.com/x]]',
  '[[link:https://www.mixcloud.com/x/]]',
  '[[link:https://soundcloud.com/x]]',
  '[[link:https://example.com/<x>]]',
  '[[link:ftp://x]]',
  '[[link:https://music.youtube.com/watch?v=x]]',
  '[[link:https://youtu.be/x]]',
  '[[link:https://vimeo.com/1|\u00e9 \u2713]]',
  '[[link:https://itunes.apple.com/x]]',
  '[[link:https://music.apple.com/x]]',
  '[[link:https://spotify.com/x]]',
  '[[link:https://www.spotify.com/x]]',
  '[[link:https://b\u00fccher.example/]]',
  '[[link:https://exa mple.com]]',
  '[[link:https://a.example|]]',
  '[[link:https://a.example|Label "quoted" & <b>]]',
  '[[link:https://a.example|   ]]',
  '[[link:HTTPS://SoundCloud.COM/x]]',
  'voor [[link:https://a.example]] na [[link:https://b.example|B]]',
  '[[link:https://a.example|$& $1 $$]]',
  '[[link:https://a.example|a|b]]',
  '',
];
for (const h of links) rec('embedExternalLinkShortcodes', [h], AES.embedExternalLinkShortcodes(h));

// ─── [[track:…]] ─────────────────────────────────────────────────────
const tracks = {
  t1: {
    id: 't1', title: 'Song <One>', artist: 'Art & "Co"', url: '/audio/stream/a%20b.mp3', cover: '/media/c.jpg',
    credit: '\u00a9 Me', license: 'CC BY', link_spotify: 'https://open.spotify.com/track/x',
    link_youtube: 'https://youtu.be/dQw4w9WgXcQ', link_soundcloud: '',
  },
  t2: {
    id: 't2', title: 'Alleen link', artist: 'Band', url: '', cover: "/media/it's.jpg", credit: '', license: 'CC0',
    link_spotify: '', link_youtube: 'https://youtu.be/dQw4w9WgXcQ?a=1&b=2', link_soundcloud: 'https://soundcloud.com/a/b',
  },
  t3: { id: 't3', title: 'Zonder hoes', artist: '', url: '' },
  t4: { id: 't4', title: '', artist: null, url: '/audio/stream/x.mp3', cover: null, credit: null, license: null },
  t5: { id: 't5', title: "Caf\u00e9 \u2615 ' quote\n</script>\u2028", artist: 'X', url: "/audio/stream/it's.mp3", cover: '', credit: 'A', license: '' },
  t6: null,
  t7: { url: '/audio/stream/y.mp3', title: 'Geen id', link_spotify: 'https://open.spotify.com/track/"x' },
  t8: { id: 't8', title: 0, artist: false, cover: 0, credit: null, license: '', url: '/audio/stream/z.mp3' },
  t9: 'alleen tekst',
  t10: 5,
};
const trackHtml = [
  '[[track:t1]]',
  '<p>[[track:t2]]</p>\n[[track:t3]] [[track:t4]][[track:t5]] [[track:t6]] [[track:nope]] [[track:bad id]] [[TRACK:t1]] [[track:t7]] [[track:t8]] [[track:t9]] [[track:t10]]',
  '',
  'geen shortcodes',
];
for (const h of trackHtml) rec('embedTrackShortcodes', [h, tracks], AES.embedTrackShortcodes(h, lookup(tracks)));

// ─── [[album:…]] ─────────────────────────────────────────────────────
const albums = {
  'Mijn Album': {
    title: 'Mijn Album', artist: 'Band', cover: '/media/a.jpg',
    tracks: [
      { id: 'a1', url: '/audio/stream/1.mp3', title: 'Een', artist: 'Band', cover: '', link_spotify: '', link_youtube: '', link_soundcloud: '' },
      { id: 'a2', url: '', title: 'Twee (link)', artist: 'Gast', link_spotify: 'https://open.spotify.com/track/2' },
      { url: '/audio/stream/3.mp3', title: '', artist: '' },
      { id: 'a4', url: '', title: '', artist: 'Band' },
      { id: 'a5', url: "/audio/stream/<it's>&.mp3", title: 'Vijf & "zes"', artist: 'Gast <b>' },
    ],
  },
  Leeg: { title: 'Leeg', tracks: [] },
  'Een track': { title: '', artist: '', cover: '', tracks: [{ id: 5, url: '/x', title: 'Solo', duration: 3 }] },
  Nul: null,
  'Geen tracks': { title: 'Geen tracks' },
  'R&B <live>': { title: '', artist: 'Caf\u00e9', cover: '/media/"c".jpg', tracks: [{ url: '', title: 'Alleen link' }] },
  Raar: { title: 'Raar', artist: 'A', tracks: ['s', { id: 0, title: null, url: '/r.mp3', 10: 'x', b: 1 }, { id: 'r3', url: '/r3.mp3', artist: 'A' }] },
};
const albumHtml = [
  '[[album:Mijn Album]]',
  '[[album: Een track ]]\n[[album:Leeg]][[album:Nul]][[album:Onbekend]][[album:Geen tracks]] [[album:R&B <live>]] [[ALBUM:Mijn Album]] [[album:Raar]]',
  '',
];
for (const h of albumHtml) {
  domIds = [];
  const out = AES.embedAlbumShortcodes(h, lookup(albums));
  rec('embedAlbumShortcodes', [h, albums], out, { domIds });
}

// ─── [[playlist:…]] en het bandje ────────────────────────────────────
const playlists = {
  'mijn-lijst': {
    id: 'mijn-lijst', title: 'Mijn <lijst>', artist: 'Band', year: 2024, cover: '', kind: 'playlist',
    tracks: [
      { id: 'p1', title: 'Een', artist: 'Band', cover: '/media/1.jpg', duration: 245, url: '/audio/stream/1.mp3?v=2', link_spotify: 'https://open.spotify.com/track/1', link_youtube: '', link_soundcloud: '' },
      { id: 'p2', title: 'Twee', artist: 'Gast', cover: '', duration: 0, url: '', link_spotify: '', link_youtube: 'https://youtu.be/dQw4w9WgXcQ', link_soundcloud: '' },
      { id: 'p3', title: '', artist: '', cover: "/media/it's.jpg", duration: 61.5, url: '/audio/stream/3.mp3' },
    ],
  },
  'album-x': {
    id: 'album-x', title: 'Plaat', artist: '', year: 0, cover: '/media/plaat.jpg', kind: 'album',
    tracks: [
      { id: 'x1', title: 'Lang', artist: 'Iemand', cover: '', duration: 3599, url: '/audio/stream/l.mp3' },
      { id: 'x2', title: 'Kort', artist: '', cover: '', duration: 9, url: '/audio/stream/k.mp3' },
    ],
  },
  tape: {
    id: 'tape', title: 'Zomer \u2600', artist: 'DJ "X"', year: '1999', cover: '/media/tape.jpg', kind: 'mixtape',
    tracks: [
      { id: 'm1', title: 'Kant A', artist: 'DJ "X"', cover: '/media/tape.jpg', duration: 125, url: '/audio/stream/a.mp3' },
      { id: 'm2', title: 'Link', artist: 'Ander', cover: '', duration: 0, url: '' },
      { id: 'm3', title: 'Kant B', artist: '', cover: '', duration: 59.5, url: '/audio/stream/b.mp3' },
    ],
  },
  'tape-kaal': {
    id: 'tape-kaal', title: '', artist: '', year: 0, cover: '', kind: 'mixtape',
    tracks: [{ id: 'k1', title: '', duration: 0, url: '/audio/stream/k.mp3' }],
  },
  'tape-tekst': {
    id: 'tape-tekst', title: 'Tekstduur', artist: 'A', year: 0, cover: '', kind: 'mixtape',
    tracks: [
      { id: 's1', title: 'Een', duration: '120', url: '/audio/stream/s1.mp3' },
      { id: 's2', title: 'Twee', duration: 30, url: '/audio/stream/s2.mp3' },
      { id: 's3', title: 'Drie', duration: true, url: '' },
    ],
  },
  'lijst-tekst': {
    id: 'lijst-tekst', title: 'Tekstduur', artist: 'A', year: 2020, cover: '', kind: 'playlist',
    tracks: [
      { id: 's1', title: 'Een', duration: '120', url: '/audio/stream/s1.mp3' },
      { id: 's2', title: 'Twee', duration: 30, cover: '/media/t.jpg', url: '/audio/stream/s2.mp3' },
      { id: 's4', title: 'Vier', duration: 'abc', url: '/audio/stream/s4.mp3' },
    ],
  },
  leeg: { id: 'leeg', title: 'Lege <lijst>', tracks: [] },
  weird: { id: 'weird', title: 'Raar', kind: 'MIXTAPE', tracks: [{ id: 'w1', title: 'W', url: '/w.mp3', duration: 7200 }] },
  'zonder-dom': { id: 'zonder-dom', title: 'Uren', kind: 'album', year: 2001, tracks: [{ title: 'A', url: '/a.mp3', duration: 3600 }, { title: 'B', url: '/b.mp3', duration: 1830 }] },
  nul: null,
  vreemd: {
    id: 'vreemd', artist: 'B', year: '2020', cover: '', kind: 'mixtape',
    tracks: [
      { id: 'v1', title: 'Array', duration: [60], url: '/v1.mp3' },
      { id: 'v2', title: 'Object', duration: {}, url: '/v2.mp3' },
      { id: 'v3', title: 'Null', duration: null, url: '/v3.mp3' },
      { id: 'v4', title: 'Neg', duration: -3, url: '/v4.mp3' },
      { id: 'v5', title: 'Exp', duration: '1e3', url: '/v5.mp3' },
    ],
  },
  'vreemd-lijst': {
    id: 'vreemd-lijst', kind: 'playlist', year: 1,
    tracks: [
      { id: 'v1', title: 'Array', duration: [60], url: '/v1.mp3', cover: '/c.jpg' },
      { id: 'v3', title: 'Null', duration: null, url: '/v3.mp3' },
      { id: 'v4', title: 'Neg', duration: -3, url: '/v4.mp3' },
      { id: 'v5', title: 'Exp', duration: '1e3', url: '' },
      { title: 'Lang', duration: 7322.75, url: '/v6.mp3?a=1?b=2' },
    ],
  },
  'vreemd-object': {
    id: 'vreemd-object', title: 'Obj', kind: 'album',
    tracks: [{ id: 'o1', title: 'O', duration: {}, url: '/o.mp3' }],
  },
};
const playlistHtml = [
  '[[playlist:Mijn-Lijst]]',
  '[[playlist:album-x]] [[playlist:tape]] [[playlist:leeg]] [[playlist:weird]] [[playlist:onbekend]] [[playlist:-bad]] [[PLAYLIST:TAPE]] [[playlist:nul]]',
  '[[playlist:tape-kaal]]\n[[playlist:tape-tekst]]\n[[playlist:lijst-tekst]]\n[[playlist:zonder-dom]]',
  '[[playlist:vreemd]] [[playlist:vreemd-lijst]] [[playlist:vreemd-object]]',
  '',
];
for (const h of playlistHtml) {
  for (const isAdmin of [false, true]) {
    rec('embedPlaylistShortcodes', [h, playlists, { isAdmin }], AES.embedPlaylistShortcodes(h, lookup(playlists), { isAdmin }));
  }
}
for (const t of [
  {
    domId: 'album-direct', id: 'direct"', titleH: 'T', artistH: '', coverH: '', metaLine: '', firstUrl: '', albumJson: '[]',
    tracks: [{ title: 'Een', duration: 3661.25, url: '/x' }, { duration: -5 }], isAdmin: true,
  },
  {
    domId: 'album-d2', id: 'd2', titleH: 'T', artistH: 'A', coverH: '/c.jpg', metaLine: '1 track', firstUrl: '/x', albumJson: '[{}]',
    tracks: [], isAdmin: false,
  },
]) rec('renderTape', [t], AES.renderTape(t));

// ─── klein spul ──────────────────────────────────────────────────────
for (const p of ['spotify', 'bandcamp', 'soundcloud', 'applemusic', 'youtube', 'vimeo', 'tidal', 'deezer', 'mixcloud', 'other', '', 'x']) {
  rec('platformLabel', [p], AES.platformLabel(p));
}
for (const u of [
  'https://open.spotify.com/x', 'https://spotify.com/x', 'https://www.spotify.com/x', 'https://a.bandcamp.com',
  'https://soundcloud.com', 'https://music.apple.com/x', 'https://itunes.apple.com/x', 'https://www.youtube.com/x',
  'https://youtu.be/x', 'https://music.youtube.com/x', 'https://vimeo.com/1', 'https://listen.tidal.com/x',
  'https://www.deezer.com/x', 'https://www.mixcloud.com/x', 'https://example.com', 'https://EXAMPLE.com:8080/x',
  'https://b\u00fccher.example/', 'not a url', 'https://exa mple.com', 'mailto:soundcloud.com', 'https://[::1]/',
  'https://soundcloud.com.bandcamp.com/',
]) rec('detectLinkPlatform', [u], AES.detectLinkPlatform(u));
for (const s of ['a&b<c>d"e\'f', '', '\u00e9&amp;']) rec('escape', [s], AES.escape(s));
for (const t of [
  null, {}, { link_spotify: '', link_youtube: '', link_soundcloud: '' },
  { link_spotify: 'https://open.spotify.com/track/1', link_youtube: 'https://youtu.be/x?a=1&b="2"', link_soundcloud: 'https://soundcloud.com/a' },
  { link_soundcloud: 'https://soundcloud.com/b' },
]) rec('openInLinks', [t], AES.openInLinks(t));

// ─── paidTeaser ──────────────────────────────────────────────────────
const lang = 'Dit is een lange zin die blijft doorgaan. '.repeat(12);
for (const [post, max] of [
  [{ excerpt: '  Een samenvatting  ', content: '<p>Niet dit</p>' }, undefined],
  [{ excerpt: '   ', content: '<p>Eerste <b>alinea</b> &amp; meer&nbsp;tekst.</p><p>Tweede</p>' }, undefined],
  [{ excerpt: null, content: 'Geen alinea, <i>wel</i> tekst &#39;hier&#39;' }, undefined],
  [{ content: `<p>${lang}</p>` }, undefined],
  [{ content: `<p>${lang}</p>` }, 50],
  [{ content: '<p>' + 'x'.repeat(300) + '</p>' }, undefined],
  [{ content: '<pre>code</pre><p>tekst</p>' }, undefined],
  [{ content: '<p></p><p>b</p>' }, undefined],
  [{ content: '<P class="a">\n Hoofd\tletters \u00a0 </P>' }, undefined],
  [{ content: '<p>' + '\u{1F600}'.repeat(200) + ' ' + 'a'.repeat(5) + '</p>' }, 10],
  [{ content: '<p>abc def</p>' }, 4],
  [{ content: '<p>&Amp; &#x27; &; & x</p>' }, undefined],
  [{ content: '' }, undefined],
  [{}, undefined],
  [null, undefined],
  [{ excerpt: 42, content: 'x' }, undefined],
  [{ excerpt: 0, content: 7 }, undefined],
  [{ content: '<p>een\u2003twee\u0085drie\ufeff vier</p>' }, undefined],
  [{ content: '<p>woord ' + 'x'.repeat(20) + '</p>' }, 10],
  [{ content: '<p>a b </p>' }, 3],
]) {
  const out = max === undefined ? paidTeaser(post) : paidTeaser(post, max);
  rec('paidTeaser', max === undefined ? [post] : [post, max], out);
}

// ─── renderPostBodyHtml op een echte database ────────────────────────
const seed = [
  ['INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)', ['u1', 'baas', 'b@t.nl', 'x', 'god']],
  ['INSERT INTO sites (id, slug, title, owner_id, enable_audio_player) VALUES (?,?,?,?,?)', ['s1', 'band', 'Band', 'u1', 1]],
  ['INSERT INTO sites (id, slug, title, owner_id, enable_audio_player) VALUES (?,?,?,?,?)', ['s2', 'stil', 'Stil', 'u1', 0]],
  ['INSERT INTO sites (id, slug, title, owner_id, enable_audio_player) VALUES (?,?,?,?,?)', ['s3', 'leeg', 'Leeg', 'u1', null]],
  ['INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?,?,?,?,?,?)', ['m1', 's1', 'Song One.mp3', 'audio/mpeg', 1, '/x/1']],
  ['INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?,?,?,?,?,?)', ['m2', 's1', 'tweede&deel \u00fc.mp3', 'audio/mpeg', 1, '/x/2']],
  ['INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?,?,?,?,?,?)', ['m3', 's1', "it's (3).mp3", 'audio/mpeg', 1, '/x/3']],
  ['INSERT INTO audio_tracks (id, site_id, media_id, title, artist, duration, cover_url, credit, license, link_spotify, link_youtube, link_soundcloud, album, position, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',
    ['t1', 's1', 'm1', 'Song <One>', 'Band & Co', 245, '/media/c1.jpg', '\u00a9 Band', 'CC BY', 'https://open.spotify.com/track/1', null, '', 'Mijn Album', 1, '2026-01-01 10:00:00']],
  ['INSERT INTO audio_tracks (id, site_id, media_id, title, artist, duration, cover_url, credit, license, link_spotify, link_youtube, link_soundcloud, album, position, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',
    ['t2', 's1', null, 'Alleen link', null, 0, null, null, null, null, 'https://youtu.be/dQw4w9WgXcQ', null, 'Mijn Album', 2, '2026-01-01 10:00:01']],
  ['INSERT INTO audio_tracks (id, site_id, media_id, title, artist, duration, cover_url, credit, license, link_spotify, link_youtube, link_soundcloud, album, position, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',
    ['t3', 's1', 'm2', 'Caf\u00e9 \u2615', 'Gast', 3700, null, '', 'CC0', null, null, 'https://soundcloud.com/a/b', 'Mijn Album', 3, '2026-01-01 10:00:02']],
  ['INSERT INTO audio_tracks (id, site_id, media_id, title, artist, duration, cover_url, credit, license, link_spotify, link_youtube, link_soundcloud, album, position, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',
    ['t4', 's1', 'm3', 'Band\'s "tape"', '', 61.5, '/media/t4.jpg', null, null, null, null, null, null, 0, '2026-01-01 10:00:03']],
  ['INSERT INTO audio_tracks (id, site_id, media_id, title, artist, duration, cover_url, credit, license, link_spotify, link_youtube, link_soundcloud, album, position, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',
    ['t5', 's2', null, 'Andere site', 'X', 10, null, null, null, null, null, null, 'Mijn Album', 0, '2026-01-01 10:00:04']],
  ['INSERT INTO audio_tracks (id, site_id, media_id, title, artist, duration, cover_url, credit, license, link_spotify, link_youtube, link_soundcloud, album, position, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',
    ['t6', 's1', 'm1', 'Tweede plaat', 'Solo', null, '', null, null, null, null, null, 'Tweede', 5, '2026-01-01 10:00:05']],
  ['INSERT INTO audio_tracks (id, site_id, media_id, title, artist, duration, cover_url, credit, license, link_spotify, link_youtube, link_soundcloud, album, position, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',
    ['t7', 's1', null, 'Tekstduur', 'Solo', '3:45', null, null, null, null, null, null, 'Tweede', 5, '2026-01-01 10:00:05']],
  ['INSERT INTO playlists (id, site_id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)',
    ['mijn-lijst', 's1', 'Mijn <lijst>', 'Band', 2024, null, 'playlist', '2024-01-01', null, '2026-01-02 00:00:00', '2026-01-02 00:00:00']],
  ['INSERT INTO playlists (id, site_id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)',
    ['de-tape', 's1', 'De "tape"', 'DJ', null, '/media/tape.jpg', 'mixtape', null, null, '2026-01-02 00:00:00', '2026-01-02 00:00:00']],
  ['INSERT INTO playlists (id, site_id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)',
    ['plaat', 's1', 'Plaat', null, 1999, null, ' Album ', '1999-05-05', 'abc', '2026-01-02 00:00:00', '2026-01-02 00:00:00']],
  ['INSERT INTO playlists (id, site_id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)',
    ['leeg', 's1', 'Leeg', null, null, null, null, null, null, '2026-01-02 00:00:00', '2026-01-02 00:00:00']],
  ['INSERT INTO playlists (id, site_id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)',
    ['s2-lijst', 's2', 'Van s2', null, null, null, 'playlist', null, null, '2026-01-02 00:00:00', '2026-01-02 00:00:00']],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['mijn-lijst', 't1', 1]],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['mijn-lijst', 't2', 2]],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['mijn-lijst', 't3', 3]],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['de-tape', 't3', 1]],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['de-tape', 't1', 2]],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['de-tape', 't4', 3]],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['de-tape', 't7', 4]],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['plaat', 't2', 1]],
  ['INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)', ['s2-lijst', 't5', 1]],
];
const postSql = 'INSERT INTO posts (id, site_id, author_id, slug, title, status, content, content_rendered) VALUES (?,?,?,?,?,?,?,?)';
const p1 = [
  'Hallo #wereld en #Caf\u00e9 https://example.com/x. (https://a.example/b)',
  '<p>https://youtu.be/dQw4w9WgXcQ</p>',
  '[[track:t1]] [[track:t2]] [[track:t5]] [[track:zzz]] [[track:t1]]',
  '[[album:Mijn Album]] [[album: Tweede ]] [[album:Onbekend]]',
  '[[playlist:mijn-lijst]] [[playlist:de-tape]] [[playlist:Plaat]] [[playlist:leeg]] [[playlist:nope]] [[playlist:s2-lijst]] [[playlist:leeg-]]',
  '[[embed:https://open.spotify.com/track/abc]] [[link:https://artist.bandcamp.com|Koop]]',
  '<a href="https://x.example">#geen https://x.example</a> <a href="/y">y</a>#na',
  '<img src="https://x.example/a.jpg" alt="#alt"><b>#vet</b> [#haak] {#acc}',
].join('\n');
seed.push(
  [postSql, ['p1', 's1', 'u1', 'p1', 'P1', 'published', p1, null]],
  [postSql, ['p2', 's1', 'u1', 'p2', 'P2', 'published', 'onzin #niet', '<p>Gebakken [[track:t4]] #niet</p>\n<p><a href="https://vimeo.com/9">https://vimeo.com/9</a></p>']],
  [postSql, ['p3', 's1', 'u1', 'p3', 'P3', 'published', '#tag [[playlist:de-tape]] [[TRACK:t1]] [[Album:Mijn Album]]', '']],
  [postSql, ['p4', 's1', 'u1', 'p4', 'P4', 'published', '', null]],
  [postSql, ['p5', 's1', 'u1', 'p5', 'P5', 'published', '<a href="x">open', null]],
);
for (const [sql, params] of seed) db.prepare(sql).run(...params);

const renders = [
  ['s1', 'p1', true, false], ['s1', 'p1', true, true], ['s1', 'p1', false, false],
  ['s1', 'p2', true, false], ['s1', 'p3', true, true], ['s1', 'p3', false, true],
  ['s1', 'p4', true, false], ['s1', 'p5', true, false],
  ['s2', 'p1', true, true], ['s2', 'p1', false, false], ['s3', 'p3', true, false],
];
for (const [siteId, postId, audio, isAdmin] of renders) {
  const site = db.prepare('SELECT * FROM sites WHERE id = ?').get(siteId);
  const post = db.prepare('SELECT * FROM posts WHERE id = ?').get(postId);
  process.env.KLONKT_AUDIO = audio ? 'on' : 'off';
  domIds = [];
  const req = { session: { user: { role: isAdmin ? 'god' : 'admin' } } };
  const out = renderPostBodyHtml(site, post, req);
  rec('renderPostBodyHtml', { site: siteId, post: postId, audio, isAdmin }, out, { domIds });
}

fs.mkdirSync(path.dirname(uit), { recursive: true });
fs.writeFileSync(uit, JSON.stringify({ seed, cases }, null, 1) + '\n');
console.log(`${cases.length} gevallen naar ${uit}`);
process.exit(0);
