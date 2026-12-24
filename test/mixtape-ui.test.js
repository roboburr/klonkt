// De mixtape als POSTTYPE: kiesbaar, opslaanbaar, en zichzelf noemend.
//
// De waarschuwing staat al in config/post-types.js en is hier het hele punt:
// kent de opslag een type niet, dan wordt de post ZONDER MELDING een gewone
// post. De keuze verdwijnt dan in plaats van geweigerd te worden, en niemand
// ziet het tot een post van soort blijkt te zijn veranderd.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://test.example';
const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
dbMod.initializeDatabase();

const { KEUZE_TYPES, POST_TYPES, MUZIEK_TYPES } = await import('../src/config/post-types.js');

test('mixtape is een kiesbaar type, en draagt muziek', () => {
  assert.ok(KEUZE_TYPES.includes('mixtape'), 'anders staat de knop er niet');
  assert.ok(POST_TYPES.has('mixtape'), 'anders gooit het opslaan hem stil weg');
  assert.ok(MUZIEK_TYPES.has('mixtape'), 'anders deelt hij het muziekpaneel niet');
});

test('de composer toont de knop en deelt het muziekpaneel', () => {
  const ejsBron = fs.readFileSync('src/views/pages/post-edit.ejs', 'utf8');
  assert.match(ejsBron, /mixtape: '📼'/, 'een eigen teken, niet dat van een album');
  assert.match(ejsBron, /data-panel="album playlist mixtape audio"/,
    'zonder mixtape in deze lijst verdwijnt het uploadpaneel zodra je het type kiest');
});

test('het type mag meeveranderen met de muziek', () => {
  const mod = fs.readFileSync('src/assets/js/mod/post-edit.js', 'utf8');
  assert.match(mod, /VOLGBAAR = new Set\(\[[^\]]*'mixtape'/,
    'anders blijft het type op post staan als je een mixtape invoegt');
  // De opzoeker van de editor moet dezelfde soorten kennen als de server, anders
  // ziet het scherm album terwijl de server mixtape opslaat.
  assert.doesNotMatch(mod, /kindVan\.set\(p\.id, p\.kind === 'playlist'/,
    'de binaire vorm hoort weg te zijn');
});

test('een post van type mixtape houdt zijn type bij het opslaan', async () => {
  db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)')
    .run('u1', 'baas', 'b@t.nl', 'x', 'god');
  db.prepare('INSERT INTO sites (id, slug, title, owner_id) VALUES (?,?,?,?)')
    .run('s1', 'robo', 'Soundfabrics', 'u1');

  const express = (await import('express')).default;
  const router = (await import('../src/routes/posts.js')).default;
  const app = express();
  app.use(express.urlencoded({ extended: true }));
  app.use((req, res, next) => {
    req.session = { user: { id: 'u1', role: 'god', username: 'baas' } };
    res.locals.site = db.prepare('SELECT * FROM sites WHERE slug = ?').get('robo');
    res.locals.siteUrlBase = '';
    next();
  });
  app.use('/', router);
  const server = app.listen(0);
  server.unref();

  const r = await fetch(`http://127.0.0.1:${server.address().port}/posts/create`, {
    method: 'POST', redirect: 'manual',
    headers: { 'content-type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({
      title: 'De Mixtape', content: '<p>kant A</p>', type: 'mixtape', status: 'published',
    }).toString(),
    signal: AbortSignal.timeout(5000),
  }).catch((e) => assert.fail(`de route antwoordde niet (${e.name})`));
  assert.ok(r.status === 302 || r.status === 200, 'opslaan mag niet stranden, kreeg ' + r.status);

  const post = db.prepare("SELECT type FROM posts WHERE title = ?").get('De Mixtape');
  assert.ok(post, 'de post hoort te bestaan');
  assert.equal(post.type, 'mixtape', 'het type mag niet stil terugvallen op post');
  server.close();
});

test('een ingesloten mixtape noemt zich mixtape en geen album', async () => {
  const AudioEmbedService = (await import('../src/services/AudioEmbedService.js')).default;
  const pl = {
    id: 'tape', title: 'De Mixtape', artist: 'robo', kind: 'mixtape',
    tracks: [{ id: 't1', title: 'Kant A', artist: 'robo', url: '/a.mp3', duration: 100, cover: '' }],
  };
  // Door de ECHTE weg: de shortcode in de tekst, uitgeklapt zoals bij het tonen
  // van een post. De vorige versie van deze test riep een methode aan die niet
  // bestaat en sloeg zichzelf dan over -- groen zonder iets te meten.
  const html = AudioEmbedService.embedPlaylistShortcodes('<p>[[playlist:tape]]</p>', (id) => (id === 'tape' ? pl : null));
  // Het teken zat eerst in de tekst; nu staat er een echte cassette getekend en
  // is het woord genoeg. De eis blijft dezelfde: hij noemt zichzelf goed.
  // Zonder de klassenaam erbij (25-8): WAAR het woord staat is layout, DAT het
  // er staat is het besluit. De bron-regex-toets op de labelmap is weg om
  // dezelfde reden: die toetste deze regel nog een keer, maar dan op de
  // spelling van de code.
  assert.match(html, />Mixtape</, 'een mixtape hoort zichzelf zo te noemen');
  assert.doesNotMatch(html, /💿 Album/, 'en niet het jasje van een album te dragen');
});

test('het bandje is een cassette, geen albumlijst', async () => {
  const AudioEmbedService = (await import('../src/services/AudioEmbedService.js')).default;
  const pl = {
    id: 'tape', title: 'De Mixtape', artist: 'robo', kind: 'mixtape', cover: '',
    tracks: [
      { id: 't1', title: 'Kant A', artist: 'robo', url: '/a.mp3', duration: 100, cover: '' },
      { id: 't2', title: 'Kant B', artist: 'robo', url: '/b.mp3', duration: 44, cover: '' },
    ],
  };
  const html = AudioEmbedService.embedPlaylistShortcodes('<p>[[playlist:tape]]</p>', (id) => (id === 'tape' ? pl : null));

  // Alleen de haken waar tape.js zich aan vastpakt (.post-tape, data-tape-go):
  // dat is het contract tussen markup en module. De spoelen zelf zijn decor en
  // worden hier sinds 25-8 niet meer geteld -- hoe de cassette eruitziet is
  // layout, dat hij bedienbaar is niet.
  assert.match(html, /class="post-tape"/);
  assert.match(html, /data-tape-go="back"/, 'terugspoelen');
  assert.match(html, /data-tape-go="fwd"/, 'vooruitspoelen');

  // DE KERN VAN HET IDEE: de nummers staan er als inhoud, niet als knoppen.
  // Zodra een track een speel-url draagt kun je erop prikken, en dan is het
  // geen bandje meer maar een lijst met een cassetteplaatje erboven. (Op 8-12
  // werden het knoppen, 11d55da3; op 18-12 teruggezet.)
  const lijst = html.slice(html.indexOf('<ol class="tape-tracks"'));
  assert.match(lijst, /Kant B/, 'de nummers staan er wel');
  assert.doesNotMatch(lijst, /data-pcms-track-url/, 'een aanklikbaar nummer hoort hier niet');
  assert.doesNotMatch(lijst, /<button/, 'en een knop ook niet');

  // De afspeelknop leunt wel op de bestaande speler, anders bouwen we een
  // tweede speler naast de site-speler.
  assert.match(html, /data-pcms-album-id="album-tape"/);
  assert.match(html, /data-pcms-track-url="\/a\.mp3"/);

  // En geen albumopmaak: dat was de hele reden voor een eigen vorm.
  assert.doesNotMatch(html, /class="post-album"/);
});

// Op het label alleen tekst (Robin, 23-12-2026, zoals de Rust-port): titel,
// artiest en de metaregel. De hoes blijft in de afspeelgegevens, voor de speler.
test('het cassettelabel toont geen hoes, de speler krijgt hem wel', async () => {
  const AudioEmbedService = (await import('../src/services/AudioEmbedService.js')).default;
  const pl = {
    id: 'tape', title: 'De Mixtape', artist: 'robo', kind: 'mixtape', cover: '/media/hoes.jpg',
    tracks: [{ id: 't1', title: 'Kant A', artist: 'robo', url: '/a.mp3', duration: 100, cover: '/media/hoes.jpg' }],
  };
  const html = AudioEmbedService.embedPlaylistShortcodes('<p>[[playlist:tape]]</p>', (id) => (id === 'tape' ? pl : null));
  const label = html.slice(html.indexOf('<div class="tape-label">'), html.indexOf('<ol class="tape-tracks"'));
  assert.match(label, /class="tape-title">De Mixtape</);
  assert.doesNotMatch(label, /<img|hoes\.jpg/, 'geen hoes op het label');
  assert.match(html, /hoes\.jpg/, 'de hoes zit nog in de afspeelgegevens');
});

test('de cassetteknop staat in de selectorlijst van de speler', () => {
  // DIT IS DE TEST DIE ONTBRAK. De markup-tests hierboven waren groen terwijl
  // op de knop drukken niets deed: audio-player.js kiest zijn knoppen met een
  // lijst met KLASSENAMEN, niet met een regel over data-attributen. Alle juiste
  // data-pcms-* dragen helpt dan niets.
  const speler = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
  const m = speler.match(/const PLAY_SELECTOR =\s*\n?\s*'([^']+)'/);
  assert.ok(m, 'PLAY_SELECTOR moet te vinden zijn -- is hij hernoemd, dan dekt deze test niets meer');
  assert.match(m[1], /\.tape-btn--play/,
    'zonder deze klasse doet de afspeelknop van het bandje niets');
  assert.doesNotMatch(m[1], /tape-track/,
    'een los nummer op een bandje is geen afspeelknop');
});

test('een bandje gaat als EEN object de speler in', () => {
  const speler = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
  // De stand moet vanaf het blok worden doorgegeven; zonder dit is een mixtape
  // in de speler gewoon weer een rij nummers.
  assert.match(speler, /asTape: album\.dataset\.pcmsAlbumKind === 'mixtape'/);
  // En hij moet een paginawissel overleven, anders valt de speler halverwege
  // terug op de nummertitel.
  assert.match(speler, /queue, currentIndex, albumName, tapeMode,/, 'in de sessie opslaan');
  assert.match(speler, /tapeMode = !!s\.tapeMode;/, 'en terugzetten');
  // De opgeslagen tijd is de positie BINNEN het nummer, ook in bandmodus: bij
  // herstellen begint de keten opnieuw. Slaat hij de bandteller op, dan springt
  // een hersteld bandje naar een plek die in dat nummer niet bestaat.
  assert.match(speler, /time: activeEmbed \? embedCur : trackTijd\(\)\.cur \|\| 0,/);
});

test('spoelen gaat in seconden, niet per nummer', () => {
  const mod = fs.readFileSync('src/assets/js/mod/tape.js', 'utf8');
  assert.match(mod, /seekBy\(/, 'spoelen hoort over de tijdlijn te gaan');
  // next()/prev() mag hier niet meer voorkomen als spoelgebaar: dat is een
  // playlistknop en maakt van de cassette een lijst met een plaatje.
  assert.doesNotMatch(mod, /p\.next\(\); else p\.prev\(\)/, 'de oude sprong per nummer');
});

test('een bandje loopt niet rond, aan geen van beide kanten', () => {
  const speler = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');

  // De keten mag na het laatste nummer niet nummer een er weer achter hangen.
  // Dat was de stilste van de drie: omdat het EEN doorlopende tijdlijn is merk
  // je die omloop niet eens als een trackwissel, de band gaat gewoon door.
  assert.match(speler, /if \(tapeMode && volgendeInRij > queue\.length - 1\) return;/,
    'de keten hoort te stoppen aan het eind van de band');

  // ended roept next() aan, dus zonder deze tak begint de band opnieuw.
  assert.match(speler, /if \(tapeMode && currentIndex >= queue\.length - 1\) \{ pause\(\); return; \}/,
    'aan het eind stoppen in plaats van omlopen');

  // En terugspoelen voorbij het begin levert de kop van de band op, niet het
  // laatste nummer.
  assert.match(speler, /if \(tapeMode && currentIndex === 0\) \{/,
    'aan het begin niet naar achteren omlopen');

  // Alle drie de modulo's zijn nog aanwezig voor de NIET-bandmodus: een gewone
  // playlist hoort wel te blijven rondlopen.
  assert.equal((speler.match(/% queue\.length/g) || []).length, 3,
    'de omloop van een gewone wachtrij mag niet gesneuveld zijn');
});

test('terugspoelen komt in het vorige nummer uit aan het EIND', () => {
  const speler = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
  // Zonder dit sprong terugspoelen naar de kop van het vorige nummer, en kwam
  // je nooit ergens in het midden uit -- dat is geen terugspoelen maar
  // terugspringen. Geldt voor de blob-motor; op MSE is de band een tijdlijn en
  // gaat het vanzelf goed.
  assert.match(speler, /pendingSeek = Number\.MAX_SAFE_INTEGER;/);
});

test('aan het eind van de band gaat de stream dicht', () => {
  const speler = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
  // ZONDER DIT HANGT DE BAND. Bij een MediaSource vuurt `ended` pas als de
  // stream gesloten is. Sinds een bandje niet meer rondloopt haakt de keten na
  // het laatste nummer niets meer aan, en dan bleef hij op de laatste seconde
  // staan: teller stil, isPlaying() waar, spoelen draaiend. Gemeten op dev
  // (22-8): 125,6 van 125,7 en daar bleef hij staan.
  assert.match(speler, /const laatsteVanDeBand = tapeMode && qIndex >= queue\.length - 1;/);
  assert.match(speler, /if \(\(queue\.length === 1 \|\| laatsteVanDeBand \|\| naarLater\) && ms && ms\.readyState === 'open'\)/);
});

test('de speler-UI schakelt mee in bandmodus (shaer-tmyn)', () => {
  const speler = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');

  // 1. De tracklijst blijft staan maar is geen keuzelijst: tekst in plaats van
  //    knoppen, en de klik op de lijst doet in bandmodus niets.
  assert.match(speler, /sheetQueueList\.classList\.toggle\('is-tape', tapeMode\);/);
  assert.match(speler, /document\.createElement\(tapeMode \? 'div' : 'button'\)/,
    'op een bandje zijn de nummers geen knoppen');
  assert.match(speler, /sheetQueueList\.addEventListener\('click', \(e\) => \{\s*\n\s*if \(tapeMode\) return;/,
    'zonder deze return kun je op een cassette alsnog naar nummer zeven springen');
  const css = fs.readFileSync('src/assets/css/style.css', 'utf8');
  assert.match(css, /\.audio-sheet-queue-list\.is-tape \.audio-sheet-queue-item \{\s*cursor: default;\s*pointer-events: none;/,
    'en de opmaak belooft het ook niet');

  // 2. Vorige/volgende worden terugspoelen/vooruitspoelen, op EEN plek geregeld.
  assert.match(speler, /function zetKnopStanden\(\)/);
  assert.match(speler, /'Vooruitspoelen' : 'Terugspoelen'/);
  // en vasthouden spoelt door
  assert.match(speler, /addEventListener\('pointerdown', \(\) => \{ if \(tapeMode\) startWind/);

  // 3. De spoellus staat in de speler, niet meer in de module -- anders lopen
  //    twee kopieen van dezelfde versnelling uit elkaar.
  assert.match(speler, /function startWind\(richting\)/);
  const mod = fs.readFileSync('src/assets/js/mod/tape.js', 'utf8');
  assert.doesNotMatch(mod, /VERSNELLING/, 'de versnelling hoort niet meer in de module te staan');
  assert.match(mod, /p\.startWind\(richting\)/, 'de cassette bedient de gedeelde lus');
});

test('de bandteller komt uit de trackduren, niet uit de buffer', () => {
  const speler = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
  assert.match(speler, /function bandDuur\(\)/);
  assert.match(speler, /function bandOffset\(i\)/);
  // Een som met gaten is een verzonnen getal: ontbreekt er een duur, dan valt
  // hij terug in plaats van te gokken.
  assert.match(speler, /if \(d <= 0\) return null;/);

  // En de duur moet mee in de wachtrij, anders kan de speler het niet weten.
  const embed = fs.readFileSync('src/services/AudioEmbedService.js', 'utf8');
  assert.match(embed, /duration: Number\(t\.duration\) \|\| 0,/,
    'zonder dit las de teller de lengte van wat toevallig gebufferd was');
});

// ── De balk en de teller in bandmodus (shaer-tmyn stap 4, shaer-n61s) ──
//
// Deze toets las eerst de BRON: hij zocht de oude klikhandler van de balk,
// commentaar en al. Robins 1c86995 bracht die handler onder in een gedeelde
// seekToRatio -- het gedrag bleef, de tekst ging, en de toets viel om zonder
// dat er iets stuk was. Nu draait hij de echte functies uit audio-player.js
// tegen een nagebootste speler: wat hier vastligt is wat de balk DOET.
function functie(bron, naam) {
  const begin = bron.indexOf(`function ${naam}(`);
  assert.ok(begin >= 0, `${naam} hoort in audio-player.js te staan`);
  let diepte = 0;
  for (let i = bron.indexOf('{', begin); i < bron.length; i++) {
    if (bron[i] === '{') diepte++;
    else if (bron[i] === '}' && --diepte === 0) return bron.slice(begin, i + 1);
  }
  throw new Error(`${naam}: geen einde gevonden`);
}

const spelerBron = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
const bandFuncties = ['trackTijd', 'bandDuur', 'bandOffset', 'tapeTijden', 'totalTapeDuration', 'displayTimes', 'tapeRatio',
  'bandPositie', 'naarBandPlek', 'seekTape', 'seekToRatio', 'farAge', 'farCur']
  .map((n) => functie(spelerBron, n)).join('\n');

// Een speler met precies de staat die deze functies lezen. `geladen` zegt of
// er een nummer opnieuw geladen werd, en met welke sprong erin.
function speler({ tapeMode = true, mse = true, chain = [], queue, currentIndex = 0, currentTime = 0, duration, paused = false, far = null }) {
  const audio = { currentTime, duration, paused };
  const uit = { audio, geladen: null, pendingSeek: 0, gestuurd: [] };
  const maak = new Function('uit', 'staat', `
    let { tapeMode, chain, queue, currentIndex, far } = staat;
    const FAR_SILENT = 5;
    if (far) far.line = { send: (...wat) => uit.gestuurd.push(wat) };
    const audio = uit.audio;
    let activeEmbed = null, embedDur = 0, pendingSeek = 0;
    const useMse = () => staat.mse;
    const maybeCrossBoundary = () => {}, updatePositionState = () => {}, emitUpdate = () => { uit.pendingSeek = pendingSeek; };
    const loadTrack = (index, spelen) => { uit.geladen = { index, spelen, pendingSeek }; };
    const currentSegment = () => chain.find((c) => c.qIndex === currentIndex) || null;
    ${bandFuncties}
    return { seekToRatio, displayTimes, tapeTijden, tapeRatio };
  `);
  return Object.assign(uit, maak(uit, { tapeMode, mse, chain, queue, currentIndex, far }));
}

const band = [{ duration: 100 }, { duration: 100 }, { duration: 100 }];

test('bandmodus: de balk en de teller lopen over de hele band', () => {
  const p = speler({ queue: band, currentIndex: 1, chain: [
    { qIndex: 0, start: 0, end: 100 }, { qIndex: 1, start: 100, end: 200 }, { qIndex: 2, start: 200, end: 300 },
  ], currentTime: 130 });
  assert.deepEqual(p.displayTimes(), { cur: 130, dur: 300 }, 'de teller telt door over de nummers heen');
  assert.ok(Math.abs(p.tapeRatio() - 130 / 300) < 1e-6, 'de spoelen en de balk staan op dezelfde plek');
  p.seekToRatio(0.25);
  assert.equal(p.audio.currentTime, 75, 'een kwart van de balk is een kwart van de BAND, in nummer een');
  assert.equal(p.geladen, null, 'met de hele band in de keten wordt er niets opnieuw geladen');
});

test('bandmodus: klikken op de balk gaat over de nummers heen, ook buiten de keten', () => {
  // De keten houdt maar een nummer vooruit; de balk belooft de hele band.
  const p = speler({ queue: band, currentIndex: 1, chain: [
    { qIndex: 1, start: 0, end: 100 }, { qIndex: 2, start: 100, end: 200 },
  ], currentTime: 10 });
  assert.deepEqual(p.displayTimes(), { cur: 110, dur: 300 }, 'het totaal komt uit de trackduren, niet uit wat gebufferd is');
  p.seekToRatio(0.75);   // 225 s: 25 s in nummer drie, dat al in de keten zit
  assert.equal(p.audio.currentTime, 125);
  assert.equal(p.geladen, null);
  p.seekToRatio(0.1);    // 30 s: nummer een, dat er niet meer in zit
  assert.equal(p.geladen.index, 0, 'dan wordt nummer een geladen');
  assert.equal(p.geladen.pendingSeek, 30, 'met de plek erin');
});

test('bandmodus: aan het eind van een nummer loopt de band door, aan het eind van de band stopt hij', () => {
  const spelerSrc = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
  assert.match(spelerSrc, /audio\.addEventListener\('ended', next\)/,
    'bij Blob-weergave start ended automatisch het volgende nummer');
  assert.match(spelerSrc, /if \(tapeMode && currentIndex >= queue\.length - 1\) \{ pause\(\); return; \}/,
    'na het laatste nummer van de mixtape stopt de band zonder rond te lopen');
  assert.match(spelerSrc, /maybeCrossBoundary\(\)/,
    'bij MSE loopt het afspelen gapless door naar het volgende segment');
  // Op 100% klikken is het eind van de BAND, niet van het lopende nummer.
  const p = speler({ queue: band, currentIndex: 0, chain: [
    { qIndex: 0, start: 0, end: 100 }, { qIndex: 1, start: 100, end: 200 },
  ], currentTime: 10 });
  p.seekToRatio(1);
  assert.equal(p.geladen.index, 2, 'het laatste nummer');
  assert.equal(p.geladen.pendingSeek, 99.75, 'net voor zijn eind');
});

test('een gewone wachtrij merkt er niets van: de balk is het lopende nummer', () => {
  const p = speler({ tapeMode: false, queue: band, currentIndex: 1, chain: [
    { qIndex: 0, start: 0, end: 100 }, { qIndex: 1, start: 100, end: 300 },
  ], currentTime: 150 });
  p.seekToRatio(0.25);
  assert.equal(p.audio.currentTime, 150, '25% van het lopende segment (100..300)');
  const kaal = speler({ tapeMode: false, mse: false, queue: band, duration: 80 });
  kaal.seekToRatio(0.5);
  assert.equal(kaal.audio.currentTime, 40, 'zonder keten: gewoon het audio-element');
});

test('speelt een ander venster, dan loopt de teller hier mee en gaat de klik daarheen (shaer-fz0t)', () => {
  const daar = (extra) => ({ playing: true, at: Date.now() - 2000, cur: 30, dur: 100, bandCur: 130, bandDur: 300, ratio: 130 / 300, ...extra });
  const p = speler({ queue: band, currentIndex: 1, far: daar() });
  assert.ok(Math.abs(p.displayTimes().cur - 132) < 0.2, 'twee seconden na het laatste bericht');
  assert.equal(p.displayTimes().dur, 300);
  p.seekToRatio(0.5);
  assert.deepEqual(p.gestuurd, [['seekToRatio', 0.5]]);
  assert.equal(p.geladen, null, 'hier wordt niets geladen');
  assert.equal(speler({ queue: band, far: daar({ playing: false }) }).displayTimes().cur, 130, 'stil is stil');
  assert.equal(speler({ queue: band, far: daar({ at: Date.now() - 60000 }) }).displayTimes().cur, 130, 'van wie zwijgt weten we het niet');
  assert.ok(speler({ tapeMode: false, queue: band, far: daar({ cur: 99.5 }) }).displayTimes().cur <= 100, 'niet voorbij het eind');
});

// De wachtrij veranderen terwijl het lopende nummer doorspeelt (shaer-z8fl.1). `keten`
// is wat er al in de buffer staat: past het volgende nummer daar niet meer bij, dan
// moet dat eruit. Of het zonder gat klinkt meet tools/player-windows.mjs.
function rij({ titels, tape = false, chain = [], later = [], far = null }) {
  const uit = { gestuurd: [], eruit: 0, gestart: null };
  const maak = new Function('uit', 'staat', `
    let { queue, tapeMode, later, far } = staat, currentIndex = 0, chain = [], idle = null, seeded = false, queueId = '', chainFetching = false;
    chain = staat.chain.map((i) => ({ qIndex: i, t: queue[i] }));
    const ms = null, audio = { paused: true };
    const useMse = () => true, currentSegment = () => chain[0], newQueueId = () => 'nieuw';
    const ensureNextAppended = () => {}, closeStream = () => {}, renderQueue = () => {}, savePlayerState = () => {}, emitUpdate = () => {}, preloadNext = () => {};
    const dropAhead = () => { uit.eruit++; chain = chain.slice(0, 1); };
    const setQueue = (tracks, i, opts) => { uit.gestart = tracks.map((t) => t.title); };
    ${['enqueue', 'removeFromQueue', 'changeQueue'].map((n) => functie(spelerBron, n)).join('\n')}
    return { enqueue, removeFromQueue, toon: () => queue.map((t) => t.title).join(' '), daarna: () => later.map((b) => (b.asTape ? '[' : '(') + b.tracks.map((t) => t.title).join(' ') + (b.asTape ? ']' : ')')).join(' ') };
  `);
  if (far) far.line = { send: (...wat) => uit.gestuurd.push(wat) };
  return Object.assign(uit, maak(uit, { queue: nummers(titels), tapeMode: tape, chain, later, far }));
}
const nummers = (titels) => titels.split(' ').filter(Boolean).map((title) => ({ title, url: '/' + title }));

test('toevoegen: na het lopende nummer, achter wat je al toevoegde, voor de rest', () => {
  const p = rij({ titels: 'a b c', chain: [0, 1] });
  p.enqueue(nummers('x'));
  p.enqueue(nummers('y'));
  assert.equal(p.toon(), 'a x y b c');
  assert.equal(p.eruit, 1, 'b stond al klaar in de buffer en is niet meer het volgende');
  p.enqueue(nummers('y'), { first: true });
  assert.equal(p.toon(), 'a y x b c', 'als eerste verplaatst, het verdubbelt niet');
  p.enqueue(nummers('b'));
  assert.equal(p.toon(), 'a y x b b c', 'een nummer dat al op het album staat mag gewoon nog eens');
  p.removeFromQueue(0);
  assert.equal(p.toon(), 'a y x b b c', 'het lopende nummer haal je er niet uit');
  p.removeFromQueue(2);
  assert.equal(p.toon(), 'a y b b c');
});

test('een bandje blijft heel: wat je toevoegt komt erna, en een bandje komt na de rij', () => {
  const p = rij({ titels: 'a b c', tape: true });
  p.enqueue(nummers('x'));
  p.enqueue(nummers('y'));
  p.enqueue(nummers('p q'), { albumName: 'Band', asTape: true });
  p.enqueue(nummers('z'));
  assert.equal(p.toon(), 'a b c');
  assert.equal(p.daarna(), '(x y) [p q] (z)');
  p.enqueue(nummers('z'), { first: true });
  assert.equal(p.daarna(), '(z x y) [p q]');
  p.removeFromQueue(4);
  assert.equal(p.daarna(), '(z x y)');
  const q = rij({ titels: 'a b', chain: [0, 1] });
  q.enqueue(nummers('p q'), { asTape: true });
  assert.deepEqual([q.toon(), q.daarna(), q.eruit], ['a b', '[p q]', 0]);
});

test('staat er niets, dan begint het; klinkt het elders, dan gaat het daarheen', () => {
  const p = rij({ titels: '' });
  p.enqueue(nummers('x'));
  assert.deepEqual(p.gestart, ['x']);
  p.enqueue([{ title: 'zonder adres' }]);
  assert.deepEqual(p.gestart, ['x'], 'wat niet te spelen is slaan we over');
  const q = rij({ titels: 'a b', far: {} });
  q.enqueue(nummers('x'), { first: true });
  q.removeFromQueue(1);
  assert.deepEqual(q.gestuurd, [['enqueue', nummers('x'), { first: true }], ['removeFromQueue', 1]]);
  assert.equal(q.toon(), 'a b');
});

test('bandmodus zonder bekende duren en zonder volle keten: geen verzonnen totaal', () => {
  const p = speler({ queue: [{ duration: 100 }, {}, { duration: 100 }], chain: [{ qIndex: 0, start: 0, end: 100 }], currentTime: 10 });
  assert.deepEqual(p.displayTimes(), { cur: 10, dur: 100 },
    'zonder alle duren telt de teller wat er zeker is: het lopende nummer');
  assert.deepEqual(p.tapeTijden(), { cur: 10, dur: 100 },
    'een som met gaten is een verzonnen getal; dan telt hij wat er wel zeker is');
});

test('tape.js raakt alleen post-mixtapes met data-pcms-album en niet speler-spiegels', () => {
  const mod = fs.readFileSync('src/assets/js/mod/tape.js', 'utf8');
  assert.match(mod, /TAPE_SELECTOR = '\.post-tape\[data-pcms-album\]'/,
    'speler-cassettes (#hub-sync-tape / #audio-sheet-tape) mogen niet elke 200ms door tape.js worden gereset');
  assert.doesNotMatch(mod, /querySelectorAll\('\.post-tape'\)/,
    'brede .post-tape selector overschrijft #hub-sync-tape en #audio-sheet-tape');
  assert.match(mod, /if \(p\.isTape && !p\.isTape\(\)\) return -1;/,
    'buiten bandmodus hoort een post-cassette nooit mee te draaien');
});

test('cassettespoelen draaien rond (0,0) in translate-groepen zonder fragiele inline transform-origin', () => {
  for (const file of [
    'src/services/AudioEmbedService.js',
    'src/views/partials/hub-player-pane.ejs',
    'src/assets/js/audio-player.js',
  ]) {
    const src = fs.readFileSync(file, 'utf8');
    assert.match(src, /<g transform="translate\(118 132\)">\s*<g class="tape-reel tape-reel--left">/, `${file}: linkerspoel gecentreerd`);
    assert.match(src, /<g transform="translate\(222 132\)">\s*<g class="tape-reel tape-reel--right">/, `${file}: rechterspoel gecentreerd`);
    assert.doesNotMatch(src, /tape-reel[^>]*transform-origin:/, `${file}: geen inline px transform-origin op spoel`);
  }
  const css = fs.readFileSync('src/assets/css/style.css', 'utf8');
  assert.match(css, /\.tape-reel\s*\{[^}]*transform-origin:\s*0 0;/s);
  assert.match(css, /\.post-tape\.is-playing \.tape-reel\s*\{\s*animation-play-state:\s*running;\s*\}/);
});

test('nummerwissel ruimt oude keten, spoeler en audio direct op voor het laden', () => {
  const speler = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
  const loadFn = functie(speler, 'loadTrack');
  const cleanIdx = loadFn.indexOf('teardownChain()');
  const emitIdx = loadFn.indexOf('emitUpdate()');
  assert.ok(cleanIdx > 0 && cleanIdx < emitIdx,
    'teardownChain() hoort voor emitUpdate() te draaien zodat oude voortgang de nieuwe cassette niet vervuilt');
  assert.match(loadFn, /stopWind\(true\)/, 'actief spoelen stopt direct bij nummerwissel');
});

test('tapeRatio plaatst de spoelen en de balk op de juiste plek in de band (met en zonder duren)', () => {
  // Met bekende duren: nummer 3 van 4 (offset 200/400 = 0.5), halverwege nummer 3 (+50 = 250/400 = 0.625).
  const vier = [{ duration: 100 }, { duration: 100 }, { duration: 100 }, { duration: 100 }];
  const pBekendStart = speler({ queue: vier, currentIndex: 2, chain: [], currentTime: 0 });
  assert.equal(pBekendStart.tapeRatio(), 0.5);
  const pBekendMidden = speler({ queue: vier, currentIndex: 2, chain: [{ qIndex: 2, start: 0, end: 100 }], currentTime: 50 });
  assert.equal(pBekendMidden.tapeRatio(), 0.625);

  // Zonder duren in metadata (bijv. Fediverse-mixtape): aan het begin van nummer 4 van 4 is 0.75 (niet 0.0!).
  const onbekend = [{}, {}, {}, {}];
  const pLaden = speler({ queue: onbekend, currentIndex: 3, chain: [], currentTime: 0 });
  assert.equal(pLaden.tapeRatio(), 0.75, 'aan het begin van nummer 4/4 hoort de band op 75% te staan');
  const pHalverwege = speler({ queue: onbekend, currentIndex: 3, chain: [{ qIndex: 3, start: 0, end: 200 }], currentTime: 100 });
  assert.equal(pHalverwege.tapeRatio(), 0.875, 'halverwege nummer 4/4 hoort de band op 87.5% te staan');
  const pTerug = speler({ queue: onbekend, currentIndex: 0, chain: [{ qIndex: 0, start: 0, end: 200 }], currentTime: 0 });
  assert.equal(pTerug.tapeRatio(), 0, 'terug op nummer 1/4 begint de band weer op 0%');
});

test('ook in de Hub, de Fediverse-feed en de zijbalk-wachtrij kies je op een bandje geen nummer', () => {
  const hubEjs = fs.readFileSync('src/views/partials/dashboard-hub.ejs', 'utf8');
  const tlEjs = fs.readFileSync('src/views/partials/tl-item.ejs', 'utf8');
  for (const [naam, src] of [['Hub', hubEjs], ['Fediverse-feed', tlEjs]]) {
    const tape = src.slice(src.indexOf('data-album-kind="mixtape"'));
    const lijst = tape.slice(0, tape.indexOf('</ol>'));
    assert.match(lijst, /pat-static/, `${naam}: de nummers van een bandje zijn tekst`);
    assert.doesNotMatch(lijst, /data-hub-play/, `${naam}: en geen afspeelknoppen`);
  }
  const fdJs = fs.readFileSync('src/assets/js/mod/fediverse-dashboard.js', 'utf8');
  assert.match(fdJs, /if \(li && p && !p\.isTape\(\)\)/, 'de zijbalk-wachtrij springt niet in bandmodus');
  const css = fs.readFileSync('src/assets/css/fediverse-dashboard.css', 'utf8');
  assert.match(css, /\.hub-sync-queue\.is-tape li \{ cursor: default; \}/);
});

test('mobiele full-screen speler: knoppen in een gewone wachtrij, geen blijvende wind-stand, en iOS seekt over de band', () => {
  const spelerSrc = fs.readFileSync('src/assets/js/audio-player.js', 'utf8');
  assert.match(spelerSrc, /btn\.className = 'audio-sheet-queue-btn'/,
    'mobiele queue-items van een gewone wachtrij zijn echte knoppen voor betrouwbare touch-invoer');
  assert.match(spelerSrc, /sheetQueueList\.addEventListener\('click'/,
    'gedelegeerde klikhandler op sheetQueueList');
  assert.match(spelerSrc, /document\.addEventListener\('pointerup', \(\) => stopWind\(\)\)/,
    'pointerup mag geen PointerEvent als silent-vlag aan stopWind doorgeven');
  assert.match(spelerSrc, /if \(silent !== true\) emitUpdate\(\)/,
    'alleen expliciet silent === true onderdrukt emitUpdate');
  assert.match(spelerSrc, /el\.style\.r = val \+ 'px'/,
    'WebKit/iOS Safari krijgt zowel r-attribuut als style.r voor betrouwbare repaint');

  // iOS Safari (geen MSE) en geen duren in de metadata: de balk is nog steeds
  // de band. Onbekende nummers wegen als het bekende (Robins weging), dus vier
  // nummers van 200 s: 30% is 40 s in nummer twee, 75% het begin van nummer vier.
  const onbekend = [{}, {}, {}, {}];
  const pIos = speler({ mse: false, queue: onbekend, currentIndex: 1, currentTime: 10, duration: 200, paused: false });
  pIos.seekToRatio(0.3);
  assert.equal(pIos.audio.currentTime, 40, 'binnen nummer twee: gewoon verzetten');
  assert.equal(pIos.geladen, null);
  pIos.seekToRatio(0.75);
  assert.equal(pIos.geladen.index, 3, 'verderop op de band: dat nummer laden');
  assert.equal(pIos.tapeRatio(), (200 + 40) / 800, 'de spoelen staan waar de balk staat');
});
