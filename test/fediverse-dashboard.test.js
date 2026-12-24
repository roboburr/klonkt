import { after, test } from 'node:test';
import assert from 'node:assert/strict';
import express from 'express';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://dashboard.example';
process.env.AP_ALLOW_HOSTS = 'slow.test,hub.test,katwijk.test,sound-fabrics.test,soundfabrics.test';
process.env.KLONKT_HUB_URL = 'https://hub.test';
const { default: db, initializeDatabase } = await import('../src/config/database.js');
initializeDatabase();
const { default: posts } = await import('../src/routes/posts.js');
const ap = (await import('../src/services/ActivityPubService.js')).default;
const { dashboardTimeline } = await import('../src/services/ap-timeline.js');
const { THUMB_SIZES } = await import('../src/services/ThumbnailService.js');
const actor = ap.actorId(process.env.PUBLIC_BASE_URL, 'peer');
for (const name of ['owner','peer']) {
  db.prepare('INSERT INTO users (id,username,email,password_hash) VALUES (?,?,?,?)').run(name,name,name+'@example.test','!');
  db.prepare('INSERT INTO sites (id,slug,title,owner_id,is_primary) VALUES (?,?,?,?,?)').run(name,name,name,name,Number(name==='owner'));
}
const avatarUrl = 'https://peer.example/profielfoto.png';
db.prepare('INSERT INTO ap_following (slug,actor_uri,name,handle,status,icon,display_at) VALUES (?,?,?,?,?,?,CURRENT_TIMESTAMP)')
  .run('owner',actor,'Peer Studio','@peer@dashboard.example','accepted',avatarUrl);
db.prepare('INSERT INTO ap_following (slug,actor_uri,name,status,created_at) VALUES (?,?,?,?,?)')
  .run('owner','https://peer.example/pending','Openstaand verzoek','pending','2099-01-01');
db.prepare('INSERT INTO ap_mentions (slug,object_uri,note_url,actor_uri,actor_name,actor_handle,content) VALUES (?,?,?,?,?,?,?)')
  .run('owner',actor+'/note','https://dashboard.example/@peer/note',actor,'Peer Studio','@peer@dashboard.example','<p>Vraag uit het atelier</p>');
const insert = db.prepare('INSERT INTO ap_timeline (slug,id,author_uri,author_name,content,media_json,published) VALUES (?,?,?,?,?,?,?)');
const now = new Date();
for (const [site,id,text,media,date] of [
  ['owner','sound','Opname',JSON.stringify([{type:'audio/mpeg',url:'/media/a.mp3'}]),now],
  ['owner','film','Film',JSON.stringify([{type:'video/mp4',url:'/media/a.mp4'}]),new Date(now - 86400000)],
  ['owner','print','Drukproef','malformed',new Date('2020-01-01')],
  ['peer','other','Andere tijdlijn','[]',now],
]) insert.run(site,actor+'/'+id,actor,'Peer Studio',text,media,date.toISOString());
ap.setReaction('owner',actor+'/print','like',true);
const app=express();
app.use(express.urlencoded({extended:false}));
app.use((req,res,next)=>{
  // Testaccounts blijven binnen deze in-memory-app.
  const who = req.get('Test-Account');
  req.session = who ? {user:{id:who, username:who, role:'member'}} : {};
  res.locals.site = db.prepare("SELECT * FROM sites WHERE id='owner'").get();
  next();
});
app.use(posts);
const server = app.listen(0,'127.0.0.1');
await new Promise(resolve=>server.once('listening',resolve));
const base = 'http://127.0.0.1:'+server.address().port;
after(()=>new Promise(resolve=>server.close(resolve)));
const get = (path,who='owner',headers={})=>fetch(base+path,{
  headers:{...(who ? {'Test-Account':who} : {}), ...headers},redirect:'manual'
});

test('alleen de sitebeheerder ziet de echte krant, connecties en privéberichten',async()=>{
  assert.equal((await get('/news/preview',null)).status,302);
  assert.equal((await get('/news/preview','peer')).status,403);
  const r=await get('/news/preview');
  assert.equal(r.status,200);
  assert.match(r.headers.get('cache-control'),/private, no-store/);
  const html=await r.text();
  const avatarSrc = html.match(/class="fd-avatar"[^>]*>\s*<img src="([^"]+)"/)?.[1];
  assert.ok(avatarSrc, 'Connect toont de opgeslagen profielfoto');
  const contacts = html.match(/<ul class="fd-contacts">([\s\S]*?)<\/ul>/)[1];
  assert.match(contacts, /Peer Studio[\s\S]*Openstaand verzoek/);
  assert.match(contacts, /<\/a>\s*<small class="fd-handle">@peer<wbr>@dashboard\.example<\/small>/);
  const photo = new URL(avatarSrc.replaceAll('&amp;', '&'), base);
  assert.equal(photo.searchParams.get('u'), avatarUrl);
  const threadAvatarSrc = html.match(/class="msg-av msg-thread-avatar"[^>]*>\s*<img src="([^"]+)"/)?.[1];
  assert.equal(new URL(threadAvatarSrc.replaceAll('&amp;', '&'), base).searchParams.get('u'), avatarUrl);
  assert.ok(THUMB_SIZES.has(Number(photo.pathname.match(/^\/img\/a\/(\d+)$/)?.[1])), 'de beeldproxy ondersteunt deze maat');
  for(const needle of ['Drukproef','Vraag uit het atelier','Peer Studio','Nieuw privébericht','news messages reply-editor feed-photos']) assert.ok(html.includes(needle),needle);
  assert.match(html, /data-msg-compose=/);
  assert.match(html, /name="recipient"[^>]+role="combobox"/);
  assert.doesNotMatch(html, /<select[^>]+name="to"/);
  assert.equal((html.match(/<dialog id="fd-lightbox"/g) || []).length, 1);
  assert.equal((html.match(/class="fd-divider"/g) || []).length, 3);
  assert.match(html, /id="speler"[\s\S]*id="fd-hub-player-sync"[\s\S]*id="fedi-recent-plays"[\s\S]*Recent door jou gespeeld/);
  assert.doesNotMatch(html, /Huidige nieuwsfeed|Volledige inbox/);
  assert.ok(!html.includes('Andere tijdlijn'));
  assert.ok(!html.includes('met fictieve inhoud'));
  assert.match(html, /class="msg-chip is-on" data-show="conv"/);
  assert.match(html, /<ul class="msg-list" data-show="conv" id="msg-list"/);
  assert.match(html, /class="btn fd-compose"[^>]*aria-label="Nieuw privébericht"[^>]*>\s*<svg/);
  assert.doesNotMatch(html, /id="(?:profile-sheet-theme|theme-toggle-footer)"/);
  assert.equal(ap.notificationsSeenAt('owner'),0);
});

test('de losse Hub-pagina toont Klonkts-kanalen, Hub-nieuws, recente plays en één speler, terwijl Fedi los blijft', async (t) => {
  const friend = 'https://katwijk.test/ap/users/radio';
  const hubActor = 'https://hub.test/ap/actor';
  const fetchLocal = globalThis.fetch;
  const calls = [];
  const playedBodies = [];
  t.mock.method(globalThis, 'fetch', async (url, opts) => {
    const u = String(url);
    if (u === 'https://katwijk.test/plaat.mp3' || u === 'https://katwijk.test/kanaal.mp3') {
      return new Response(Buffer.from('ID3mockaudio'), { status: 200, headers: { 'Content-Type': 'audio/mpeg' } });
    }
    if (u === 'https://katwijk.test/a1.mp3') {
      return new Response(Buffer.from('ID3-A1'), { status: 200, headers: { 'Content-Type': 'audio/mpeg' } });
    }
    if (u === 'https://katwijk.test/a2.mp3') {
      return new Response(Buffer.from('ID3-A2'), { status: 200, headers: { 'Content-Type': 'audio/mpeg' } });
    }
    if (u === 'https://katwijk.test/clip.mp4') {
      const hasRange = opts?.headers && (opts.headers.range || opts.headers.Range);
      return new Response(Buffer.from('MP4MOCK'), {
        status: hasRange ? 206 : 200,
        headers: {
          'Content-Type': 'video/mp4',
          ...(hasRange ? { 'Content-Range': 'bytes 0-6/7' } : {}),
        },
      });
    }
    if (u === 'https://katwijk.test/posts/winpoint') {
      return new Response(
        '<!doctype html><html><body>'
        + '<figure class="post-cover"><img src="/media/cover.png"></figure>'
        + '<div class="post-content">'
        + '<div><img src="/media/post-images/shot1.png" alt="Start">'
        + '<div><img src="/media/post-images/shot2.png" alt="Settings">'
        + '<img src="/media/cover.png"><img class="emoji" src="/emoji/1.png"></div></div>'
        + '<div class="post-album"><img class="post-album-cover-img" src="/ignored-album.png"></div>'
        + '</div>'
        + '<img class="post-related-img" src="/related.png">'
        + '</body></html>',
        { status: 200, headers: { 'Content-Type': 'text/html; charset=utf-8' } },
      );
    }
    if (u === 'https://hub.test/played') {
      playedBodies.push(String(opts?.body || ''));
      return new Response(null, { status: 204 });
    }
    if (u === 'https://hub.test/submit') {
      return new Response('<p>Je kanaal is aangemeld en wordt gecontroleerd.</p>', { status: 200 });
    }
    if (!u.startsWith('https://hub.test/api/')) return fetchLocal(url, opts);
    calls.push(u);
    if (u.startsWith('https://hub.test/api/channels')) {
      return Response.json({
        total: 1, offset: 0, seed: 'abc12345',
        channels: [{
          actor: friend, name: 'Radio Katwijk', handle: 'radio@katwijk.test', domain: 'katwijk.test',
          icon: 'https://katwijk.test/icon.png', track_count: 3, verified: true, detached: false,
        }],
      });
    }
    if (u.startsWith('https://hub.test/api/recent-plays')) {
      return Response.json({
        items: [{
          id: friend + '/laatste', title: 'Laatst gedraaid', author: { name: 'Radio Katwijk', url: friend },
          play_count: 7 + playedBodies.length, tracks: [{ url: 'https://katwijk.test/plaat.mp3', title: 'Laatst gedraaid', type: 'audio/mpeg' }],
        }, {
          id: friend + '/bandje', title: 'Los bandnummer', mixtape: false, author: { name: 'Radio Katwijk', url: friend },
          play_count: 2, tracks: [{ url: 'https://katwijk.test/tape-track.mp3', title: 'Tape-nummer', type: 'audio/mpeg' }],
        }, {
          id: friend + '/album', title: 'Kant B', album: 'Dubbelplaat', mixtape: false, author: { name: 'Radio Katwijk', url: friend },
          play_count: 5, tracks: [{ url: 'https://katwijk.test/a2.mp3', title: 'Kant B', type: 'audio/mpeg' }],
        }],
      });
    }
    if (u.startsWith('https://hub.test/api/channel')) {
      return Response.json({
        actor: friend, name: 'Radio Katwijk', handle: 'radio@katwijk.test', icon: 'https://katwijk.test/icon.png',
        url: '/?klonkt=%40radio%40katwijk.test', before: null,
        items: [{
          id: friend + '/kanaalplaat', title: 'Kanaal-plaat',
          tracks: [{ url: 'https://katwijk.test/kanaal.mp3', title: 'Kanaaltrack', type: 'audio/mpeg' }],
        }, {
          id: friend + '/spot', title: 'Spotify-tip',
          embed: { kind: 'sp', ref: 'track/xyz' },
        }],
      });
    }
    return Response.json({
      before: '42',
      items: [{
        id: friend + '/plaat', title: 'Een Hub-plaat', image: 'https://katwijk.test/hoes.webp',
        content: '<p>Een beschrijving</p><img src="/extra-in-content.png" alt="Extra"><img src="https://katwijk.test/hoes.webp"><audio src="https://katwijk.test/verborgen.mp3" autoplay></audio>',
        author: { name: 'Radio Katwijk', url: friend },
        tracks: [{ url: 'https://katwijk.test/plaat.mp3', title: 'De track', type: 'audio/mpeg' }],
      }, {
        id: 'https://anders.test/notes/video', title: 'Een post van een tweede kanaal',
        author: { name: 'Filmstudio', url: 'https://anders.test/users/film' },
        content: '<p><a href="https://www.youtube.com/watch?v=sK3oyv8zZo0&amp;list=OLAK5uy_ke0grZtdIcIhPWXjCIS3iykmFlWRKcj3g" rel="nofollow noopener">https://www.youtube.com/watch?v=sK3oyv8zZo0&amp;list=OLAK5uy_ke0grZtdIcIhPWXjCIS3iykmFlWRKcj3g</a></p>',
        embed: { kind: 'vimeo', ref: '42' },
      }, {
        id: friend + '/bandje', title: 'Een bandje', mixtape: true,
        author: { name: 'Radio Katwijk', url: friend },
        tracks: [
          { url: 'https://katwijk.test/tape-track.mp3', title: 'Tape-nummer', type: 'audio/mpeg', duration: 286 },
          { url: 'https://katwijk.test/tape-track-2.mp3', title: 'Kant B', type: 'audio/mpeg', duration: 'PT1M25S' },
        ],
      }, {
        id: friend + '/clip', title: 'Een videoclip',
        author: { name: 'Radio Katwijk', url: friend },
        tracks: [{ url: 'https://katwijk.test/clip.mp4', title: 'Clipje', type: 'video/mp4' }],
      }, {
        id: friend + '/album', title: 'Een album', album: 'Dubbelplaat',
        author: { name: 'Radio Katwijk', url: friend },
        image: 'https://katwijk.test/hoes.webp',
        tracks: [
          { url: 'https://katwijk.test/a1.mp3', title: 'Kant A', type: 'audio/mpeg' },
          { url: 'https://katwijk.test/a2.mp3', title: 'Kant B', type: 'audio/mpeg' },
        ],
      }, {
        id: friend + '/apple', title: 'Apple-tip',
        author: { name: 'Radio Katwijk', url: friend },
        embed: { kind: 'am', url: 'https://music.apple.com/nl/album/test/1' },
      }, {
        id: friend + '/winpoint', url: 'https://katwijk.test/posts/winpoint', title: 'WinPoint',
        image: 'https://katwijk.test/media/cover.png',
        content: '<p>WinPoint beschrijving</p><p><a href="https://www.youtube.com/watch?v=dQw4w9WgXcQ">https://www.youtube.com/watch?v=dQw4w9WgXcQ</a></p><p><a href="https://winpoint.nl">WinPoint</a></p>',
        author: { name: 'Radio Katwijk', url: friend },
        embed: { kind: 'yt', ref: 'dQw4w9WgXcQ' },
      }],
    });
  });
  db.prepare("INSERT INTO ap_following (slug, actor_uri, name, status) VALUES ('owner', ?, 'Radio Katwijk', 'accepted')").run(friend);
  const contact = '/news/preview?actor=' + encodeURIComponent(friend);
  const paneHeaders = { 'HX-Request': 'true', 'HX-Target': 'reader-feed' };
  const contactHTML = await (await get(contact, 'owner', paneHeaders)).text();
  assert.match(contactHTML, /id="reader-feed" data-fd-live="feed"/);
  assert.match(contactHTML, /Radio Katwijk/);
  assert.doesNotMatch(contactHTML, /data-fd-hub-feed/);
  assert.deepEqual(calls, []);

  // Oude Hub-bookmarks op /news/preview?hub=1 verwijzen netjes door naar /hub.
  const legacyHub = await get('/news/preview?hub=1&hubBefore=42');
  assert.equal(legacyHub.status, 302);
  assert.equal(legacyHub.headers.get('location'), '/hub?hubBefore=42');

  const hub = '/hub';
  assert.equal((await get(hub, null)).status, 302);
  assert.equal((await get(hub, 'peer')).status, 403);
  const response = await get(hub);
  assert.equal(response.status, 200);
  const html = await response.text();
  assert.match(html, /<h1 class="tl-title">Laatste van Klonkt Hub<\/h1>/);
  assert.match(html, /class="fd-jumps fd-jumps--hub fd-jumps--4"/);
  assert.match(html, /href="\/news\/preview\?panel=connect"[\s\S]*href="\/news\/preview"[\s\S]*href="#hub-feed"[\s\S]*href="\/news\/preview\?panel=messages"/);
  assert.match(html, /class="fd-hub-mobile-subtabs"[\s\S]*href="#hub-feed"[\s\S]*href="#hub-channels"/);
  assert.match(html, /class="fd-layout fd-layout--hub" data-fd-start="hub-feed" data-fd-hub-page/);
  assert.match(html, /id="fd-hub-channels"[\s\S]*Alle klonkts[\s\S]*class="btn conn-hub-flashy"[^>]*data-hub-status-open[^>]*>[\s\S]*Klonkt op de Hub zetten[\s\S]*Radio Katwijk<span class="hub-verified-badge"[\s\S]*3 tracks/);
  assert.match(html, /id="hub-status-dialog" class="hub-status-dialog"/);
  assert.doesNotMatch(html, /submit-form|add-channel|domain/);
  assert.match(html, /data-hub-consent aria-haspopup="dialog"/);
  assert.match(html, /id="connect-hub-consent"[^>]+aria-labelledby="connect-hub-title"/);
  assert.match(html, /method="post" action="\/connect\/add-to-hub\?dashboard=1"[^>]+data-hub-approve/);
  assert.equal(db.prepare("SELECT hub_invite_until FROM sites WHERE slug='owner'").get().hub_invite_until, null);
  assert.match(html, /id="reader-feed"[^>]+data-fd-hub-feed/);
  assert.match(html, /data-hub-post="https:\/\/katwijk\.test\/ap\/users\/radio\/plaat"/);
  // Een Hub-bericht is een Krant-kaart, met dezelfde actiebalk (shaer-zemu).
  const plaat = html.slice(html.indexOf('data-hub-post="https://katwijk.test/ap/users/radio/plaat"'), html.indexOf('data-hub-post="https://anders.test/notes/video"'));
  assert.match(plaat, /class="tl-item fd-hub-item"/);
  assert.match(plaat, /class="hub-media-badge">Audio<\/span>/);
  assert.match(plaat, /data-hub-queue=/);
  assert.match(plaat, /hubPlay/);
  assert.match(plaat, /\/hub\/played/);
  assert.match(plaat, /\/hub\/audio\?post=/);
  assert.doesNotMatch(plaat, /katwijk\.test\/plaat\.mp3/);
  assert.match(plaat, /action="\/news\/like"[\s\S]*name="note" value="https:\/\/katwijk\.test\/ap\/users\/radio\/plaat"/);
  assert.match(plaat, /action="\/news\/boost"/);
  assert.match(plaat, /action="\/blocking\/add"[\s\S]*name="target" value="https:\/\/katwijk\.test\/ap\/users\/radio"/);
  assert.match(plaat, /class="tl-act tl-act-open" href="https:\/\/katwijk\.test\/ap\/users\/radio\/plaat"/);
  assert.doesNotMatch(html, /class="tl-orig"/);
  assert.match(html, /Een post van een tweede kanaal/);
  assert.match(html, /data-hub-post="https:\/\/anders\.test\/notes\/video"[^>]+data-hub-queue="[^"]*vimeo/);
  assert.match(html, /class="hub-media-badge">Vimeo · Video<\/span>/);
  assert.match(html, /class="tl-bare-url"[^>]*>youtube\.com\/watch\?v=sK3oyv8zZo0/);
  assert.match(html, /class="hub-media-badge">Mixtape<\/span>/);
  // De lengte van elk nummer reist mee naar de speler, als getal of als
  // ISO-duur: zonder die lengtes telt de bandteller alleen wat gebufferd is
  // (shaer-dype).
  const bandje = html.slice(html.indexOf('data-hub-post="https://katwijk.test/ap/users/radio/bandje"'));
  const queue = bandje.match(/data-hub-queue="([^"]*)"/);
  assert.ok(queue, 'het bandje heeft een wachtrij');
  const tracks = JSON.parse(queue[1].replace(/&#34;/g, '"').replace(/&quot;/g, '"').replace(/&amp;/g, '&')).tracks;
  assert.deepEqual(tracks.map((t) => t.duration), [286, 85]);
  assert.match(html, /class="hub-media-badge">Video<\/span>/);
  assert.match(html, /class="hub-media-badge">Apple Music<\/span>/);
  assert.match(html, /class="post-audio-track fd-hub-track"[\s\S]*class="pat-play"[^>]*data-hub-play="0"[\s\S]*De track/);
  assert.match(html, /class="post-album fd-hub-album"[\s\S]*Dubbelplaat[\s\S]*class="post-album-tracks post-album-tracks-compact"[\s\S]*class="pat-row" data-hub-play="0"[\s\S]*<span class="pat-num">1<\/span>[\s\S]*Kant A[\s\S]*class="pat-row" data-hub-play="1"[\s\S]*<span class="pat-num">2<\/span>[\s\S]*Kant B/);
  assert.match(html, /class="post-album fd-hub-album fd-hub-mixtape"[\s\S]*class="pat-play fd-hub-tape-play"/);
  assert.doesNotMatch(html, /href="#speler">Mediaspeler<\/a>/);
  assert.match(html, /id="hub-player-slot"[^>]*hidden/);
  assert.match(html, /id="fd-hub-player-sync"[\s\S]*id="hub-recent-plays"[\s\S]*Recent gespeeld op de Hub[\s\S]*class="btn hub-recent-play"[^>]*><svg width="20" height="20"[\s\S]*Laatst gedraaid[\s\S]*class="hub-media-badge">Audio<\/span>[\s\S]*7&times;/);
  assert.doesNotMatch(html, /data-hub-player-frame|verborgen\.mp3/);
  assert.match(plaat, /<img[^>]+src="https:\/\/katwijk\.test\/extra-in-content\.png"[^>]*alt="Extra"/);
  const wpSlice = html.slice(html.indexOf('data-hub-post="https://katwijk.test/ap/users/radio/winpoint"'));
  assert.match(wpSlice, /https:\/\/katwijk\.test\/media\/cover\.png/);
  assert.match(wpSlice, /https:\/\/katwijk\.test\/media\/post-images\/shot1\.png/);
  assert.match(wpSlice, /https:\/\/katwijk\.test\/media\/post-images\/shot2\.png/);
  assert.doesNotMatch(wpSlice, /ignored-album\.png|related\.png|emoji\/1\.png/);
  assert.doesNotMatch(wpSlice, /<a[^>]+youtube\.com\/watch\?v=dQw4w9WgXcQ/);
  assert.match(wpSlice, /href="https:\/\/winpoint\.nl"/);
  assert.match(html, /\/hub\?[^"]*hubBefore=42/);

  // De audio-proxy haalt alleen bekende Hub-tracks op voor de sitebeheerder.
  const audioPath = '/hub/audio?post=' + encodeURIComponent(friend + '/plaat') + '&track=0';
  assert.equal((await get(audioPath, 'peer')).status, 403);
  assert.equal((await get('/hub/audio?post=' + encodeURIComponent('https://evil.test/track.mp3') + '&track=0')).status, 404);
  const proxied = await get(audioPath);
  assert.equal(proxied.status, 200);
  assert.equal(proxied.headers.get('content-type'), 'audio/mpeg');
  assert.equal(await proxied.text(), 'ID3mockaudio');
  const videoRes = await get('/hub/audio?post=' + encodeURIComponent(friend + '/clip') + '&track=0', 'owner', { Range: 'bytes=0-6' });
  assert.equal(videoRes.status, 206);
  assert.equal(videoRes.headers.get('content-type'), 'video/mp4');
  assert.equal(await videoRes.text(), 'MP4MOCK');

  // Recent-plays met 1 losse track uit een album mag de volledige album-tracks
  // niet overschrijven: track 0 speelt Kant A, track 1 speelt Kant B, en de
  // recent-plays entry met &ref= speelt direct Kant B.
  const albTrack0 = await get('/hub/audio?post=' + encodeURIComponent(friend + '/album') + '&track=0');
  assert.equal(albTrack0.status, 200);
  assert.equal(await albTrack0.text(), 'ID3-A1');
  const albTrack1 = await get('/hub/audio?post=' + encodeURIComponent(friend + '/album') + '&track=1');
  assert.equal(albTrack1.status, 200);
  assert.equal(await albTrack1.text(), 'ID3-A2');
  const recentAlbumMatch = html.match(/id="hub-recent-plays"[\s\S]*?data-hub-post="https:\/\/katwijk\.test\/ap\/users\/radio\/album" data-hub-queue="([^"]+)"/);
  assert.ok(recentAlbumMatch, 'recent-plays bevat het losse albumnummer');
  const recentAlbumQueue = JSON.parse(recentAlbumMatch[1].replace(/&#34;/g, '"').replace(/&quot;/g, '"').replace(/&amp;/g, '&'));
  assert.match(recentAlbumQueue.tracks[0].url, /&ref=[A-Za-z0-9_-]+/);
  const recentAlbAudio = await get(recentAlbumQueue.tracks[0].url);
  assert.equal(recentAlbAudio.status, 200);
  assert.equal(await recentAlbAudio.text(), 'ID3-A2');

  // Kanaal kiezen laadt het specifieke kanaal en de audio-proxy ondersteunt het.
  const chFeed = await get(hub + '?actor=' + encodeURIComponent(friend), 'owner', paneHeaders);
  assert.equal(chFeed.headers.get('X-Klonkt-Pane'), 'feed');
  const chHtml = await chFeed.text();
  assert.match(chHtml, /class="fd-actor-heading"[\s\S]*Radio Katwijk[\s\S]*@radio@katwijk\.test/);
  assert.match(chHtml, /Kanaal-plaat/);
  const chProxied = await get('/hub/audio?post=' + encodeURIComponent(friend + '/kanaalplaat') + '&track=0&actor=' + encodeURIComponent(friend));
  assert.equal(chProxied.status, 200);
  assert.equal(await chProxied.text(), 'ID3mockaudio');

  // Afspelen vanuit een normale Klonkt telt via /hub/played mee op de Hub.
  const postPlayed = (body, who = 'owner') => fetch(base + '/hub/played', {
    method: 'POST',
    headers: { ...(who ? { 'Test-Account': who } : {}), 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  assert.equal((await postPlayed({ post: friend + '/plaat', track: 0 }, 'peer')).status, 403);
  assert.equal((await postPlayed({ post: 'https://evil.test/track.mp3', track: 0 })).status, 404);
  assert.equal((await postPlayed({ post: friend + '/plaat', track: 0 })).status, 204);
  assert.equal((await postPlayed({ post: friend + '/bandje', track: 0, tape: true })).status, 204);
  assert.equal((await postPlayed({ post: friend + '/bandje', track: 0, tape: false })).status, 204);
  assert.equal((await postPlayed({ post: 'https://anders.test/notes/video', track: 0 })).status, 204);
  assert.equal((await postPlayed({ post: friend + '/kanaalplaat', track: 0, actor: friend })).status, 204);
  assert.equal((await postPlayed({ post: friend + '/spot', track: 0, actor: friend })).status, 204);
  assert.deepEqual(
    playedBodies.map((b) => new URLSearchParams(b).get('ref')),
    [
      'audio:https://katwijk.test/plaat.mp3',
      'tape:' + friend + '/bandje',
      'audio:https://katwijk.test/tape-track.mp3',
      'embed:vimeo:42',
      'audio:https://katwijk.test/kanaal.mp3',
      'embed:sp:track/xyz',
    ],
  );
  const recentFrag = await get('/hub/recent');
  assert.equal(recentFrag.status, 200);
  assert.match(recentFrag.headers.get('cache-control') || '', /no-store/);
  assert.match(await recentFrag.text(), /id="hub-recent-plays"[\s\S]*data-hub-recent-url="\/hub\/recent"[\s\S]*13&times;/);

  const chPane = await get(hub + '?q=katwijk', 'owner', { 'HX-Request': 'true', 'HX-Target': 'fd-hub-channels' });
  assert.equal(chPane.headers.get('X-Klonkt-Pane'), 'channels');
  assert.match(await chPane.text(), /id="fd-hub-channels"/);

  const partial = await get(hub, 'owner', paneHeaders);
  assert.equal(partial.headers.get('X-Klonkt-Pane'), 'feed');
  assert.match(await partial.text(), /data-fd-hub-feed/);
  assert.ok(calls.includes('https://hub.test/api/outbox'));

  await get(hub + '?hubBefore=42', 'owner', paneHeaders);
  assert.ok(calls.includes('https://hub.test/api/outbox?before=42'));

  // Zoekbalk in de Hub-feed filtert berichten op titel/album/track/auteur/tekst en binnen een kanaal.
  assert.match(html, /<form class="fd-search search-bar-form" role="search" method="get" action="\/hub"[\s\S]*?<input type="search" id="fd-hub-q" name="fq"[^>]*placeholder="Zoek in de Hub-feed"[\s\S]*?<ol class="tl-feed">/);
  const hubSearchRes = await get(hub + '?fq=Dubbelplaat', 'owner', paneHeaders);
  assert.equal(hubSearchRes.status, 200);
  const hubSearchHtml = await hubSearchRes.text();
  assert.match(hubSearchHtml, /Dubbelplaat/);
  assert.match(hubSearchHtml, /class="fd-reset"/);
  assert.doesNotMatch(hubSearchHtml, /WinPoint|Filmstudio/);
  const hubChanSearchHtml = await (await get(hub + '?actor=' + encodeURIComponent(friend) + '&fq=Spotify', 'owner', paneHeaders)).text();
  assert.match(hubChanSearchHtml, /Spotify-tip/);
  assert.match(hubChanSearchHtml, /<input type="hidden" name="actor"/);
  assert.doesNotMatch(hubChanSearchHtml, /Kanaal-plaat/);
  const hubEmptySearchHtml = await (await get(hub + '?fq=bestaatnietxyz', 'owner', paneHeaders)).text();
  assert.match(hubEmptySearchHtml, /Geen berichten gevonden voor deze zoekopdracht\./);
  assert.match(hubEmptySearchHtml, /class="fd-reset"/);

  // Op Hub- en Fediverse-dashboards wordt de zoekknop in de topnav niet getoond.
  const hubTopNav = html.match(/<nav class="top-nav top-nav-desktop"[\s\S]*?<\/nav>/)?.[0] || '';
  assert.doesNotMatch(hubTopNav, /id="search-toggle"/);
  const fediHtml = await (await get('/news/preview')).text();
  assert.doesNotMatch(fediHtml, /data-fd-hub-feed|data-fd-hub-link|id="fd-hub-player"/);
  const fediTopNav = fediHtml.match(/<nav class="top-nav top-nav-desktop"[\s\S]*?<\/nav>/)?.[0] || '';
  assert.doesNotMatch(fediTopNav, /id="search-toggle"/);

  // Hub-status en aanmeldlightbox: idle -> join (checking) -> live.
  const initStatus = await (await get('/hub/status')).json();
  assert.equal(initStatus.state, 'idle');
  assert.equal(initStatus.onHub, false);
  const joinRes = await fetch(base + '/hub/join', {
    method: 'POST',
    headers: { 'Test-Account': 'owner' },
  });
  assert.equal(joinRes.status, 200);
  const joined = await joinRes.json();
  assert.equal(joined.ok, true);
  assert.equal(joined.submitted, true);
  assert.equal(joined.status.state, 'checking');
  assert.match(joined.hubMessage, /aangemeld en wordt gecontroleerd/);
  assert.ok(db.prepare("SELECT hub_invite_until FROM sites WHERE slug='owner'").get().hub_invite_until > Date.now());
  db.prepare('INSERT OR REPLACE INTO ap_followers (slug, actor_uri) VALUES (?, ?)').run('owner', hubActor);
  const syncingStatus = await (await get('/hub/status')).json();
  assert.equal(syncingStatus.state, 'syncing');
  assert.equal(syncingStatus.onHub, true);
  db.prepare('DELETE FROM ap_followers WHERE slug = ? AND actor_uri = ?').run('owner', hubActor);

  db.prepare("INSERT INTO ap_followers (slug, actor_uri) VALUES ('owner', ?)").run(hubActor);
  const connected = await (await get(hub)).text();
  assert.doesNotMatch(connected, /id="connect-hub-consent"/);
  const liveBtn = connected.match(/<button[^>]*conn-hub-flashy is-live[\s\S]*?<\/button>/)?.[0];
  assert.ok(liveBtn);
  assert.match(liveBtn, /<span class="conn-hub-live-dot"><\/span>[\s\S]*Je staat op Klonkt Hub/);
  assert.doesNotMatch(liveBtn, /✓|<polyline/);
  assert.match(connected, /data-hub-leave-url="\/hub\/leave"/);
  const leaveRes = await fetch(base + '/hub/leave', {
    method: 'POST',
    headers: { 'Test-Account': 'owner' },
  });
  assert.equal(leaveRes.status, 200);
  const left = await leaveRes.json();
  assert.equal(left.ok, true);
  assert.equal(left.status.state, 'idle');
  assert.equal(left.status.onHub, false);
  assert.equal(db.prepare("SELECT COUNT(*) c FROM ap_followers WHERE slug='owner' AND actor_uri=?").get(hubActor).c, 0);
  assert.equal(db.prepare("SELECT hub_invite_until FROM sites WHERE slug='owner'").get().hub_invite_until, null);

  // Boost op een niet-gevolgde Hub-post zet hem via HubCatalog-fallback meteen in Cirkel.
  const hubBoostRes = await fetch(base + '/news/boost', {
    method: 'POST',
    headers: { 'Test-Account': 'owner', 'X-Requested-With': 'fetch', 'Content-Type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({ note: friend + '/plaat', author: friend }),
  });
  assert.equal(hubBoostRes.status, 200);
  assert.deepEqual(await hubBoostRes.json(), { ok: true, on: true });
  assert.ok(ap.getCirkelPosts('owner', 20, 0).some((r) => r.id === friend + '/plaat' && r.boosted === 1));
  db.prepare('DELETE FROM ap_my_reactions WHERE site_slug = ? AND target_uri = ?').run('owner', friend + '/plaat');
  db.prepare('DELETE FROM ap_timeline WHERE slug = ? AND id = ?').run('owner', friend + '/plaat');
});

test('Reply gebruikt de interactiepagina als lightbox en verstuurt via de eigen Klonkt', async (t) => {
  const parent = { actor_uri: actor, actor_name: 'Peer Studio', actor_handle: '@peer@dashboard.example',
    object_uri: actor + '/note', content: '<p>Bericht voor een reactie</p>' };
  const lookup = t.mock.method(ap, 'resolveRemoteNote', async () => parent);
  const delivery = t.mock.method(ap, 'deliverReply', async () => ({ id: 'antwoord' }));
  const r = await get('/authorize_interaction?' + new URLSearchParams({ uri: parent.object_uri, reply: '1', dialog: '1' }),
    'owner', { 'HX-Request': 'true' });
  assert.equal(r.status, 200);
  assert.equal(r.headers.get('HX-Trigger-After-Settle'), null);
  const html = await r.text();
  assert.match(html, /data-post-reply-content[\s\S]*Bericht voor een reactie/);
  assert.match(html, /id="rp-reply">[\s\S]*action="\/authorize_interaction"/);
  assert.doesNotMatch(html, /<form[^>]*class="(?:rp-report-form|auth-interact-form)"|id="pcms-chrome"/);
  const reply = await fetch(base + '/authorize_interaction', {
    method: 'POST',
    headers: { 'Test-Account': 'owner', 'X-Requested-With': 'fetch' },
    body: new URLSearchParams({ uri: parent.object_uri, text: 'Antwoord via eigen Klonkt' }),
  });
  assert.deepEqual(await reply.json(), { ok: true });
  assert.deepEqual(lookup.mock.calls.map(call => call.arguments), [[parent.object_uri, { asSlug: 'owner' }], [parent.object_uri, { asSlug: 'owner' }]]);
  assert.equal(delivery.mock.calls[0].arguments[0].slug, 'owner');
  assert.equal(delivery.mock.calls[0].arguments[1].parent.object_uri, parent.object_uri);
});

test('revisies voor terugval via HTTP zijn privé en volgen de gewijzigde kolom', async () => {
  const path = '/news/preview/revisions';
  assert.equal((await get(path, null)).status, 302);
  assert.equal((await get(path, 'peer')).status, 403);
  const response = await get(path);
  assert.match(response.headers.get('cache-control'), /private, no-store/);
  const panes = ({ contacts, feed, messages }) => ({ contacts, feed, messages });
  const before = await response.json();
  assert.deepEqual(Object.keys(before).sort(), ['contacts', 'events', 'feed', 'messages', 'seq']);
  assert.deepEqual(before.events, [], 'zonder since alleen de cursor, geen achterstand');
  assert.ok(Object.values(panes(before)).every(Number.isSafeInteger));
  assert.ok(Number.isSafeInteger(before.seq));
  const bump = db.prepare('UPDATE ap_timeline SET content = content WHERE slug = ? AND id = ?');
  bump.run('peer', actor + '/other');
  assert.deepEqual(panes(await (await get(path)).json()), panes(before));
  bump.run('owner', actor + '/print');
  const current = await (await get(path)).json();
  assert.equal(current.contacts, before.contacts);
  assert.equal(current.messages, before.messages);
  assert.ok(current.feed > before.feed);
  // Met since: wat er in de eigen Krant gebeurde, niet in die van een ander.
  const since = await (await get(path + '?since=' + before.seq)).json();
  assert.deepEqual(since.events, [{ kind: 'change', id: actor + '/print' }]);
  assert.ok(since.seq > before.seq);
});

test('krantfilters werken op de eigen tijdlijn vóór paginering',()=>{
  const read=(filter,more={})=>dashboardTimeline('owner',{filter,q:'',actor:'',offset:0,limit:10,timezone:'UTC',...more}).map(row=>row.content);
  assert.deepEqual(read('likes'),['Drukproef']);
  assert.deepEqual(read('audio'),['Opname']);
  assert.deepEqual(read('video'),['Film']);
  assert.deepEqual(read('post'),['Drukproef']);
  assert.deepEqual(read('today'),['Opname']);
  assert.deepEqual(read('yesterday'),['Film']);
  assert.deepEqual(read('latest',{q:'DRUK',actor}),['Drukproef']);
  assert.deepEqual(read('latest',{q:'peer',offset:1,limit:1}),['Film']);
});

test('een filterwissel vervangt alleen de krant en bewaart de berichteneditor',async()=>{
  const r=await get('/news/preview?filter=audio','owner',{'HX-Request':'true','HX-Target':'reader-feed'});
  const html=await r.text();
  assert.equal(r.status,200);
  assert.match(html,/id="reader-feed"/);
  assert.match(html,/Opname/);
  assert.doesNotMatch(html,/Vraag uit het atelier|Drukproef|pcms-chrome|fd-lightbox/);
  assert.equal(r.headers.get('HX-Trigger-After-Settle'),null);
  assert.equal(r.headers.get('X-Klonkt-Pane'), 'feed');
});

test('Connect en Berichten krijgen afgeschermde HTMX-fragmenten', async () => {
  for (const [pane, id, includes, excludes] of [
    ['contacts', 'fd-contacts', 'Openstaand verzoek', /Vraag uit het atelier|Drukproef/],
    ['messages', 'fd-message-pane', 'Vraag uit het atelier', /Openstaand verzoek|Drukproef|Nieuw privébericht/],
  ]) {
    const headers = { 'HX-Request': 'true', 'HX-Target': id };
    assert.equal((await get('/news/preview', 'peer', headers)).status, 403);
    const r = await get('/news/preview', 'owner', headers);
    assert.equal(r.status, 200);
    assert.equal(r.headers.get('X-Klonkt-Pane'), pane);
    assert.equal(r.headers.get('HX-Trigger-After-Settle'), null);
    const html = await r.text();
    assert.match(html, new RegExp(`^<[^>]+ id="${id}"[^>]+ data-revision="\\d+"`));
    assert.ok(html.includes(includes));
    assert.doesNotMatch(html, excludes);
    assert.doesNotMatch(html, /<noscript>/i, 'een fragment mag de noscript-stijlen uit de shell niet activeren');
  }
});

test('Connect opent de volledige krant en de lijst met blokkeringen vanuit de kop', async () => {
  const search = new URLSearchParams({ actor, filter: 'audio', q: 'Opname', offset: '72' });
  const html = await (await get('/news/preview?' + search)).text();
  const actions = html.match(/<h2>Connect<\/h2>\s*<div class="fd-connect-actions">([\s\S]*?)<\/div>/)?.[1];
  const url = actions?.match(/<a[^>]* href="([^"]+)"[^>]*>Alle Fediverse<\/a>/)?.[1];
  assert.equal(url, '/news/preview');
  const feed = await (await get(url, 'owner', { 'HX-Request': 'true', 'HX-Target': 'reader-feed' })).text();
  for (const post of ['Opname', 'Film', 'Drukproef']) assert.ok(feed.includes(post), post);
  assert.match(actions, /class="fd-connect-blocking" href="\/blocking"[\s\S]*<span>Blokkeringen<\/span>/);
  const blocks = await (await get('/blocking')).text();
  assert.match(blocks, /<h1 class="bl-title">Blokkeringen<\/h1>/);
  assert.match(blocks, /class="bl-back" href="\/news\/preview\?panel=connect"/);
  const back = await (await get('/news/preview?panel=connect')).text();
  assert.match(back, /class="fd-layout fd-layout--fedi" data-fd-start="connect"/);
  assert.match(back, /href="#connect" aria-current="location"/);
});

test('Connect beheert vervolgacties in het paneel en bewaart de geselecteerde actor', async () => {
  const panel = { 'HX-Request': 'true', 'HX-Target': 'fd-contacts' };
  const page = await (await get('/news/preview?' + new URLSearchParams({ actor }))).text();
  assert.match(page, /class="fd-contact-link"[^>]+aria-current="true"/);
  assert.match(page, /class="fd-actor-heading"[\s\S]*?Peer Studio[\s\S]*?@peer@dashboard\.example/);
  assert.match(page, /class="fd-search search-bar-form"/);
  for (const action of ['/news/follow', '/connect/approve-followers', '/news/autoboost', '/news/unfollow']) {
    assert.ok(page.includes('action="' + action + '?dashboard=1"'), action);
  }
  const wachtend = page.slice(page.indexOf('data-fd-connect-key="https://peer.example/pending"')).split('</details>')[0];
  assert.match(wachtend, /in afwachting[\s\S]*name="auto_boost"/, 'uitgelicht kan ook bij een openstaand verzoek');
  assert.doesNotMatch(wachtend, /news\/unfollow/);
  assert.equal(wachtend.includes('/sent-follow-requests/'), false, 'versturen en intrekken staan in de eigen lijst');
  assert.equal(page.split(/actor_uri" value="https:\/\/peer\.example\/pending">\s*<label>/).length, 2, 'één vinkje per account');

  const change = (account, on) => fetch(base + '/connect/approve-followers?dashboard=1', {
    method: 'POST', redirect: 'manual', headers: { ...panel, 'Test-Account': account },
    body: new URLSearchParams(on ? { on: '1' } : {}),
  });
  const original = db.prepare("SELECT approve_followers FROM sites WHERE id = 'owner'").get().approve_followers;
  try {
    assert.equal((await change('peer', false)).status, 403);
    const response = await change('owner', false);
    assert.equal(response.status, 303);
    const back = response.headers.get('location');
    assert.equal(back, '/news/preview?panel=connect#connect');
    const fragment = await get(back, 'owner', panel);
    assert.equal(fragment.headers.get('X-Klonkt-Pane'), 'contacts');
    const html = await fragment.text();
    assert.match(html, /name="on" value="1"\s*data-autosubmit/);
    assert.doesNotMatch(html, /id="reader-feed"|id="fd-message-pane"/);
  } finally {
    await change('owner', original);
  }
});

test('Krant-posts tonen datum en tijd boven de auteur, samen met een eventuele boost', async () => {
  db.prepare('UPDATE ap_timeline SET reblog_name = ? WHERE id = ? AND slug = ?')
    .run('Iemand die boost', actor + '/sound', 'owner');
  for (const path of ['/news/preview', '/news']) {
    const html = await (await get(path)).text();
    const rows = [...html.matchAll(/<div class="tl-post-meta">([\s\S]*?)<\/div>\s*<div class="tl-head">/g)]
      .map(match => match[1]);
    assert.equal(rows.length, 3);
    for (const row of rows) assert.match(row, /<time class="tl-time">[^<]+<\/time>/);
    assert.equal(rows.filter(row => row.includes('tl-boost-by')).length, 1);
    assert.match(rows.find(row => row.includes('tl-boost-by')), /Iemand die boost[\s\S]*<time class="tl-time">/);
  }
});

test('privébericht vanuit het dashboard komt met de juiste ontvanger in de outbox',async()=>{
  const r=await fetch(base+'/messages/reply?dashboard=1',{method:'POST',redirect:'manual',
    headers:{'Test-Account':'owner'},body:new URLSearchParams({to:actor,text:'Tot vrijdag'})});
  const back = new URL(r.headers.get('location'), base);
  assert.equal(back.pathname, '/news/preview');
  assert.equal(back.searchParams.get('success'), 'reply_sent');
  assert.equal(back.searchParams.get('openThread'), 'actor:peer@dashboard.example');
  assert.equal(back.hash, '#berichten');
  const sent=db.prepare('SELECT to_actor,visibility,content FROM ap_outbox WHERE site_slug=?').get('owner');
  assert.equal(sent.to_actor,actor);
  assert.equal(sent.visibility,'direct');
  assert.match(sent.content,/Tot vrijdag/);
});

test('na een antwoord op de losse pagina komt het gesprek open terug, zonder dashboardanker', async () => {
  const r = await fetch(base + '/messages/reply', { method: 'POST', redirect: 'manual',
    headers: { 'Test-Account': 'owner' }, body: new URLSearchParams({ to: actor, text: 'Tot zaterdag' }) });
  assert.equal(r.status, 302);
  const back = new URL(r.headers.get('location'), base);
  assert.equal(back.pathname, '/messages');
  assert.equal(back.searchParams.get('success'), 'reply_sent');
  assert.equal(back.searchParams.get('openThread'), 'actor:peer@dashboard.example');
  assert.equal(back.hash, '');
});

const composeMessage = (recipient, text, to = '') => fetch(base + '/messages/reply?dashboard=1', {
  method: 'POST',
  headers: { 'Test-Account': 'owner', 'X-Requested-With': 'fetch' },
  body: new URLSearchParams({ recipient, to, text }),
});

async function messageChange(response, thread, messageId) {
  assert.equal(response.status, 200);
  const result = await response.json();
  assert.equal(result.ok, true);
  assert.ok(Number.isSafeInteger(result.revision) && result.revision > 0);
  if (thread !== undefined) assert.equal(result.thread, thread);
  if (messageId !== undefined) assert.equal(result.messageId, messageId);
  else assert.ok(ap.getSentRow(result.messageId));
  return result;
}

test('aanvullen adresseert een privébericht zonder een eerdere ouder', async () => {
  const response = await composeMessage('@peer@dashboard.example', 'Een nieuw privébericht', actor);
  const saved = await messageChange(response, 'actor:peer@dashboard.example');
  const row = ap.getSentRow(saved.messageId);
  assert.match(row.content, /Een nieuw privébericht/);
  const note = ap.getOutboxNote(process.env.PUBLIC_BASE_URL, row.id);
  assert.equal(note.inReplyTo, undefined);
  assert.deepEqual(note.to, [actor]);
  assert.deepEqual(note.cc, []);
});

test('een gewijzigde of onvolledige ontvanger stuurt niets naar een oude adreskeuze', async () => {
  const count = () => db.prepare('SELECT count(*) AS n FROM ap_outbox').get().n;
  const before = count();
  for (const [handle, selected] of [['@onvolledig', ''], ['@ander@example.test', actor]]) {
    const response = await composeMessage(handle, 'Onjuiste ontvanger', selected);
    assert.equal(response.status, 400);
    assert.deepEqual(await response.json(), { ok: false, error: 'reply_target' });
  }
  assert.equal(count(), before);
});

test('een volledige onbekende handle gebruikt de bestaande WebFinger-resolver', async (t) => {
  const lookup = t.mock.method(ap, 'webfingerResolve', async () => actor);
  const response = await composeMessage('@extern@EXAMPLE.TEST', 'Een verre groet');
  await messageChange(response, 'actor:extern@example.test');
  assert.deepEqual(lookup.mock.calls.map(call => call.arguments), [['@extern@example.test']]);
  const row = db.prepare("SELECT to_actor, to_handle FROM ap_outbox WHERE site_slug='owner' AND content LIKE '%Een verre groet%'").get();
  assert.deepEqual(row, { to_actor: actor, to_handle: '@extern@example.test' });
});

test('de lightbox werkt een eigen bericht bij met behoud van ontvangers en bijlagen', async () => {
  const composed = await messageChange(await composeMessage('@peer@dashboard.example', 'Voor de bewerking'));
  const row = db.prepare("SELECT * FROM ap_outbox WHERE site_slug='owner' AND content LIKE '%Voor de bewerking%'").get();
  const media = JSON.stringify([{ url: '/media/reply-media/foto.webp', mediaType: 'image/webp' }]);
  db.prepare('UPDATE ap_outbox SET attachments = ?, language = ? WHERE id = ?').run(media, 'nl-BE', row.id);
  const edit = (id) => fetch(base + '/fediverse/' + id + '/edit?dashboard=1', {
    method: 'POST',
    headers: { 'Test-Account': 'owner', 'X-Requested-With': 'fetch' },
    body: new URLSearchParams({ content: '<p>Na de <em>bewerking</em></p>', language: 'nl-BE' }),
  });
  const fragment = await (await get('/news/preview', 'owner', { 'HX-Request': 'true', 'HX-Target': 'fd-message-pane' })).text();
  assert.ok(fragment.includes('/fediverse/' + row.id + '/edit?dashboard=1'));
  assert.match(fragment, /template data-msg-edit-form/);
  const updated = await messageChange(await edit(row.id), null, null);
  assert.ok(updated.revision > composed.revision);
  const saved = ap.getSentRow(row.id);
  assert.match(saved.content, /Na de <em>bewerking<\/em>/);
  assert.equal(saved.attachments, media);
  assert.equal(saved.language, 'nl-BE');
  assert.equal(saved.to_actors, row.to_actors);
  assert.equal(saved.visibility, row.visibility);
  assert.equal(saved.in_reply_to, row.in_reply_to);

  db.prepare("INSERT INTO ap_outbox (id, site_slug, post_id, content) VALUES ('van-peer','peer','','Dat is van Peer')").run();
  const foreign = await edit('van-peer');
  assert.equal(foreign.status, 400);
  assert.equal(ap.getSentRow('van-peer').content, 'Dat is van Peer');
});

const replyTo = (type, id, fields = {}) => fetch(base + '/messages/reply?dashboard=1', {
  method: 'POST',
  headers: { 'Test-Account': 'owner', 'X-Requested-With': 'fetch' },
  body: new URLSearchParams({ message_type: type, message_id: id, text: 'Gericht antwoord', ...fields }),
});

test('een dashboardreply wordt zichtbaar terwijl de andere server nog bezig is', async (t) => {
  const remote = 'https://slow.test/users/peer';
  const inbox = 'https://slow.test/inbox';
  const parent = remote + '/note';
  db.prepare('INSERT INTO ap_mentions (slug,object_uri,actor_uri,actor_handle,visibility) VALUES (?,?,?,?,?)')
    .run('owner', parent, remote, '@peer@slow.test', 'direct');
  let finishCreate;
  const waiting = new Promise(resolve => { finishCreate = resolve; });
  let createStarted;
  const started = new Promise(resolve => { createStarted = resolve; });
  const calls = [];
  const fetchLocal = globalThis.fetch;
  t.mock.method(globalThis, 'fetch', async (url, options) => {
    if (String(url) === remote) return Response.json({ id: remote, preferredUsername: 'peer', inbox });
    if (String(url) !== inbox) return fetchLocal(url, options);
    const activity = JSON.parse(options.body);
    calls.push(activity.type);
    if (activity.type === 'Create') {
      createStarted();
      await waiting;
    }
    return new Response(null, { status: 202 });
  });

  // Een time-out houdt een regressie in deze test begrensd, ook bij een wachtende Create.
  const signal = AbortSignal.timeout(3000);
  let edit;
  try {
    const reply = await fetch(base + '/messages/reply?dashboard=1', {
      method: 'POST', signal,
      headers: { 'Test-Account': 'owner', 'X-Requested-With': 'fetch' },
      body: new URLSearchParams({ message_type: 'mention', message_id: parent, text: 'Antwoord terwijl de inbox wacht' }),
    });
    const saved = await messageChange(reply, 'actor:peer@slow.test');
    await started;
    const pane = await get('/news/preview', 'owner', { 'HX-Request': 'true', 'HX-Target': 'fd-message-pane' });
    assert.match(await pane.text(), /Antwoord terwijl de inbox wacht/);
    const site = db.prepare("SELECT * FROM sites WHERE slug='owner'").get();
    edit = ap.deliverOutboxUpdate(site, saved.messageId, 'Bijgewerkt terwijl de inbox wacht');
    assert.match(ap.getSentRow(saved.messageId).content, /Antwoord terwijl de inbox wacht/);
    assert.deepEqual(calls, ['Create']);
  } finally {
    finishCreate();
    await edit;
  }
  assert.deepEqual(calls, ['Create', 'Update']);
});

test('een antwoordpijl kiest de object-URI van een specifiek ontvangen of verzonden bericht', async () => {
  const fragment = await (await get('/news/preview', 'owner', { 'HX-Request': 'true', 'HX-Target': 'fd-message-pane' })).text();
  assert.match(fragment, /id="fd-message-reply"/);
  assert.match(fragment, /data-msg-reply="mention" data-message-id="[^"]+\/ap\/users\/peer\/note"/);
  assert.match(fragment, /data-msg-reply="sent"/);
  const r = await replyTo('mention', actor + '/note', { to: 'https://other.example/actor' });
  const change = await messageChange(r, 'actor:peer@dashboard.example');

  const sent = db.prepare("SELECT * FROM ap_outbox WHERE site_slug = 'owner' AND in_reply_to = ?").get(actor + '/note');
  assert.equal(sent.id, change.messageId);
  assert.equal(sent.visibility, 'direct');
  assert.equal(sent.to_actor, actor);
  const thread = ap.getMessages('owner').find(item => item.messages?.some(msg => msg.objectUri === actor + '/note'));
  assert.ok(thread.messages.some(msg => msg.outboxId === sent.id));
  const sentUri = ap.noteId(process.env.PUBLIC_BASE_URL, sent.id);
  const followup = await replyTo('sent', sent.id);
  await messageChange(followup, 'actor:peer@dashboard.example');
  const row = db.prepare("SELECT id FROM ap_outbox WHERE site_slug = 'owner' AND in_reply_to = ?").get(sentUri);
  const note = ap.getOutboxNote(process.env.PUBLIC_BASE_URL, row.id);
  assert.equal(note.inReplyTo, sentUri);
  assert.deepEqual(note.to, [actor]);
  assert.deepEqual(note.cc, []);
});

test('een geslaagde reply markeert alleen hetzelfde gesprek tot en met het gekozen bericht', async () => {
  const handle = '@leesproef@dashboard.example';
  const older = new Date(Date.now() - 15000).toISOString();
  const sameTime = new Date(Date.now() - 10000).toISOString();
  const newer = new Date(Date.now() - 5000).toISOString();
  const add = db.prepare("INSERT INTO ap_mentions (slug, object_uri, actor_uri, actor_handle, content, created_at) VALUES ('owner', ?, ?, ?, ?, ?)");
  for (const [id, stamp] of [['oud', older], ['gekozen', sameTime], ['dezelfde-ms', sameTime], ['nieuwer', newer]]) {
    add.run(actor + '/' + id, actor, handle, '<p>' + id + '</p>', stamp);
  }
  const foreign = 'https://other.example/notes/ongelezen';
  add.run(foreign, 'https://other.example/users/other', '@other@other.example', 'Ander gesprek', older);
  const states = () => Object.fromEntries(ap.getNotifications('owner', 100)
    .map(item => [item.objectUri, !!item.readInThread]));
  const before = ap.countUnseenNotifications('owner');
  const empty = await replyTo('mention', actor + '/gekozen', { text: '' });
  assert.equal(empty.status, 400);
  assert.equal(states()[actor + '/oud'], false);

  await messageChange(await replyTo('mention', actor + '/gekozen'));
  const read = states();
  assert.equal(read[actor + '/oud'], true);
  assert.equal(read[actor + '/gekozen'], true);
  assert.equal(read[actor + '/dezelfde-ms'], false);
  assert.equal(read[actor + '/nieuwer'], false);
  assert.equal(read[foreign], false);
  assert.equal(ap.countUnseenNotifications('owner'), before - 2);

  await messageChange(await replyTo('mention', actor + '/oud'));
  assert.equal(states()[actor + '/gekozen'], true);
  assert.equal(states()[actor + '/dezelfde-ms'], false);
});

// Uit de Rust-branch naar Node (shaer-10uc, b23a3b4d): een lang gesprek toont op
// het dashboard alleen zijn nieuwste berichten, met "Meer laden" bovenaan.
test('een lang gesprek op het dashboard toont zijn nieuwste berichten, en laadt de rest bij', async (t) => {
  const handle = '@lang@dashboard.example';
  const lang = 'https://dashboard.example/users/lang';
  const add = db.prepare("INSERT INTO ap_mentions (slug, object_uri, actor_uri, actor_handle, content, created_at) VALUES ('owner', ?, ?, ?, ?, ?)");
  for (let i = 1; i <= 20; i++) {
    add.run(`${lang}/n${i}`, lang, handle, `<p>bericht${String(i).padStart(2, '0')} zoekwoord${i}</p>`, new Date(Date.now() - 60000 * (30 - i)).toISOString());
  }
  // Gelezen (van voor het laatste bezoek), zodat alleen de staart van twaalf
  // blijft. Na afloop terug: de toetsen hierna rekenen op hun eigen stand.
  const seenKey = 'fedi_notif_seen:owner';
  const wasSeen = db.prepare('SELECT value FROM app_settings WHERE key = ?').get(seenKey)?.value;
  db.prepare('INSERT OR REPLACE INTO app_settings (key, value) VALUES (?, ?)').run(seenKey, new Date(Date.now() - 5 * 60000).toISOString());
  t.after(() => {
    if (wasSeen === undefined) db.prepare('DELETE FROM app_settings WHERE key = ?').run(seenKey);
    else db.prepare('UPDATE app_settings SET value = ? WHERE key = ?').run(wasSeen, seenKey);
  });
  const key = 'actor:lang@dashboard.example';
  const pane = await (await get('/news/preview', 'owner', { 'HX-Request': 'true', 'HX-Target': 'fd-message-pane' })).text();
  const draad = pane.slice(pane.indexOf(`data-thread="${key}"`));
  const lijst = draad.slice(0, draad.indexOf('</ul>'));
  assert.doesNotMatch(lijst, /<p>bericht08 /, 'de oudste acht vallen weg');
  assert.match(lijst, /<p>bericht09 /);
  assert.match(lijst, /<p>bericht20 /);
  assert.match(lijst, /class="fd-load-more-btn msg-thread-older-btn" hx-get="\/messages\?dashboard=1&amp;thread=actor%3Alang%40dashboard.example"/);
  assert.match(lijst, /<span hidden>[^<]*zoekwoord3 /, 'de tekst van wat wegvalt blijft vindbaar');

  const heel = await get('/messages?dashboard=1&thread=' + encodeURIComponent(key), 'owner', { 'HX-Request': 'true' });
  assert.equal(heel.status, 200);
  const heleLijst = await heel.text();
  assert.match(heleLijst, /<p>bericht01 /);
  assert.match(heleLijst, /<ul class="msg-thread-msgs" id="[^"]+" data-thread-full>/);
  assert.doesNotMatch(heleLijst, /msg-thread-older-btn/);
  assert.equal((await get('/messages?dashboard=1&thread=actor%3Aniemand%40nergens', 'owner', { 'HX-Request': 'true' })).status, 404);

  // Een verversing van de kolom met ?full= houdt het geopende gesprek heel.
  const ververst = await (await get('/news/preview?full=' + encodeURIComponent(key), 'owner', { 'HX-Request': 'true', 'HX-Target': 'fd-message-pane' })).text();
  assert.match(ververst.slice(ververst.indexOf(`data-thread="${key}"`)), /<p>bericht01 /);
  // De losse Berichten-pagina blijft alles tonen.
  assert.match(await (await get('/messages', 'owner')).text(), /<p>bericht01 /);
});

test('antwoorden bij een lokale post volgen het gekozen bericht en houden privéberichten privé', async () => {
  db.prepare("INSERT INTO posts (id, site_id, slug, title, author_id) VALUES ('plaatselijk', 'owner', 'lokaal', 'Lokaal', 'owner')").run();
  const addReply = db.prepare("INSERT INTO ap_interactions (kind, post_id, object_uri, actor_uri, visibility) VALUES ('reply', 'plaatselijk', ?, ?, ?)");
  const publicUri = actor + '/openbaar';
  const publicId = addReply.run(publicUri, actor, 'public').lastInsertRowid;
  const privateUri = actor + '/prive';
  const privateId = addReply.run(privateUri, actor, 'direct').lastInsertRowid;
  for (const id of [publicId, privateId]) await messageChange(await replyTo('reply', id), 'post:lokaal');
  const outbox = db.prepare("SELECT * FROM ap_outbox WHERE site_slug = 'owner' AND in_reply_to = ?");
  const publicNote = ap.getOutboxNote(process.env.PUBLIC_BASE_URL, outbox.get(publicUri).id);
  assert.ok(publicNote.cc.includes('https://www.w3.org/ns/activitystreams#Public'));
  const row = outbox.get(privateUri);
  assert.equal(row.post_slug, 'lokaal');
  assert.equal(row.visibility, 'direct');
  const thread = ap.getMessages('owner').find(item => item.key === 'post:lokaal');
  assert.ok(thread.messages.filter(item => item.type === 'reply').every(item => item.readInThread));
  assert.deepEqual(ap.getOutboxNote(process.env.PUBLIC_BASE_URL, row.id).cc, []);
  assert.deepEqual(ap.getReplyUris(process.env.PUBLIC_BASE_URL, 'plaatselijk'), [publicUri, publicNote.id]);
});

test('antwoorden kunnen alleen naar een opgeslagen bericht van de beheerde site', async () => {
  const foreign = actor + '/elders';
  db.prepare("INSERT INTO ap_mentions (slug, object_uri, actor_uri) VALUES ('peer', ?, ?)").run(foreign, actor);
  for (const id of [foreign, 'https://dashboard.example/@peer/note']) {
    const r = await replyTo('mention', id, { to: actor });
    assert.equal(r.status, 400);
    assert.deepEqual(await r.json(), { ok: false, error: 'reply_target' });
  }
});

test('Fediverse en Connect staan in de navigatie en alleen nieuwe privéberichten activeren de bel', async () => {
  const owner = ap.actorId(process.env.PUBLIC_BASE_URL, 'owner');
  const sender = ap.actorId(process.env.PUBLIC_BASE_URL, 'nav-test-sender');
  const addMention = (name, to) => ap.handleInbox({
    body: {
      type: 'Create', actor: sender,
      object: {
        type: 'Note', id: sender + '/' + name, attributedTo: sender, to, content: name,
        tag: [{ type: 'Mention', href: owner, name: '@owner@dashboard.example' }],
      },
    },
  }, 'owner', { id: sender, preferredUsername: 'nav-test-sender' });
  const dashboard = () => get('/news/preview').then(response => response.text());
  const messages = () => get('/news/preview', 'owner', {
    'HX-Request': 'true', 'HX-Target': 'fd-message-pane',
  }).then(response => response.text());
  const bell = html => html.match(/<span id="nav-direct-messages"[^>]*>\s*<span[^>]*>/)?.[0];
  const visibility = name => db.prepare('SELECT visibility FROM ap_mentions WHERE slug = ? AND object_uri = ?')
    .get('owner', sender + '/' + name)?.visibility;

  assert.equal(await addMention('openbare-vermelding', ['https://www.w3.org/ns/activitystreams#Public']), 202);
  assert.equal(visibility('openbare-vermelding'), 'public');
  const connect = await (await get('/connect')).text();
  const shellCss = connect.match(/<head>[\s\S]*?<link rel="stylesheet" href="\/assets\/css\/fediverse-dashboard\.css\?v=([^"]+)"/);
  assert.ok(shellCss, 'de stylesheet is al aanwezig voordat de beheerder de krant opent');
  const nav = connect.match(/<nav class="top-nav top-nav-desktop"[\s\S]*?<\/nav>/)?.[0];
  assert.match(nav, /<details id="nav-bell" class="user-menu nav-bell-menu">[\s\S]*?id="nav-direct-messages"[\s\S]*?<div class="user-dropdown nav-bell-dropdown" role="menu">[\s\S]*?noemde je in een post[\s\S]*?<\/details>\s*<a class="nav-btn" href="\/news\/preview"/);
  assert.match(nav, /<a class="nav-btn" href="\/news\/preview"\s+aria-label="Fediverse"[^>]*>\s*<img src="\/assets\/img\/fediverse\.svg(?:\?v=[0-9a-f]{10})?"[^>]*>\s*<\/a>/);
  assert.match(nav, /<a class="nav-btn" href="\/hub"\s+aria-label="Klonkt Hub"[^>]*>\s*<img src="\/assets\/img\/klonkt-hub\.svg(?:\?v=[0-9a-f]{10})?"[^>]*>\s*<\/a>/);
  // Connect hoort niet meer in het profielmenu op desktop: het dashboard zelf brengt je er al.
  assert.match(nav, /class="user-dropdown"/);
  assert.doesNotMatch(nav, /href="\/news\/preview\?panel=connect"/);
  assert.match(nav, /id="search-toggle"/);
  assert.doesNotMatch(nav, /id="(?:theme-toggle|pwa-install-btn)"/);
  const bottom = connect.match(/<nav class="bottom-tab"[\s\S]*?<\/nav>/)?.[0];
  assert.match(bottom, /href="\/posts\/new"[\s\S]*?class="bottom-tab-item bottom-tab-connect is-active"[\s\S]*?href="\/news\/preview"[\s\S]*?data-profile-sheet-toggle/);
  assert.match(bottom, /<span class="bottom-tab-label">Connect<\/span>/);
  const connectSheet = connect.match(/id="connect-sheet"[\s\S]*?<\/ul>/)?.[0];
  assert.ok(connectSheet);
  assert.match(connectSheet, /href="\/news\/preview#krant"[\s\S]*?src="\/assets\/img\/fediverse\.svg(?:\?v=[0-9a-f]{10})?"/);
  assert.match(connectSheet, /href="\/hub"[\s\S]*?src="\/assets\/img\/klonkt-hub\.svg(?:\?v=[0-9a-f]{10})?"/);
  const profile = connect.match(/id="profile-sheet"[\s\S]*?<\/ul>/)?.[0];
  assert.doesNotMatch(profile, /href="\/news\/preview\?panel=connect"/);
  assert.doesNotMatch(nav, /href="\/notifications"/);
  assert.doesNotMatch(bell(nav), /is-unread/);
  const partialHub = await get('/hub', 'owner', { 'HX-Request': 'true', 'HX-Target': 'pcms-main' });
  assert.match(JSON.parse(partialHub.headers.get('HX-Trigger-After-Settle')).pcmsNav.bodyClass, /\bon-fedi-desktop on-klonkt-hub\b/);
  const partial = await get('/news/preview', 'owner', { 'HX-Request': 'true', 'HX-Target': 'pcms-main' });
  assert.match(JSON.parse(partial.headers.get('HX-Trigger-After-Settle')).pcmsNav.bodyClass, /\bon-fedi-desktop\b/);
  const fragment = await partial.text();
  assert.match(fragment, /<nav class="fd-jumps fd-jumps--4"[^>]*>[\s\S]*?<\/nav>\s*<link rel="stylesheet" href="\/assets\/css\/fediverse-dashboard\.css/);
  assert.match(fragment, /href="#connect"[\s\S]*?href="#krant"[\s\S]*?href="\/hub"[\s\S]*?href="#berichten"/);
  assert.match(fragment, /class="fd-layout fd-layout--fedi" data-fd-start="krant"/);
  assert.match(fragment, /<aside id="berichten"[^>]+data-fd-inactive/);
  const preloaded = await get('/news/preview', 'owner', {
    'HX-Request': 'true', 'HX-Target': 'pcms-main', 'X-Klonkt-Fediverse-CSS': shellCss[1],
  });
  assert.doesNotMatch(await preloaded.text(), /fediverse-dashboard\.css/);
  const feedback = await (await get('/news/preview?success=reply_sent')).text();
  assert.match(feedback, /class="fd-layout fd-layout--fedi" data-fd-start="berichten"/);
  assert.match(feedback, /<section id="krant"[^>]+data-fd-inactive/);

  assert.equal(await addMention('direct-bericht', [owner]), 202);
  assert.equal(visibility('direct-bericht'), 'direct');
  const html = await dashboard();
  assert.match(bell(html), /role="status"[\s\S]*is-unread/);
  assert.match(html, /<details id="nav-bell"[\s\S]*?direct-bericht/);
  assert.match(html, /id="msg-newest">Nieuwste<\/div>\s*<ul[^>]+id="msg-list"/);
  assert.match(await messages(), /<details id="nav-bell"[^>]*hx-swap-oob="outerHTML"/);
  assert.match(bell(await messages()), /is-unread/);

  const received = ap.getNotifications('owner', 100).find(message => message.objectUri === sender + '/direct-bericht');
  assert.ok(received);
  ap.markMessageThreadRead('owner', received);
  assert.doesNotMatch(bell(await messages()), /is-unread/);
});

test('Fediverse-media (mixtape, audio met lange titel, video, PeerTube) speelt via /news/media en de centrale speler', async (t) => {
  const fetchLocal = globalThis.fetch;
  t.mock.method(globalThis, 'fetch', async (url, opts) => {
    const u = String(url);
    if (u === 'https://katwijk.test/tape1.mp3' || u === 'https://katwijk.test/tape2.mp3' || u === 'https://katwijk.test/lyrics.mp3') {
      return new Response(Buffer.from('ID3fedimp3'), { status: 200, headers: { 'Content-Type': 'audio/mpeg' } });
    }
    if (u === 'https://sound-fabrics.test/ap/notes/moonlight' || u === 'https://sound-fabrics.test/moonlight') {
      return new Response(JSON.stringify({ type: 'Note', id: 'https://sound-fabrics.test/ap/notes/moonlight', attachment: [] }), {
        status: 200, headers: { 'Content-Type': 'application/activity+json' },
      });
    }
    if (u === 'https://sound-fabrics.test/ap/users/admin') {
      return new Response(JSON.stringify({ id: u, movedTo: 'https://soundfabrics.test/ap/users/robo' }), {
        status: 200, headers: { 'Content-Type': 'application/activity+json' },
      });
    }
    if (u === 'https://soundfabrics.test/ap/notes/moonlight') {
      return new Response(JSON.stringify({
        type: 'Note',
        id: u,
        attachment: [
          { type: 'Audio', mediaType: 'audio/mpeg', url: 'https://soundfabrics.test/audio/stream/ms.mp3', name: 'Moonlight Shadow' },
          { type: 'Audio', mediaType: 'audio/mpeg', url: 'https://soundfabrics.test/audio/stream/mtm.mp3', name: 'Move The Moon' },
        ],
      }), { status: 200, headers: { 'Content-Type': 'application/activity+json' } });
    }
    if (u === 'https://soundfabrics.test/audio/stream/ms.mp3') {
      return new Response(Buffer.from('ID3moonlight'), { status: 200, headers: { 'Content-Type': 'audio/mpeg' } });
    }
    if (u === 'https://katwijk.test/fedi.mp4') {
      const hasRange = opts?.headers && (opts.headers.range || opts.headers.Range);
      return new Response(Buffer.from('MP4FEDI'), {
        status: hasRange ? 206 : 200,
        headers: {
          'Content-Type': 'video/mp4',
          ...(hasRange ? { 'Content-Range': 'bytes 0-6/7' } : {}),
        },
      });
    }
    return fetchLocal(url, opts);
  });

  const mixId = 'https://katwijk.test/ap/notes/fedi-mix';
  const lyricsId = 'https://katwijk.test/ap/notes/fedi-lyrics';
  const vidId = 'https://katwijk.test/ap/notes/fedi-vid';
  const ptId = 'https://katwijk.test/videos/watch/pt-uuid-1';
  const klonktEmbedId = 'https://sound-fabrics.test/ap/notes/moonlight';
  const ytId = 'https://soundfabrics.test/ap/notes/honey';
  const unnamedAudioId = 'https://soundfabrics.test/ap/notes/headsup';
  const longLyrics = 'Song "Thorns" by Unwoman LYRICS: ' + 'All around the castle the queen once sent men '.repeat(25);
  const insTl = db.prepare('INSERT INTO ap_timeline (slug,id,url,author_uri,author_name,content,media_json,published) VALUES (?,?,?,?,?,?,?,?)');
  const stamp = new Date(Date.now() + 60000).toISOString();
  insTl.run('owner', mixId, 'https://katwijk.test/mix', actor, 'Peer Studio',
    '<p><strong>Avondbandje</strong></p><p>🎵 <a href="https://katwijk.test/mix">listen</a></p>',
    JSON.stringify([
      { url: 'https://katwijk.test/tape1.mp3', type: 'audio/mpeg', name: 'Kant A' },
      { url: 'https://katwijk.test/tape2.mp3', type: 'audio/mpeg', name: 'Kant B' },
      { mixtape: {
        type: 'Mixtape', name: 'Avondbandje', duration: 'PT371S',
        orderedItems: [
          { type: 'Audio', name: 'Kant A', duration: 'PT286S', mediaType: 'audio/mpeg', url: 'https://katwijk.test/tape1.mp3' },
          { type: 'Audio', name: 'Kant B', duration: 'PT85S', mediaType: 'audio/mpeg', url: 'https://katwijk.test/tape2.mp3' },
        ],
      } },
    ]), stamp);
  insTl.run('owner', lyricsId, 'https://katwijk.test/lyrics', actor, 'Trana Del Rey',
    '<p>THORNS</p>',
    JSON.stringify([{ url: 'https://katwijk.test/lyrics.mp3', type: 'audio/mpeg', name: longLyrics }]), stamp);
  insTl.run('owner', vidId, 'https://katwijk.test/vid', actor, 'Peer Studio',
    '<p>Video clip</p>',
    JSON.stringify([{ url: 'https://katwijk.test/fedi.mp4', type: 'video/mp4', name: 'Clip' }]), stamp);
  insTl.run('owner', ptId, 'https://katwijk.test/w/n9T46C12fyXvhzBcriRUrs', actor, 'Laslo Jott',
    '<p><strong>Funky PeerTube Jam</strong></p><p>Live jam</p>',
    '[]', stamp);
  insTl.run('owner', klonktEmbedId, 'https://sound-fabrics.test/moonlight', 'https://sound-fabrics.test/ap/users/admin', 'soundfabrics',
    '<p><strong>Moonlight</strong></p><p>🎵 <strong><a href="https://sound-fabrics.test/moonlight#track-1">Moonlight Shadow</a>, <a href="https://sound-fabrics.test/moonlight#track-2">Move The Moon</a></strong> — <a href="https://sound-fabrics.test/moonlight?fc=2">listen on soundfabrics</a></p>',
    JSON.stringify([{ url: 'https://sound-fabrics.test/cover.webp', type: 'image/webp' }]), stamp);
  insTl.run('owner', ytId, 'https://soundfabrics.test/honey', actor, 'soundfabrics',
    '<p><strong>Honey</strong></p><p><a href="https://www.youtube.com/watch?v=ZMH7mK6zHLI">https://www.youtube.com/watch?v=ZMH7mK6zHLI</a></p>',
    JSON.stringify([{ url: 'https://soundfabrics.test/honey.webp', type: 'image/webp' }]), stamp);
  insTl.run('owner', unnamedAudioId, 'https://soundfabrics.test/headsup', actor, 'soundfabrics',
    '<p><strong>Heads Up</strong></p><p>🎵 <strong><a href="https://soundfabrics.test/headsup#track-abc">Heads Up</a></strong> — <a href="https://soundfabrics.test/headsup?fc=2">listen</a></p>',
    JSON.stringify([{ url: 'https://katwijk.test/tape1.mp3', type: 'audio/mpeg' }]), stamp);

  try {
    const html = await (await get('/news/preview')).text();
    assert.match(html, /class="post-album fd-hub-album fd-hub-mixtape"[\s\S]*Avondbandje/);
    assert.doesNotMatch(html, /🎵 <a href="https:\/\/katwijk\.test\/mix"/);
    assert.doesNotMatch(html, /<iframe[^>]*tl-embed-klonkt/, 'remote Klonkt-audio mag geen losse inline iframe meer tonen');
    assert.doesNotMatch(html, /class="tl-embed-open"/, 'remote Klonkt-audio mag geen losse open-player link meer tonen');
    assert.doesNotMatch(html, /🎵 <strong><a href="https:\/\/sound-fabrics\.test\/moonlight#track-1"/);

    // Wachtrij van de mixtape draagt asTape: true, trackduren en /news/media-URL's.
    const parseQueues = (doc) => [...doc.matchAll(/data-hub-queue="([^"]+)"/g)]
      .map((m) => JSON.parse(m[1].replace(/&#34;/g, '"').replace(/&quot;/g, '"').replace(/&amp;/g, '&')));
    const queues = parseQueues(html);
    const mixQ = queues.find((q) => q.asTape && q.albumName === 'Avondbandje');
    assert.ok(mixQ, 'Fediverse-mixtape zit in de spelerwachtrij');
    assert.deepEqual(mixQ.tracks.map((tr) => tr.duration), [286, 85]);
    assert.match(mixQ.tracks[0].url, /^\/news\/media\?note=/);

    // Verhuisde / later geopende Klonkt-post (zoals Moonlight) wordt via publieke AP
    // (incl. movedTo) verrijkt tot een native Hub-stijl tracklijst — GEEN embedded iframe.
    assert.match(html, /class="post-album fd-hub-album"[\s\S]*Moonlight[\s\S]*Moonlight Shadow[\s\S]*Move The Moon/);
    const moonQ = queues.find((q) => q.albumName === 'Moonlight');
    assert.ok(moonQ, 'Moonlight zit als native album-wachtrij in de speler');
    assert.equal(moonQ.asTape, false);
    assert.deepEqual(moonQ.tracks.map((tr) => tr.title), ['Moonlight Shadow', 'Move The Moon']);
    assert.equal(moonQ.tracks[0].embed, undefined, 'geen embedded speler-iframe voor native audio');
    assert.match(moonQ.tracks[0].url, /^\/news\/media\?note=/);
    const moonMp3 = await get(moonQ.tracks[0].url);
    assert.equal(moonMp3.status, 200);
    assert.equal(moonMp3.headers.get('content-type'), 'audio/mpeg');
    assert.equal(await moonMp3.text(), 'ID3moonlight');

    // YouTube-post in News zit als youtube-embed in de spelerwachtrij (op zowel /news/preview als /news).
    const ytQ = queues.find((q) => q.tracks?.[0]?.embed?.provider === 'youtube');
    assert.ok(ytQ, 'YouTube-video zit in de spelerwachtrij');
    assert.equal(ytQ.tracks[0].title, 'Honey');
    assert.equal(ytQ.tracks[0].embed.ref, 'ZMH7mK6zHLI');

    // Onbenoemde directe Klonkt-audio gebruikt de tracktitel uit de 🎵-regel in plaats van "Track 1".
    const headsQ = queues.find((q) => q.tracks?.[0]?.title === 'Heads Up');
    assert.ok(headsQ, 'directe audio zonder name-veld krijgt de echte tracktitel');

    // Ook op het losse /news-pad spelen Moonlight (native tracks) en YouTube via de centrale speler.
    const newsHtml = await (await get('/news')).text();
    const newsQueues = parseQueues(newsHtml);
    assert.ok(newsQueues.some((q) => q.albumName === 'Moonlight' && q.tracks.length === 2), '/news renders native Moonlight tracklist');
    assert.ok(newsQueues.some((q) => q.tracks?.[0]?.embed?.provider === 'youtube' && q.tracks[0].embed.ref === 'ZMH7mK6zHLI'), '/news routes YouTube to player');
    assert.doesNotMatch(newsHtml, /<iframe[^>]*tl-embed-klonkt/);
    assert.doesNotMatch(newsHtml, /<iframe[^>]*youtube-nocookie/);

    // Lange audiobeschrijving wordt begrensd en niet dubbel als album opgeslagen.
    const lyricsQ = queues.find((q) => q.tracks?.[0]?.artist === 'Trana Del Rey');
    assert.ok(lyricsQ, 'lange audio-track zit in de wachtrij');
    assert.ok(lyricsQ.tracks[0].title.length <= 80, 'titel mag niet meer dan 80 tekens zijn');
    assert.ok(lyricsQ.tracks[0].title.endsWith('\u2026'));
    assert.equal(lyricsQ.albumName, '');

    // PeerTube-post uit row.url wordt als peertube-embed opgepakt met titel uit de inhoud.
    const ptQ = queues.find((q) => q.tracks?.[0]?.embed?.provider === 'peertube');
    assert.ok(ptQ, 'PeerTube-URL in row.url wordt herkend');
    assert.equal(ptQ.tracks[0].title, 'Funky PeerTube Jam');
    assert.equal(ptQ.tracks[0].embed.url, 'https://katwijk.test/videos/embed/n9T46C12fyXvhzBcriRUrs');

    // /news/media streamt mixtape-audio en Range-video veilig alleen voor de eigenaar.
    assert.equal((await get('/news/media?note=' + encodeURIComponent(mixId) + '&track=0', 'peer')).status, 403);
    assert.equal((await get('/news/media?note=' + encodeURIComponent('https://evil.test/x') + '&track=0')).status, 404);
    const mp3Res = await get('/news/media?note=' + encodeURIComponent(mixId) + '&track=0');
    assert.equal(mp3Res.status, 200);
    assert.equal(mp3Res.headers.get('content-type'), 'audio/mpeg');
    assert.equal(await mp3Res.text(), 'ID3fedimp3');
    const mp4Res = await get('/news/media?note=' + encodeURIComponent(vidId) + '&track=0', 'owner', { Range: 'bytes=0-6' });
    assert.equal(mp4Res.status, 206);
    assert.equal(mp4Res.headers.get('content-type'), 'video/mp4');
    assert.equal(await mp4Res.text(), 'MP4FEDI');
  } finally {
    const del = db.prepare('DELETE FROM ap_timeline WHERE slug = ? AND id = ?');
    for (const id of [mixId, lyricsId, vidId, ptId, klonktEmbedId, ytId, unnamedAudioId]) del.run('owner', id);
  }
});
