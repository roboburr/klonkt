// Twee beslissingen over Berichten (Robins besluit, 25-8), en niet meer dan
// dat: binnen een gesprek leest het van NIEUW naar OUD, en een ONTVANGEN zwaai
// zet een markering op de draad. Waar de dingen op de pagina STAAN wordt hier
// met opzet niet getoetst -- dat is layout, en een toets daarop breekt bij de
// eerstvolgende verschuiving zonder dat er iets stuk is.
//
// Dit rendert de echte partial. EJS-fouten bestaan alleen tijdens het renderen:
// een verkeerde variabelenaam of een scheve `<% %>` valt hier om en nergens
// anders in de suite.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import ejs from 'ejs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const partial = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'src', 'views', 'partials', 'msg-item.ejs');

// De helpers die de pagina normaal meegeeft. Ze geven hun invoer terug, zodat
// wat er in het antwoord staat uit de PARTIAL komt en niet uit een stub.
const helpers = { t: (k) => k, avatar: (u) => u, emojiName: (n) => n, formatDateTime: (d) => String(d), canMutate: false, seen: 0 };

// De naam is het herkenningspunt: de inhoud loopt via note-body, dat eigen
// velden leest. De kop draagt alleen `people`, dus deze drie namen kunnen
// alleen uit de bubbels zelf komen.
function draad(extra = {}) {
  return {
    type: 'thread', key: 'k1', post: null, count: 3, people: [{ name: 'Bart' }],
    created_at: '2026-08-25T10:00:00Z',
    messages: [
      { type: 'mention', name: 'OUDSTE', handle: '@a', created_at: '2026-08-25T09:00:00Z' },
      { type: 'mention', name: 'MIDDELSTE', handle: '@b', created_at: '2026-08-25T09:30:00Z' },
      { type: 'mention', name: 'NIEUWSTE', handle: '@c', wave: true, created_at: '2026-08-25T10:00:00Z' },
    ],
    ...extra,
  };
}

const render = (n) => ejs.renderFile(partial, { ...helpers, n });

test('binnen een gesprek leest het van nieuw naar oud, zonder de bron te draaien', async () => {
  const d = draad();
  const html = await render(d);
  const nieuw = html.indexOf('NIEUWSTE'), midden = html.indexOf('MIDDELSTE'), oud = html.indexOf('OUDSTE');
  assert.ok(nieuw > -1 && midden > -1 && oud > -1, 'alle drie de berichten staan er');
  assert.ok(nieuw < midden && midden < oud, `nieuwste eerst, kreeg N=${nieuw} M=${midden} O=${oud}`);
  // En de DOORGEGEVEN array blijft oplopend: groupConversations sorteert zo en
  // de rest van de pagina rekent daarop (`_tnew` en `_tto` lezen dezelfde
  // array). Draaide de partial het origineel om, dan werkt dat door naar alles
  // wat er daarna naar kijkt.
  assert.deepEqual(d.messages.map((m) => m.name), ['OUDSTE', 'MIDDELSTE', 'NIEUWSTE']);
});

test('de zwaai-markering volgt alleen een ONTVANGEN zwaai', async () => {
  // Wel een ontvangen zwaai: markering.
  assert.ok((await render(draad())).includes('msg-thread-wave'), 'een ontvangen zwaai markeert de draad');
  // Geen zwaai: geen markering.
  const stil = draad();
  stil.messages = stil.messages.map((m) => ({ ...m, wave: false }));
  assert.equal((await render(stil)).includes('msg-thread-wave'), false, 'geen zwaai, geen teken');
  // Een zwaai die JIJ stuurde: ook geen markering, dat is geen uitnodiging
  // aan jezelf.
  const eigen = draad({ messages: [{ type: 'sent', to_handle: '@bart@pruts.nl', wave: true, created_at: '2026-08-25T10:00:00Z' }] });
  assert.equal((await render(eigen)).includes('msg-thread-wave'), false, 'een eigen zwaai zet geen teken');
});

// ── Ingeklapt beginnen, met alleen het ongelezene (shaer-evoq) ─────────────

test('een gesprek begint ingeklapt, en de knop zegt dat', async () => {
  const html = await render(draad());
  assert.match(html, /class="msg-item msg-thread is-collapsed/);
  assert.match(html, /class="msg-thread-who" aria-expanded="false"/);
  assert.match(html, /aria-controls="msg-thread-k1"/);
  assert.match(html, /class="msg-thread-msgs" id="msg-thread-k1"/);
});

test('ontvangen berichten zijn ongelezen zolang er geen leesmoment is', async () => {
  const d = draad();
  d.messages.push({ type: 'sent', name: 'EIGEN', created_at: '2026-08-25T10:30:00Z' });
  const html = await render(d);
  assert.match(html, /class="msg-item msg-thread is-collapsed is-new"/);
  assert.match(html, /class="msg-thread-unread">msg.thread_unread<\/p>/);
  assert.equal((html.match(/class="msg-sub msg-mention is-new"/g) || []).length, 3);
  assert.doesNotMatch(html, /class="msg-sub msg-sent is-new"/);
});

test('ongelezen is wat je ONTVING na je laatste bezoek, nooit wat je zelf stuurde', async () => {
  const d = draad({
    messages: [
      { type: 'mention', name: 'GELEZEN', handle: '@a', created_at: '2026-08-25T09:00:00Z' },
      { type: 'sent', name: 'EIGEN', created_at: '2026-08-25T10:30:00Z' },
      { type: 'mention', name: 'NIEUW', handle: '@c', created_at: '2026-08-25T11:00:00Z' },
    ],
  });
  const html = await ejs.renderFile(partial, { ...helpers, n: d, seen: Date.parse('2026-08-25T10:00:00Z') });
  const li = (naam) => {
    const i = html.indexOf(naam);
    const start = html.lastIndexOf('<li class="msg-sub', i);
    return html.slice(start, html.indexOf('>', start));
  };
  assert.match(li('NIEUW'), /is-new/, 'het ontvangen nieuwe bericht is ongelezen');
  assert.doesNotMatch(li('GELEZEN'), /is-new/, 'van voor je laatste bezoek: gelezen');
  assert.doesNotMatch(li('EIGEN'), /is-new/, 'je eigen bericht is nooit ongelezen');
});

test('een draad waarin alleen jij iets toevoegde, is niet nieuw', async () => {
  const d = draad({
    messages: [
      { type: 'mention', name: 'OUD', handle: '@a', created_at: '2026-08-25T09:00:00Z' },
      { type: 'sent', name: 'EIGEN', created_at: '2026-08-25T10:30:00Z' },
    ],
  });
  const html = await ejs.renderFile(partial, { ...helpers, n: d, seen: Date.parse('2026-08-25T10:00:00Z') });
  assert.doesNotMatch(html, /class="msg-thread-unread"/);
  assert.doesNotMatch(html.slice(0, html.indexOf('>')), /is-new/);
});

test('het snelle dashboardantwoord staat bij de acties boven de berichten', async () => {
  const thread = draad({
    messages: [{ type: 'mention', name: 'Anna', objectUri: 'https://voorbeeld.nl/notes/12', created_at: '2026-08-25T09:00:00Z' }],
    replyTo: { actorUri: 'https://voorbeeld.nl/anna', messageType: 'mention', messageId: 'https://voorbeeld.nl/notes/12' },
  });
  const html = await ejs.renderFile(partial, { ...helpers, n: thread, dashboard: true, canMutate: true });
  assert.match(html, /class="msg-thread-actions">\s*<button[^>]*class="btn msg-thread-reply" data-msg-thread-reply aria-haspopup="dialog" hidden[\s\S]*?class="msg-thread-msgs"/);
  assert.match(html, /data-msg-reply="mention" data-message-id="https:\/\/voorbeeld.nl\/notes\/12"/);
  assert.doesNotMatch(await render(thread), /data-msg-thread-reply/);
  const moved = await ejs.renderFile(partial, { ...helpers, n: thread, dashboard: true, canMutate: true, movedTo: 'https://elders.test/anna' });
  assert.doesNotMatch(moved, /data-msg-thread-reply/);
});

test('de gesprekskop, ontvangen berichten en eigen berichten tonen hun eigen avatar', async () => {
  const d = draad({
    people: [{ name: 'Anna', handle: '@anna@voorbeeld.nl', icon: '/media/anna.png' }],
    messages: [
      { type: 'mention', name: 'Anna', handle: '@anna@voorbeeld.nl', created_at: '2026-08-25T09:00:00Z' },
      { type: 'sent', created_at: '2026-08-25T10:30:00Z' },
    ],
  });
  const html = await ejs.renderFile(partial, { ...helpers, n: d, site: { profile_photo: '/media/ik.png' } });
  assert.match(html, /class="msg-av msg-thread-avatar"[^>]*>\s*<img src="\/media\/anna.png"/);
  assert.match(html, /class="msg-thread-handle">@anna@voorbeeld.nl<\/small>/);
  assert.match(html, /class="msg-sub msg-sent"[^>]*>\s*<span class="msg-time">[^<]+<\/span>\s*<span class="msg-av[^"]*"[^>]*>\s*<img src="\/media\/ik.png"/);
  assert.match(html, /class="msg-sub msg-mention is-new"[^>]*>\s*<span class="msg-time">[^<]+<\/span>\s*<span class="msg-av"[^>]*>\s*<img src="\/media\/anna.png"/);
});

test('links naar originele berichten houden hun bestemming en een toegankelijk label', async () => {
  const received = 'https://voorbeeld.nl/notes/ontvangen';
  const parent = 'https://voorbeeld.nl/notes/ouder';
  const html = await render(draad({
    messages: [
      { type: 'mention', note_url: received, created_at: '2026-08-25T09:00:00Z' },
      { type: 'sent', in_reply_to: parent, created_at: '2026-08-25T10:00:00Z' },
    ],
  }));
  const links = [...html.matchAll(/class="msg-icon-action msg-original" href="([^"]+)" target="_blank" rel="nofollow noopener"\s+aria-label="msg.view_original"[^>]*>\s*<svg/g)];
  assert.deepEqual(links.map(match => match[1]), [parent, received]);
  assert.doesNotMatch(html, />\s*tl.view_original\s*</);
});
