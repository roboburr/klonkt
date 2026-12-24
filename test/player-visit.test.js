// Op bezoek bij een andere Klonkt met je eigen speler (shaer-z8fl.2): het kaartje in de
// link, en wat de pagina daar van thuis aanneemt. Hoe het klinkt meet tools/player-windows.mjs.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import ejs from 'ejs';
import { isKlonkt } from '../src/services/cirkel-card.js';

const read = (name) => fs.readFileSync(new URL(`../src/assets/js/${name}.js`, import.meta.url), 'utf8');
const sources = [read('player-room'), read('player-visit')];

function page(address, { referrer = '', store = {} } = {}) {
  const location = Object.assign(new URL(address), {});
  const on = {}, sockets = [], notes = [], posted = [], ran = {};
  const listen = (where) => (type, fn) => { (on[where + type] ||= []).push(fn); };
  const window = { addEventListener: listen('window '), dispatchEvent: (e) => notes.push(e.detail), pcmsAudioPlayer: { listenHere: (x) => { ran.here = x; } } };
  const context = {
    window, URL, URLSearchParams, Math, Date, JSON, Uint8Array, clearTimeout,
    setTimeout: (fn, ms) => { (ran.timers ||= []).push([ms, fn]); return ran.timers.length; },
    crypto: globalThis.crypto, navigator: { userAgent: 'Firefox/1 Mac', maxTouchPoints: 0 },
    CustomEvent: class { constructor(type, o) { this.detail = o.detail; } },
    location: { get hash() { return location.hash; }, host: location.host, origin: location.origin, protocol: location.protocol, pathname: location.pathname, search: location.search },
    history: { state: null, replaceState: (s, t, to) => { location.href = new URL(to, location).href; } },
    document: { referrer, hidden: false, documentElement: { lang: 'nl' }, addEventListener: listen('document ') },
    localStorage: { getItem: (k) => store[k] ?? null, setItem: (k, v) => { store[k] = v; }, removeItem: (k) => { delete store[k]; } },
    fetch: (url, o) => { posted.push([url, Object.fromEntries(o.body)]); return Promise.resolve(); },
    WebSocket: class { constructor(url) { this.url = url; this.sent = []; this.readyState = 1; sockets.push(this); } send(m) { this.sent.push(JSON.parse(m)); } close() { this.onclose({ code: 1000 }); } },
  };
  for (const s of sources) vm.runInNewContext(s, context);
  const saved = () => JSON.parse(store['klonkt-player-visit'] || 'null');
  return { visit: window.pcmsPlayerVisit, location, sockets, notes, posted, on, ran, saved, store };
}
const plain = (x) => JSON.parse(JSON.stringify(x));
const LINK = 'https://elders.test/liedjes#klonkt-player=thuis.test~kaartje';

test('het kaartje gaat uit het adres en in de opslag van deze site', () => {
  const p = page(LINK, { referrer: 'https://thuis.test/' });
  assert.equal(p.location.href, 'https://elders.test/liedjes');
  assert.deepEqual(p.saved(), { home: 'thuis.test', ticket: 'kaartje', key: '' });
  assert.equal(p.visit.home(), 'thuis.test');
  assert.equal(page('https://elders.test/liedjes#track-3').location.hash, '#track-3', 'een gewoon anker blijft staan');
});

test('een link van een derde, of een raar adres, doet niets', () => {
  assert.equal(page(LINK, { referrer: 'https://dief.test/' }).visit.home(), '');
  assert.equal(page(LINK, { referrer: '' }).visit.home(), 'thuis.test', 'een web-app opent links zonder afzender');
  for (const bad of ['thuis.test/pad~x', 'a@thuis.test~x', 'thuis.test', '~x', 'elders.test~x']) {
    const p = page('https://elders.test/#klonkt-player=' + bad);
    assert.equal(p.visit.home(), '', bad);
    assert.equal(p.location.hash, '', 'en het verdwijnt wel uit het adres');
  }
});

test('de lijn: eerst het kaartje, daarna de sleutel, en weg als het voorbij is', () => {
  const p = page(LINK), heard = [];
  let gone = 0;
  const line = p.visit.line({ hear: (m) => heard.push(plain(m)), down() {}, gone: () => { gone++; } });
  assert.ok(p.visit.fresh());
  line.up();
  const [ws] = p.sockets;
  assert.equal(ws.url, 'wss://thuis.test/ws/player/visit', 'zonder kaartje in het adres');
  ws.onopen();
  assert.deepEqual(ws.sent, [{ ticket: 'kaartje' }]);
  assert.ok(!p.visit.fresh(), 'een kaartje gebruik je een keer');
  ws.onmessage({ data: JSON.stringify({ t: 'key', key: 'k.1.x' }) });
  ws.onmessage({ data: JSON.stringify({ t: 'room', id: 'home', you: true }) });
  assert.deepEqual(heard, [{ t: 'room', id: 'home', name: 'thuis.test', you: false }], 'hier is nooit de kamer');
  ws.onclose({ code: 1006 });
  p.ran.timers.at(-1)[1]();
  p.sockets[1].onopen();
  assert.deepEqual(p.sockets[1].sent, [{ key: 'k.1.x' }]);
  p.sockets[1].onclose({ code: 1008 });
  assert.equal(gone, 1);
  assert.equal(p.saved(), null, 'de kamer is dicht, dus de sleutel weg');
});

test('van thuis komt alleen een titel; hoes en adres zijn van deze pagina', () => {
  const p = page(LINK), heard = [];
  const line = p.visit.line({ hear: (m) => heard.push(plain(m)), down() {}, gone() {} });
  line.up();
  const state = (track) => { p.sockets[0].onmessage({ data: JSON.stringify({ t: 'state', s: { qid: 'q:0', playing: true, cur: 'x', queue: [track] } }) }); return heard.at(-1).s; };
  const evil = state({ title: 'Vreemd', url: 'https://dief.test/x', cover: 'https://dief.test/x.png', postUrl: 'javascript:alert(1)', embed: {} });
  assert.deepEqual(evil.queue, [{ title: 'Vreemd' }]);
  assert.equal(evil.cur, 0);
  assert.deepEqual(state({ title: '' }).queue, [{ title: 'Je eigen speler' }], 'wat hier niet vandaan komt heeft geen naam');
  const long = 'Een heel lange titel '.repeat(6).trim();
  p.visit.asked([{ title: 'Een', url: '/1', cover: '/c.png' }, { title: long, url: '/2' }], 0, {});
  assert.deepEqual(state({ title: 'Een' }).queue, [{ title: 'Een', url: '/1', cover: '/c.png' }]);
  assert.equal(state({ title: long.slice(0, 60) + '…' }).queue[0].url, '/2');
});

test('kan thuis het niet, dan staat dat er, met een knop om hier te luisteren', () => {
  const p = page(LINK);
  p.visit.asked([{ title: 'Een', url: '/1' }], 0, { at: 4 });
  assert.equal(p.notes.at(-1).text, 'Speelt in je speler op thuis.test');
  p.visit.refuse('not_allowed');
  assert.equal(p.notes.at(-1).text, 'Op thuis.test mag muziek van elders niet');
  p.notes.at(-1).run();
  assert.deepEqual(plain(p.ran.here), { at: 4, tracks: [{ title: 'Een', url: '/1' }], index: 0 });
  const n = p.notes.length;
  p.visit.asked([{ title: 'Een', url: '/1' }], 0, {}, true);
  assert.equal(p.notes.length, n, 'de wachtrij meldt zich al zelf');
});

test('vertrekken: alleen een klik op een Klonkt-link, en alleen met een kamer', () => {
  const p = page('https://thuis.test/cirkel');
  let room = false;
  p.visit.lend(() => room);
  const click = (href, o = {}) => {
    let now = href;
    const u = new URL(href);
    const a = { hash: u.hash, protocol: u.protocol, origin: u.origin, href: u.href, getAttribute: () => now, setAttribute: (k, v) => { now = v; } };
    p.on['document click'][0]({ type: 'click', button: 0, target: { closest: (s) => (s === 'a[data-klonkt]' && o.klonkt !== false ? a : null) } });
    const went = now;
    p.ran.timers?.at(-1)[1]();
    assert.equal(now, href, 'daarna is de link weer gewoon');
    return went;
  };
  assert.equal(click('https://elders.test'), 'https://elders.test', 'geen kamer');
  room = true;
  assert.equal(click('https://elders.test/x', { klonkt: false }), 'https://elders.test/x');
  assert.equal(click('https://elders.test/x#track-1'), 'https://elders.test/x#track-1');
  assert.equal(click('https://thuis.test/x'), 'https://thuis.test/x');
  assert.deepEqual(p.posted, []);
  const m = /^https:\/\/elders\.test\/#klonkt-player=thuis\.test~([0-9a-f]{40})$/.exec(click('https://elders.test'));
  assert.ok(m);
  assert.deepEqual(p.posted, [['/player/lend', { site: 'https://elders.test', ticket: m[1] }]]);
});

test('welke links naar een Klonkt gaan', () => {
  for (const id of ['https://boiert.eu/ap/users/boiert', 'https://boiert.eu/ap/notes/abc-1']) assert.ok(isKlonkt(id), id);
  for (const id of ['https://mastodon.test/users/x', 'https://mastodon.test/ap/users/116', 'https://x.test/ap/notes/', '', null]) assert.ok(!isKlonkt(id), String(id));
});

test('de link naar het origineel in de Krant krijgt het merk alleen bij een Klonkt', async () => {
  const file = new URL('../src/views/partials/tl-actions.ejs', import.meta.url).pathname;
  const link = async (note) => /<a class="tl-act tl-act-open"[^>]*>/.exec(await ejs.renderFile(file, { note, url: 'https://x.test/post', author: '', liked: false, boosted: false, mutate: false, t: (k) => k, isKlonkt }))[0];
  assert.match(await link('https://x.test/ap/notes/1'), / data-klonkt /);
  assert.doesNotMatch(await link('https://x.test/users/a/statuses/1'), /data-klonkt/);
});
