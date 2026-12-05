import { after, test } from 'node:test';
import assert from 'node:assert/strict';
import express from 'express';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://dashboard.example';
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
db.prepare('INSERT INTO ap_mentions (slug,object_uri,actor_uri,actor_name,content) VALUES (?,?,?,?,?)')
  .run('owner',actor+'/note',actor,'Peer Studio','<p>Vraag uit het atelier</p>');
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
  assert.ok(THUMB_SIZES.has(Number(photo.pathname.match(/^\/img\/a\/(\d+)$/)?.[1])), 'de beeldproxy ondersteunt deze maat');
  for(const needle of ['Drukproef','Vraag uit het atelier','Peer Studio','Nieuw privébericht','news messages reply-editor feed-photos']) assert.ok(html.includes(needle),needle);
  assert.equal((html.match(/<dialog id="fd-lightbox"/g) || []).length, 1);
  assert.equal((html.match(/class="fd-divider"/g) || []).length, 2);
  assert.doesNotMatch(html, /Huidige nieuwsfeed|Volledige inbox/);
  assert.ok(!html.includes('Andere tijdlijn'));
  assert.ok(!html.includes('met fictieve inhoud'));
  assert.equal(ap.notificationsSeenAt('owner'),0);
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

test('Alle posts onder Connect opent de volledige krant vanuit een contactfilter', async () => {
  const search = new URLSearchParams({ actor, filter: 'audio', q: 'Opname', offset: '72' });
  const html = await (await get('/news/preview?' + search)).text();
  const url = html.match(/<h2>Connect<\/h2>\s*<a[^>]* href="([^"]+)"[^>]*>Alle posts<\/a>/)?.[1];
  assert.equal(url, '/news/preview');
  const feed = await (await get(url, 'owner', { 'HX-Request': 'true', 'HX-Target': 'reader-feed' })).text();
  for (const post of ['Opname', 'Film', 'Drukproef']) assert.ok(feed.includes(post), post);
});

test('privébericht vanuit het dashboard komt met de juiste ontvanger in de outbox',async()=>{
  const r=await fetch(base+'/messages/reply?dashboard=1',{method:'POST',redirect:'manual',
    headers:{'Test-Account':'owner'},body:new URLSearchParams({to:actor,text:'Tot vrijdag'})});
  assert.equal(r.headers.get('location'),'/news/preview?success=reply_sent');
  const sent=db.prepare('SELECT to_actor,visibility,content FROM ap_outbox WHERE site_slug=?').get('owner');
  assert.equal(sent.to_actor,actor);
  assert.equal(sent.visibility,'direct');
  assert.match(sent.content,/Tot vrijdag/);
});
