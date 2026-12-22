import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';

const source = readFileSync(new URL('../../src/assets/js/rust-video-av1.js', import.meta.url), 'utf8');
const origin = 'https://klonkt.test';
const settle = () => new Promise(resolve => setImmediate(resolve));
const variant = { ok: true, headers: new Headers({ 'Content-Type': 'video/mp4', 'X-Klonkt-Video-Codec': 'av1' }) };
const original = { ok: true, headers: new Headers({ 'Content-Type': 'video/mp4' }) };
const missing = { ok: false, headers: new Headers() };

// Een minimale video/observer om bronwissels en de reacties op HEAD te toetsen.
class Video {
  constructor(src) {
    this.src = src;
    this.isConnected = true;
    this.srcObject = null;
    this.paused = true;
    this.seeking = false;
    this.currentTime = 0;
    this.played = { length: 0 };
    this.duration = 100;
    this.listeners = new Map();
  }
  getAttribute() { return this.src; }
  setAttribute(_name, value) { this.src = value; this.changed?.(); }
  addEventListener(name, fn) { this.listeners.set(name, fn); }
  removeEventListener(name, fn) { if (this.listeners.get(name) === fn) this.listeners.delete(name); }
  emit(name) {
    const fn = this.listeners.get(name);
    this.listeners.delete(name);
    fn?.();
  }
  play() { this.paused = false; return Promise.resolve(); }
}

function run(videos, { support = 'probably', response = () => variant } = {}) {
  const requests = [];
  let observe;
  const document = {
    baseURI: origin + '/',
    createElement() { return { canPlayType(codec) { assert.match(codec, /av01.*mp4a\.40\.2/); return support; } }; },
    querySelectorAll() { return videos; },
  };
  function insert(video) {
    video.changed = () => observe?.([{ type: 'attributes', target: video }]);
    observe?.([{ type: 'childList', addedNodes: [video] }]);
  }
  runInNewContext(source, {
    document, location: { origin }, HTMLVideoElement: Video, URL, AbortController, setTimeout, clearTimeout,
    MutationObserver: class { constructor(cb) { observe = cb; } observe() {} },
    fetch: async (url, options) => { requests.push({ url, options }); return response(url); },
  });
  videos.forEach(insert);
  return { requests, insert };
}

test('AV1 zo nodig één keer opvragen voor lokale uploads; externe video blijft gelijk', async () => {
  const first = new Video('/media/v.mp4?ver=2#t=0');
  const second = new Video(origin + '/media/v.mp4?ver=2');
  const remote = new Video('https://remote.test/media/v.mp4');
  const hub = new Video('/hub/audio?post=x&track=1');
  const news = new Video('/news/media?note=x&track=1');
  const likesMedia = new Video('/media-other/v.mp4');
  const active = new Video('/media/active.mp4'); active.paused = false;
  const { requests } = run([first, second, remote, hub, news, likesMedia, active]);
  await settle();
  assert.equal(requests.length, 1);
  assert.equal(requests[0].url, origin + '/media/v.mp4?ver=2&av1=1');
  assert.equal(requests[0].options.method, 'HEAD');
  assert.equal(requests[0].options.redirect, 'error');
  assert.equal(first.src, origin + '/media/v.mp4?ver=2&av1=1#t=0');
  assert.equal(second.src, origin + '/media/v.mp4?ver=2&av1=1');
  assert.equal(remote.src, 'https://remote.test/media/v.mp4');
  assert.equal(hub.src, '/hub/audio?post=x&track=1');
  assert.equal(news.src, '/news/media?note=x&track=1');
  assert.equal(likesMedia.src, '/media-other/v.mp4');
  assert.equal(active.src, '/media/active.mp4');
});

test('geen AV1-ondersteuning betekent geen HEAD of bronwissel', async () => {
  const video = new Video('/media/a.mp4');
  const { requests } = run([video], { support: '' });
  await settle();
  assert.equal(requests.length, 0);
  assert.equal(video.src, '/media/a.mp4');
});

test('ontbrekende variant of antwoord zonder codec-header laat het origineel staan', async () => {
  const notReady = new Video('/media/late.mp4');
  const noCodec = new Video('/media/plain.mp4');
  let ready = false;
  const { requests, insert } = run([notReady, noCodec], { response: url => url.includes('late') ? (ready ? variant : missing) : original });
  await settle();
  assert.equal(notReady.src, '/media/late.mp4');
  assert.equal(noCodec.src, '/media/plain.mp4');
  ready = true;
  const later = new Video('/media/late.mp4'); insert(later);
  await settle();
  assert.equal(requests.length, 3);
  assert.equal(later.src, origin + '/media/late.mp4?av1=1');
});

test('start, verwijder of wijzig een video tijdens HEAD; de bron wordt niet overschreven', async () => {
  let resolve;
  const pending = new Promise(r => { resolve = r; });
  const active = new Video('/media/a.mp4');
  const removed = new Video('/media/a.mp4');
  const changed = new Video('/media/a.mp4');
  run([active, removed, changed], { response: () => pending });
  active.paused = false;
  removed.isConnected = false;
  changed.setAttribute('src', 'https://remote.test/a.mp4');
  resolve(variant);
  await settle();
  assert.equal(active.src, '/media/a.mp4');
  assert.equal(removed.src, '/media/a.mp4');
  assert.equal(changed.src, 'https://remote.test/a.mp4');
});

test('een mislukte variant valt terug op de oorspronkelijke upload en speelpositie', async () => {
  const video = new Video('/media/a.mp4');
  const { requests } = run([video]);
  await settle();
  assert.equal(video.src, origin + '/media/a.mp4?av1=1');
  video.currentTime = 12;
  video.paused = false;
  video.emit('error');
  assert.equal(video.src, '/media/a.mp4');
  video.currentTime = 0;
  video.paused = true;
  video.emit('loadedmetadata');
  assert.equal(video.currentTime, 12);
  assert.equal(video.paused, false);
  await settle();
  assert.equal(requests.length, 1);
});
