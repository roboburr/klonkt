// Kijkers die een openbare video aan elkaar doorgeven (shaer-3y5a.3).
//
// Drie treden, en elke trede werkt zonder de volgende:
//   1. het bestand   <video src> zoals hij op de pagina staat
//   2. in stukken    dezelfde video, in stukken van de server, zodat we ze HEBBEN
//   3. samen         pas als er nog iemand kijkt: verbinden, en kijkers eerst
// Gaat er iets mis, ook halverwege, dan is het weer trede 1.
//
// Alles staat in de pagina zelf; de service worker brengt alleen bytes naar
// <video> (server.js, /sw.js), want zonder hem kan dat niet.
//
// LEUNT OP INTERNE DELEN VAN WEBTORRENT, en daarom ligt de versie vast (en in
// een toets): peerPieces, _update, _updateWireInterest, en van de zoeker
// _announce, _trackerOpts, _createTracker en _onTrackerPeer. Een nieuwe versie
// betekent test/video-share.test.js en tools/video-meet.mjs opnieuw draaien.
const LIB = '/assets/vendor/webtorrent.min.js?v=3.0.21';

const AHEAD = 30;                    // seconden vooruit die we ophalen
const MEETING = 10;                  // zolang we nog verbinden: de rest komt straks misschien van een ander
const URGENT = 4;                    // zo dichtbij: niet wachten op een kijker, de server
const MAX_BYTES = 1024 ** 3;         // groter bewaren we niet in de browser van een bezoeker
const ASK = 5000;                    // hoe vaak we vragen of er nog iemand kijkt
const CHOICE = 'klonkt.video.share'; // 'off' = deze bezoeker doet niet mee

const wants = () => { try { return localStorage.getItem(CHOICE) !== 'off'; } catch { return true; } };
const choose = (on) => { try { if (on) localStorage.removeItem(CHOICE); else localStorage.setItem(CHOICE, 'off'); } catch { /* dan alleen deze keer */ } };
const random = (n) => [...crypto.getRandomValues(new Uint8Array(n))].map((b) => b.toString(16).padStart(2, '0')).join('');
const me = random(10);               // alleen voor 'kijkt er nog iemand'; elke pagina een nieuw nummer
const noteOf = (video) => (video.nextElementSibling?.classList.contains('video-share') ? video.nextElementSibling : null);

/** Alleen als de browser alles heeft wat nodig is; anders laten we de video met rust. */
async function able(bytes) {
  if (!('serviceWorker' in navigator) || typeof RTCPeerConnection === 'undefined' || navigator.connection?.saveData) return false;
  if (!navigator.locks || !navigator.storage?.getDirectory || bytes > MAX_BYTES) return false;
  await navigator.storage.getDirectory();                         // gooit in een prive-venster
  const { quota = 0, usage = 0 } = await navigator.storage.estimate();
  if ((quota - usage) * 0.4 < bytes) return false;
  // Bij een eerste bezoek neemt de service worker de pagina even later over. Na
  // hard herladen doet hij dat niet, en dan blijft het bij het bestand.
  if (!navigator.serviceWorker.controller) await Promise.race([
    new Promise((r) => { navigator.serviceWorker.addEventListener('controllerchange', r, { once: true }); }),
    new Promise((r) => { setTimeout(r, 3000); }),
  ]);
  return !!navigator.serviceWorker.controller;
}

// ── Wat er in de browser blijft staan ─────────────────────────────
//
// De stukken komen op de schijf van de bezoeker. We houden er een: wie een
// volgende video start ruimt de vorige op, en de service worker veegt na een dag
// de laatste weg. Wat een ander tabblad nu afspeelt blijft staan (het slot).
const LOCK = 'klonkt-video:';
function hold(name) { return new Promise((held) => { navigator.locks.request(LOCK + name, { mode: 'shared' }, () => new Promise((release) => held(release))); }); }
async function clearOthers(keep) {
  const root = await navigator.storage.getDirectory();
  const busy = new Set((await navigator.locks.query()).held.map((l) => l.name));
  for await (const name of root.keys()) {
    if (name !== keep && !busy.has(LOCK + name)) await root.removeEntry(name, { recursive: true }).catch(() => { /* net in gebruik */ });
  }
}

let client;
async function getClient(onError) {
  const [{ default: WebTorrent }, controller] = await Promise.all([import(LIB), navigator.serviceWorker.ready]);
  if (!client || client.destroyed) {
    // Geen tracker, geen DHT: nog niemand hoort dat we er zijn.
    client = new WebTorrent({ tracker: false, dht: false, lsd: false, utPex: false });
    client.createServer({ controller });
  }
  client.on('error', onError);
  return client;
}

const active = new Map();   // <video> -> { joined() }

async function share(video) {
  const id = video.dataset.share;
  const plain = video.currentSrc || video.src;
  let torrent, release, timer, dead = false, samen = false;
  active.set(video, { joined: () => samen });

  /** Terug naar het bestand; `why` alleen als de kijker aan het kijken was. */
  function stop({ restore = true } = {}) {
    if (dead) return;
    dead = true;
    clearInterval(timer);
    active.delete(video);
    video.removeEventListener('error', onVideoError);
    if (samen) ask(true);
    if (restore && video.src.includes('/webtorrent/')) {
      const { currentTime, paused } = video;
      video.src = plain;
      video.currentTime = currentTime;
      if (!paused) video.play().catch(() => { /* de kijker drukt zelf nog eens */ });
    }
    torrent?.destroy({ destroyStore: false });
    client?.off?.('error', stop);
    release?.();
    delete video.dataset.shareState;
    show(video);
  }
  // De stroom loopt via de service worker. Doet die niet mee (hard herladen), dan
  // meldt <video> een fout.
  const onVideoError = () => { if (video.src.includes('/webtorrent/')) stop(); };

  try {
    if (!await able(Number(video.dataset.shareBytes))) return stop();
    const answer = await fetch(`/media/video/${id}.mp4.torrent`);
    if (!answer.ok) return stop();
    const bytes = new Uint8Array(await answer.arrayBuffer());
    const wt = await getClient(stop);
    if (dead || !video.isConnected || !video.paused || video.currentTime > 0) return stop();
    torrent = await new Promise((ready, fail) => {
      const t = wt.add(bytes, { deselect: true, maxWebConns: 2 }, ready);
      t.once('error', fail);
    });
    const folder = `${torrent.name} - ${torrent.infoHash.slice(0, 8)}`;
    release = await hold(folder);
    clearOthers(folder).catch(() => { /* volgende keer */ });
    // Op play gedrukt terwijl wij bezig waren: dan speelt het bestand al, en dat blijft zo.
    if (dead || !video.isConnected || !video.paused || video.currentTime > 0) return stop();
  } catch { return stop(); }

  video.addEventListener('error', onVideoError);
  const isServer = (wire) => wire.type === 'webSeed';
  const peers = () => torrent.wires.filter((w) => !isServer(w));

  // ── Het venster ────────────────────────────────────────────────
  //
  // Voor WebTorrent heeft de server altijd alles, en de browser leest zo ver
  // vooruit als hij kan: dan komt alles van de server voor een kijker iets kan
  // geven. Wij laten de server alleen aanbieden wat STRAKS nodig is, of wat nog
  // niemand heeft. Wie alleen kijkt haalt zo ook niet meer op dan hij gaat zien.
  let started = false, extra = 0, seed = null, meetingUntil = 0;
  function slide() {
    if (dead || !seed || seed.destroyed || !torrent.pieces.length) return;
    const n = torrent.pieces.length;
    const length = video.duration || Number(video.dataset.shareSeconds) || 600;
    const piece = (t) => Math.floor(Math.min(torrent.length - 1, (t / length) * torrent.length) / torrent.pieceLength);
    const neighbours = [...new Map(peers().filter((w) => w.peerId).map((w) => [w.peerId, w])).values()];
    const speed = Math.max(1, video.playbackRate);
    const ahead = Date.now() < meetingUntil && !neighbours.length ? MEETING : AHEAD;
    const from = Math.max(0, piece(video.currentTime) - 2);
    const to = Math.min(n - 1, piece(video.currentTime + ahead * speed + extra) + 2);
    const urgent = Math.min(n - 1, piece(video.currentTime + URGENT * speed + extra) + 1);
    // Heeft nog niemand het, dan verdelen we: ieder haalt een ander deel op.
    const order = [client.peerId, ...neighbours.map((w) => w.peerId)].sort();
    const mine = order.indexOf(client.peerId);
    let fresh = false;
    for (let i = 0; i < n; i++) {
      const wanted = i <= 1 || (started && i >= from && i <= to);
      const offer = wanted && (i <= urgent || (!neighbours.some((w) => w.peerPieces.get(i)) && i % order.length === mine));
      if (seed.peerPieces.get(i) !== offer) { seed.peerPieces.set(i, offer); fresh ||= offer; }
    }
    seed.isSeeder = false;
    if (fresh) { torrent._updateWireInterest(seed); torrent._update(); }
  }
  const since = new Map();
  function onWire(wire) {
    if (isServer(wire)) { seed = wire; wire.on('bitfield', slide); return slide(); }
    // Onder een nieuw nummer kun je je eigen oude lijn tegenkomen: dat is geen kijker.
    if (wire.peerId === client.peerId) return wire.destroy();
    // Dezelfde kijker langs een nieuwe weg (van wifi naar 5G): de oude is dood. Vlak
    // na elkaar kloppen ze bij elkaar aan; dan mogen er even twee zijn, anders gooit
    // ieder een andere weg en houdt niemand iets over.
    const now = Date.now();
    since.set(wire, now);
    for (const w of peers()) if (w !== wire && w.peerId === wire.peerId && now - (since.get(w) || 0) > 5000) w.destroy();
  }
  torrent.wires.forEach(onWire);
  torrent.on('wire', onWire);
  torrent.on('warning', () => { /* een tracker die even weg is; zie keepLine */ });
  video.addEventListener('waiting', () => { extra = Math.min(extra + 8, 40); slide(); });
  video.addEventListener('playing', () => { extra = Math.max(0, extra - 4); });
  video.addEventListener('seeking', slide);

  // ── Samen ──────────────────────────────────────────────────────
  const discovery = torrent.discovery;
  // WebTorrent houdt kijkers uit elkaar op hun nummer bij de tracker, en negeert wie
  // hij al heeft -- ook over een dode lijn. Elke verbinding krijgt een eigen label.
  let label = 0;
  discovery._onTrackerPeer = (peer) => { peer.id = `${peer.id || 'kijker'}#${++label}`; discovery.emit('peer', peer, 'tracker'); };
  function openLine() {
    try { discovery.tracker?.destroy(); } catch { /* was al weg */ }
    // Elke lijn een nieuw nummer, om dezelfde reden.
    discovery.peerId = random(20);
    discovery.tracker = discovery._createTracker();
  }
  function join(stun) {
    samen = true;
    discovery._announce = [`${location.origin.replace(/^http/, 'ws')}/tracker`];
    // Zonder dit vraagt WebTorrent Google en Twilio wie jij bent.
    discovery._trackerOpts = { rtcConfig: { iceServers: stun ? [{ urls: stun }] : [] } };
    openLine();
    show(video);
  }
  function unjoin() {
    samen = false;
    try { discovery.tracker?.destroy(); } catch { /* was al weg */ }
    discovery.tracker = null;
    peers().forEach((w) => w.destroy());
    show(video);
  }
  // Valt de tracker weg (telefoon op slot, ander netwerk), dan wacht WebTorrent tot
  // VIJF MINUTEN voor hij het weer probeert. Wij doen het meteen als de pagina
  // terug is, en anders na 2, 4, 8 ... hooguit 30 seconden.
  let wait = 0, retryAt = 0;
  function keepLine(now) {
    if (!samen) return;
    const line = discovery.tracker?._trackers?.[0];
    if (line?.socket?.connected && !line.reconnecting) { wait = 0; return; }
    const t = Date.now();
    if (!wait) { wait = 2000; retryAt = t + wait; if (!now) return; }
    if (now || t >= retryAt) { wait = Math.min(wait * 2, 30000); retryAt = t + wait; openLine(); }
  }
  // Er kijken anderen en toch is niemand verbonden: opnieuw kloppen, steeds rustiger.
  let aloneSince = 0, patience = 8000;
  function knock(others) {
    if (!samen || !others || peers().length) { aloneSince = 0; if (peers().length) patience = 8000; return; }
    aloneSince ||= Date.now();
    if (Date.now() - aloneSince > patience) { aloneSince = Date.now(); patience = Math.min(patience * 2, 60000); openLine(); }
  }
  let asked = 0;
  async function ask(bye) {
    asked = Date.now();
    const r = await fetch(`/media/video/${id}.mp4.viewers?me=${me}${bye ? '&bye=1' : ''}`, { cache: 'no-store', keepalive: !!bye }).catch(() => null);
    if (bye || dead || !r) return;
    if (r.status === 404) { if (samen) unjoin(); return; }        // mag niet meer gedeeld worden
    if (!r.ok) return;
    const { others, stun } = await r.json();
    if (others && !samen && wants()) { meetingUntil = Date.now() + 5000; join(stun); }
    if (!others) meetingUntil = 0;
    knock(others);
  }

  const seen = new Map();
  timer = setInterval(() => {
    if (!video.isConnected) return stop({ restore: false });      // weggenavigeerd
    slide();
    keepLine();
    if (started && Date.now() - asked >= ASK && wants()) ask();
    const uniek = new Set(peers().map((w) => w.peerId)).size;
    const van = { server: 0, peers: 0 };
    for (const w of torrent.wires) seen.set(w, w.downloaded);
    for (const [w, bytes] of seen) van[isServer(w) ? 'server' : 'peers'] += bytes;
    video.dataset.shareState = JSON.stringify({ samen, met: uniek, ...van, gegeven: torrent.uploaded });
  }, 500);
  const back = () => { if (!document.hidden) setTimeout(() => { if (!dead) keepLine(true); }, 300); };
  document.addEventListener('visibilitychange', back);
  for (const e of ['pageshow', 'online']) window.addEventListener(e, back);
  window.addEventListener('pagehide', () => { if (samen) ask(true); });

  video.addEventListener('play', () => {
    // Het antwoord op 'kijkt er nog iemand?' is er zo; tot dan niet te ver vooruit.
    if (!started && wants()) meetingUntil = Date.now() + 1500;
    started = true;
    slide(); show(video);
    if (wants()) ask();
  });
  video.addEventListener('klonkt:share', () => { if (wants()) { if (started) ask(); } else if (samen) { ask(true); unjoin(); } else show(video); });
  video.src = torrent.files[0].streamURL;
  slide();
}

/** Wat de kijker ziet: dat hij samen kijkt en wat dat betekent, of dat hij niet meedoet. */
function show(video) {
  const note = noteOf(video);
  if (!note) return;
  const on = note.querySelector('[data-share-on]');
  const off = note.querySelector('[data-share-off]');
  const refused = !wants() && active.has(video) && !video.paused;
  off.hidden = !refused;
  on.hidden = refused || !active.get(video)?.joined();
  note.hidden = on.hidden && off.hidden;
}

const near = typeof IntersectionObserver === 'undefined' ? null : new IntersectionObserver((entries) => {
  for (const { isIntersecting, target } of entries) {
    if (!isIntersecting) continue;
    near.unobserve(target);
    if (!active.has(target) && target.paused && !target.currentTime) share(target);
  }
}, { rootMargin: '200px' });

function scan() { if (near) for (const v of document.querySelectorAll('video[data-share]')) if (!v.dataset.shareSeen) { v.dataset.shareSeen = '1'; near.observe(v); } }

export function init() {
  scan();
  if (window.__videoShareWired) return;
  window.__videoShareWired = true;
  document.body.addEventListener('htmx:load', scan);
  document.addEventListener('click', (e) => {
    const button = e.target.closest?.('[data-share-choice]');
    if (!button) return;
    choose(button.dataset.shareChoice === 'on');
    for (const video of active.keys()) video.dispatchEvent(new Event('klonkt:share'));
  });
}
