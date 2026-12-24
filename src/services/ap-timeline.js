/**
 * ap-timeline.js — de leeskant van de fediverse-tijdlijn (stap 5 van shaer-drc).
 *
 * Alles wat een client of route uit ap_timeline en de gesprekken LEEST:
 * de tijdlijn zelf, de feed-cursor met long-poll, de gesprekslijsten en
 * leesmarkeringen, en de serialisatiehulpen (bijlagen, emoji, object-links,
 * citaten) die een rij naar de C2S-vorm vertalen.
 *
 * De SCHRIJFKANT blijft waar hij was: de inbox, de backfill en self-heal
 * schrijven via tlStmts, dat hierom mee-exporteert. Een module importeert
 * nooit uit ActivityPubService; de ene uitzondering op "alleen omlaag" --
 * getReactionsFor, uit het reactiecluster -- komt daarom binnen via
 * wireTimeline, hetzelfde injectiepatroon als guardianship en ap-c2s.
 */
import db, { isoSql, NU_ISO } from '../config/database.js';
import { papActorVisible, papMessageVisible } from './PapAccounts.js';

// De helper woont sinds shaer-a937 in config/database.js: elke plek die
// sorteert had hem nodig, en twee kopieen van dezelfde regel lopen uit elkaar.
// Bovenaan, want de eerste statements hieronder gebruiken hem al.
const STEMPEL = isoSql;

// Het ene werktuig uit de dienstlaag. ActivityPubService vult het onderaan
// zijn eigen evaluatie; een aanroep voor de koppeling is een programmeerfout.
let getReactionsFor;
export function wireTimeline(deps) {
  ({ getReactionsFor } = deps);
}

let _insTl, _listTl, _delTl;
export function tlStmts() {
  if (!_insTl) {
    // visibility als laatste (shaer-7jkp): wat de afzender ervan zei, zodat
    // de openbare Cirkel geen vriendenpost van een ander laat zien.
    _insTl = db.prepare(`INSERT OR IGNORE INTO ap_timeline (id, slug, author_uri, author_name, author_handle, author_icon, author_url, content, url, published, media_json, nsfw, cw, visibility, created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,${NU_ISO})`);
    _listTl = db.prepare(`SELECT * FROM ap_timeline t WHERE slug = ? AND ${papActorVisible('t.author_uri')}
      ORDER BY ${STEMPEL('COALESCE(published, created_at)')} DESC LIMIT ? OFFSET ?`);
    _delTl = db.prepare('DELETE FROM ap_timeline WHERE id = ?');
  }
  return { ins: _insTl, list: _listTl, del: _delTl };
}
/**
 * De tijdlijn, met liked/boosted uit de TUSSENTABEL (shaer-9e9).
 *
 * De rijen komen met SELECT *, dus ap_timeline.liked en .boosted liften mee --
 * en die zijn sinds fase 1 nog maar een afgeleide. De Krant tekende zijn
 * knoppen daar wel op, terwijl de toggle al uit getReaction besliste: tekenen en
 * beslissen leunden dus op verschillende bronnen. Ze waren het eens zolang de
 * migratie ze gelijk hield, maar dat was synchronisatie en geen ontwerp.
 *
 * Bewust in JS en niet als join: met SELECT * zouden twee kolommen `liked`
 * heten en hangt het van de driver af welke wint. Eén extra query per pagina
 * (dezelfde batch die de C2S-tijdlijn gebruikt) is dat niet waard.
 */
export function getTimeline(slug, limit, offset) {
  return withReactions(slug, tlStmts().list.all(slug, limit || 50, offset || 0));
}

function withReactions(slug, rows) {
  const reacties = getReactionsFor(slug, rows.map((r) => r.id));
  for (const r of rows) {
    const x = reacties.get(r.id);
    r.liked = !!(x && x.liked);
    r.boosted = !!(x && x.boosted);
  }
  return rows;
}

function dashboardReplies(slug, { actor, q }) {
  const seen = new Set();
  const out = [];
  const push = (row) => {
    if (!row || !row.id || seen.has(row.id)) return;
    if (actor && row.author_uri !== actor) return;
    if (q) {
      const hay = `${row.content || ''} ${row.author_name || ''} ${row.author_handle || ''}`.toLowerCase();
      if (!hay.includes(q.toLowerCase())) return;
    }
    seen.add(row.id);
    out.push(row);
  };
  try {
    const iRows = db.prepare(`
      SELECT i.object_uri AS id, i.actor_uri AS author_uri, i.actor_name AS author_name,
             i.actor_handle AS author_handle, i.actor_icon AS author_icon,
             COALESCE(i.actor_url, i.actor_uri) AS author_url, i.content, i.object_uri AS url,
             COALESCE(i.published, i.created_at) AS published, i.created_at,
             COALESCE(i.media_json, '[]') AS media_json, i.emoji_json, i.actor_emoji_json,
             i.quote_json, i.embed_json, i.parent_uri AS in_reply_to
        FROM ap_interactions i
        JOIN posts p ON p.id = i.post_id
        JOIN sites s ON s.id = p.site_id
       WHERE s.slug = ? AND i.kind = 'reply' AND COALESCE(i.visibility, 'public') != 'direct'
         AND ${papActorVisible('i.actor_uri')}
       ORDER BY ${STEMPEL('COALESCE(i.published, i.created_at)')} DESC LIMIT 120
    `).all(slug);
    for (const r of iRows) push({ ...r, is_reply: true });
  } catch { /* oude database zonder kolom */ }
  try {
    const mRows = db.prepare(`
      SELECT m.object_uri AS id, m.actor_uri AS author_uri, m.actor_name AS author_name,
             m.actor_handle AS author_handle, m.actor_icon AS author_icon,
             COALESCE(m.note_url, m.actor_uri) AS author_url, m.content,
             COALESCE(m.note_url, m.object_uri) AS url,
             COALESCE(m.published, m.created_at) AS published, m.created_at,
             COALESCE(m.media_json, '[]') AS media_json, m.emoji_json, m.actor_emoji_json,
             m.quote_json, m.embed_json, m.in_reply_to
        FROM ap_mentions m
       WHERE m.slug = ? AND m.in_reply_to IS NOT NULL AND m.in_reply_to != ''
         AND COALESCE(m.visibility, 'public') != 'direct'
         AND ${papActorVisible('m.actor_uri')}
       ORDER BY ${STEMPEL('COALESCE(m.published, m.created_at)')} DESC LIMIT 120
    `).all(slug);
    for (const r of mRows) push({ ...r, is_reply: true });
  } catch { /* oude database zonder kolom */ }
  return out;
}

// Filter vóór het pagineren, ook als het eerste resultaat ver terug ligt.
export function dashboardTimeline(slug, { filter, q, actor, offset, limit, timezone }) {
  const includeReplies = filter === 'latest' || filter === 'post';
  if (filter === 'latest' && !q && !actor) {
    const replies = dashboardReplies(slug, { actor, q });
    if (!replies.length) return getTimeline(slug, limit, offset);
    const baseRows = tlStmts().list.all(slug, (offset || 0) + (limit || 50) + replies.length, 0);
    const seen = new Set(baseRows.map((r) => r.id));
    const merged = [...baseRows, ...replies.filter((r) => !seen.has(r.id))];
    merged.sort((a, b) => Date.parse(b.published || b.created_at || 0) - Date.parse(a.published || a.created_at || 0));
    return withReactions(slug, merged.slice(offset || 0, (offset || 0) + (limit || 50)));
  }
  const conditions = ['t.slug = ?'];
  const params = [slug];
  if (actor) {
    conditions.push('t.author_uri = ?');
    params.push(actor);
  }
  if (q) {
    conditions.push(`instr(lower(coalesce(t.content,'') || ' ' || coalesce(t.author_name,'') || ' ' || coalesce(t.author_handle,'')), lower(?)) > 0`);
    params.push(q);
  }
  if (filter === 'likes') conditions.push(`EXISTS (SELECT 1 FROM ap_my_reactions r
    WHERE r.site_slug = t.slug AND r.target_uri = t.id AND r.kind = 'like')`);
  if (['audio', 'video', 'post'].includes(filter)) {
    const types = filter === 'post' ? ['audio', 'video'] : [filter];
    conditions.push(`${filter === 'post' ? 'NOT ' : ''}EXISTS (
      SELECT 1 FROM json_each(CASE WHEN json_valid(t.media_json) THEN t.media_json ELSE '[]' END) m
      WHERE CASE WHEN m.type = 'object' THEN substr(m.value ->> '$.type', 1, instr(m.value ->> '$.type', '/') - 1) END
        IN (${types.map(() => '?').join(',')})
    )`);
    params.push(...types);
  }
  const stamp = STEMPEL('COALESCE(t.published, t.created_at)');
  const order = ` ORDER BY ${stamp} DESC, t.id`;
  if (filter === 'today' || filter === 'yesterday') {
    // Rond middernacht en bij zomertijd telt de kalenderdag van de site.
    const calendar = new Intl.DateTimeFormat('sv-SE', { timeZone: timezone });
    const noon = Date.parse(calendar.format(new Date()) + 'T12:00:00Z') -
      (filter === 'yesterday' ? 86400000 : 0);
    const day = new Date(noon).toISOString().slice(0, 10);
    conditions.push(`unixepoch(COALESCE(t.published, t.created_at)) BETWEEN ? AND ?`);
    params.push(noon / 1000 - 108000, noon / 1000 + 108000);
    const rows = [];
    let skipped = 0;
    for (const row of db.prepare(`SELECT t.*, unixepoch(COALESCE(t.published,t.created_at)) AS epoch
        FROM ap_timeline t WHERE ${conditions.join(' AND ')}${order}`).iterate(...params)) {
      if (calendar.format(new Date(row.epoch * 1000)) !== day) continue;
      if (skipped < offset) {
        skipped++;
        continue;
      }
      rows.push(row);
      if (rows.length === limit) break;
    }
    return withReactions(slug, rows);
  }
  const tlRows = db.prepare(`SELECT t.* FROM ap_timeline t
    WHERE ${conditions.join(' AND ')}${order} LIMIT ? OFFSET ?`).all(...params, includeReplies ? (offset + limit + 60) : limit, includeReplies ? 0 : offset);
  if (!includeReplies) return withReactions(slug, tlRows);
  const replies = dashboardReplies(slug, { actor, q });
  if (!replies.length) return withReactions(slug, tlRows.slice(offset, offset + limit));
  const seen = new Set(tlRows.map((r) => r.id));
  const merged = [...tlRows, ...replies.filter((r) => !seen.has(r.id))];
  merged.sort((a, b) => Date.parse(b.published || b.created_at || 0) - Date.parse(a.published || a.created_at || 0));
  return withReactions(slug, merged.slice(offset, offset + limit));
}

/**
 * The direct notes addressed to this account: a plain DM, a guardian's wave
 * (§5), a ward's 🛟 help request (§5.2.1). They live in ap_mentions and NOT in
 * the timeline, because a note addressed to named people is a message and not a
 * post (belongsInTimeline).
 *
 * A client that only reads the timeline therefore sees none of them, which is
 * exactly what happened to Shaer: Berichten showed your own replies (those come
 * from your outbox) and nothing that was said to you. The C2S inbox read serves
 * both, so the app has one door for everything that arrives.
 *
 * A public mention from someone you follow is stored in both tables; those are
 * skipped here and stay a post.
 */
// Inbound replies on YOUR posts, for the app's message stream. They live in
// ap_interactions (the web's comment machinery) and deliberately NOT in
// ap_mentions (the mention store returns early for replies-to-us), so the
// C2S read missed them entirely: a reply arrived at the other side
// everywhere EXCEPT in the other's app (Robins melding, 30-7: "komt niet
// binnen bij de ander").
const REPLY_COLUMNS = `
      i.object_uri, i.actor_uri, i.actor_name, i.actor_handle, i.actor_icon, i.actor_url,
      i.content, i.published, i.created_at, i.parent_uri, i.post_id,
      i.emoji_json, i.actor_emoji_json, i.media_json, i.quote_json, i.embed_json`;

/** Dezelfde antwoordrijen, maar op object-uri -- voor de verschil-lezing. */
export function replyRowsByUri(slug, uris) {
  const list = (uris || []).filter((u) => typeof u === 'string' && u);
  if (!list.length) return [];
  try {
    const holes = list.map(() => '?').join(',');
    return db.prepare(`SELECT ${REPLY_COLUMNS} FROM ap_interactions i
                        JOIN posts p ON p.id = i.post_id
                        JOIN sites s ON s.id = p.site_id
                       WHERE s.slug = ? AND i.kind = 'reply' AND i.object_uri IN (${holes}) AND ${papMessageVisible('i')}`)
      .all(slug, ...list);
  } catch { return []; }
}

/** Tijdlijnrijen op id, met dezelfde afgeleide liked/boosted als getTimeline. */
export function timelineRowsByIds(slug, ids) {
  const list = (ids || []).filter((u) => typeof u === 'string' && u);
  if (!list.length) return [];
  try {
    const holes = list.map(() => '?').join(',');
    const rows = db.prepare(`SELECT * FROM ap_timeline t WHERE slug = ? AND id IN (${holes}) AND ${papActorVisible('t.author_uri')}`).all(slug, ...list);
    const reacties = getReactionsFor(slug, rows.map((r) => r.id));
    for (const r of rows) {
      const x = reacties.get(r.id);
      r.liked = !!(x && x.liked);
      r.boosted = !!(x && x.boosted);
    }
    return rows;
  } catch { return []; }
}

export function getReplyMessages(slug, limit) {
  try {
    return db.prepare(`
      SELECT ${REPLY_COLUMNS}
      FROM ap_interactions i
      JOIN posts p ON p.id = i.post_id
      JOIN sites s ON s.id = p.site_id
      WHERE s.slug = ? AND i.kind = 'reply' AND ${papMessageVisible('i')}
      ORDER BY ${STEMPEL('COALESCE(i.published, i.created_at)')} DESC LIMIT ?`).all(slug, limit || 60);
  } catch { return []; }
}

/**
 * Een merk voor "is er iets veranderd aan wat de inbox-lezing zou opleveren?"
 * (shaer-n05).
 *
 * Alle VIER de poten die de inbox samenvoegt tellen mee -- tijdlijn, berichten,
 * antwoorden op je eigen posts, en wat je zelf verstuurde. Zou er een ontbreken,
 * dan blijft een wachtende client slapen terwijl er wel degelijk iets is
 * bijgekomen, en dat is erger dan niet wachten: het lijkt te werken.
 *
 * rowid en niet een tijdstempel: rowid loopt strikt op per invoeging, terwijl
 * twee dingen in dezelfde seconde kunnen aankomen en een `published` van een
 * andere server niet te vertrouwen is.
 *
 * Ondoorzichtig voor de client. Hij krijgt hem terug en geeft hem ongewijzigd
 * mee; de vorm mag veranderen zonder dat dat iets breekt.
 */
export function feedCursor(slug) {
  try {
    const r = db.prepare('SELECT MAX(rev) AS n FROM ap_feed_state WHERE slug = ?').get(slug);
    return String((r && r.n) || 0);
  } catch { return '0'; }
}

/**
 * Wat er sinds `rev` met deze tijdlijn gebeurd is: welke berichten er nieuw zijn,
 * bewerkt, of weg.
 *
 * Nog niet gebruikt door een leespad -- de vorm van de aankomst is shaer-of7 en
 * de "bewerkt"-markering is daar nog een open beslissing. Maar de gegevens
 * ontstaan hoe dan ook bij het bijhouden van de merksteen, en dit is de enige
 * plek waar ze samen te lezen zijn.
 */
export function feedChangesSince(slug, rev, limit = 200) {
  try {
    return db.prepare(`SELECT object_uri, kind, rev FROM ap_feed_state
                        WHERE slug = ? AND rev > ? ORDER BY rev ASC LIMIT ?`)
      .all(slug, parseInt(rev, 10) || 0, limit);
  } catch { return []; }
}

// Zoveel clients mogen er tegelijk op EEN account staan wachten. Een client met
// een kapotte herverbind-lus mag de instance niet vastzetten; de overtolligen
// krijgen gewoon meteen antwoord in plaats van een fout.
const FEED_WAIT_MAX = 4;
const _wachters = new Map();

/**
 * Wacht tot de inbox-lezing iets anders zou opleveren dan bij `since`.
 *
 * Bewust met een interne tik en niet met een gebeurtenis-emitter. Een emitter
 * moet op ELKE plek worden aangeroepen waar er iets bijkomt, en de plek die je
 * vergeet is precies de melding die nooit aankomt. Twee tot vier MAX(rowid)-
 * queries per seconde is niets, en dit kan niets missen. Prijs: hooguit een tik
 * vertraging.
 */
export async function waitForFeedChange(slug, opts = {}) {
  const tickMs = Math.max(50, opts.tickMs || 1000);
  const waitMs = Math.max(0, opts.waitMs || 0);
  const since = String(opts.since || '');
  let cursor = feedCursor(slug);
  // Geen sinds, al iets veranderd, of niet willen wachten: meteen antwoorden.
  if (!since || since !== cursor || !waitMs) return { cursor, changed: !!since && since !== cursor, waited: false };

  const bezet = _wachters.get(slug) || 0;
  if (bezet >= FEED_WAIT_MAX) return { cursor, changed: false, waited: false, busy: true };
  _wachters.set(slug, bezet + 1);
  try {
    const einde = Date.now() + waitMs;
    while (Date.now() < einde) {
      if (opts.signal && opts.signal.aborted) break;   // client hing op
      const rest = Math.min(tickMs, einde - Date.now());
      await new Promise((r) => setTimeout(r, rest));
      cursor = feedCursor(slug);
      if (cursor !== since) return { cursor, changed: true, waited: true };
    }
    return { cursor, changed: false, waited: true };
  } finally {
    const n = (_wachters.get(slug) || 1) - 1;
    if (n > 0) _wachters.set(slug, n); else _wachters.delete(slug);
  }
}

// ── Gesprekken: eerst wie, dan pas wat (shaer-frontend-yso) ──────────
//
// De oude lezing gaf de nieuwste 60 berichten over ALLE gesprekken samen. Dat
// knipt geschiedenis weg zonder dat iemand het merkt, en het is bij DM's veel
// erger dan bij posts: dat zijn er meer en het zijn kortere berichten, dus een
// druk gesprek kan de 60 in zijn eentje opeten en de rest uit de lezing duwen.
// Viel het laatste bericht van iemand erbuiten, dan verdween die persoon
// helemaal uit Messages -- de avatarhemel plaatst mensen op de leeftijd van hun
// laatste bericht, dus geen bericht is geen gezicht.
//
// Vandaar twee lezingen. Deze geeft EEN rij per tegenpartij, hoe druk iemand
// ook is, en conversationHistory hieronder geeft het gesprek zelf met een
// cursor. Wat de client van de hemel nodig heeft -- wie, wanneer, en waarmee --
// zit in die ene nieuwste note.
//
// Een gesprek is hier hetzelfde als in de app: incoming zijn de ap_mentions
// (die tabel IS de aan ons gerichte post), uitgaand zijn de eigen notes met
// visibility 'direct'. Een publiek antwoord is geen gesprek en hoort niet als
// gezicht in de hemel.
/**
 * EEN STEMPEL IN EEN VORM, en dat is hier geen netheid maar de volgorde zelf.
 *
 * Drie vormen kwamen samen in deze unie: `2026-08-13 19:26:17` van SQLite's
 * CURRENT_TIMESTAMP, `2026-08-13T18:21:57Z` uit een object, en dezelfde met
 * milliseconden. Als TEKST vergeleken staat op plek 10 een spatie tegen een
 * T -- en een spatie is kleiner. Dus sorteerde binnen dezelfde dag alles wat
 * JIJ stuurde vóór alles wat binnenkwam, ongeacht de klok (Barts melding 14-8:
 * een bericht van 00:30 stond boven een antwoord van 20:22 de avond ervoor).
 *
 * strftime leest alle drie en geeft er een vorm voor terug, in UTC. Lukt het
 * niet, dan blijft de rauwe waarde staan -- dan is die ene rij verkeerd
 * gesorteerd in plaats van de hele lijst.
 *
 * Dit gaat ook de client aan: `new Date('2026-08-13 19:26:17')` leest in
 * JavaScript als LOKALE tijd en `...T19:26:17Z` als UTC. Dezelfde rij gaf dus
 * een leeftijd die twee uur verschilde per vorm.
 */

// `other` is hier DE GESPREKSSLEUTEL (shaer-mbji, conversation-key.js), en niet
// meer per se één persoon. Voor één ander is dat zijn URI, precies zoals
// altijd; voor een groep de gesorteerde set. De naam van de kolom bleef, want
// koppen, geschiedenis, leesmarkeringen en ongelezen lezen hem allemaal -- en
// die werken nu per gesprek in plaats van per persoon zonder dat er een regel
// in hoefde te veranderen.
//
// Oude rijen hebben geen `conv` en lezen zoals ze altijd lazen: een binnenkomer
// bij zijn afzender, een uitgaande bij elke ontvanger afzonderlijk. Geen
// migratie die de geschiedenis herschikt; alleen wat nieuw is, groepeert.
const CONVERSATION_UNION = `
  SELECT COALESCE(NULLIF(m.conv, ''), m.actor_uri) AS other,
         ${STEMPEL('COALESCE(m.published, m.created_at)')} AS stamp,
         'in' AS direction, m.object_uri AS ref
    FROM ap_mentions m
   WHERE m.slug = @slug AND m.actor_uri IS NOT NULL AND m.actor_uri <> '' AND ${papMessageVisible('m', 'direct')}
  UNION ALL
  SELECT o.conv AS other, ${STEMPEL('o.created_at')} AS stamp,
         'out' AS direction, o.id AS ref
    FROM ap_outbox o
   WHERE o.site_slug = @slug AND o.visibility = 'direct'
     AND o.conv IS NOT NULL AND o.conv <> ''
  UNION ALL
  SELECT j.value AS other, ${STEMPEL('o.created_at')} AS stamp,
         'out' AS direction, o.id AS ref
    FROM ap_outbox o
    JOIN json_each(COALESCE(NULLIF(o.to_actors, ''), json_array(o.to_actor))) j
   WHERE o.site_slug = @slug AND o.visibility = 'direct'
     AND (o.conv IS NULL OR o.conv = '')
     AND j.value IS NOT NULL AND j.value <> ''`;

/**
 * Een rij per tegenpartij: zijn nieuwste bericht, nieuwste gesprek eerst.
 *
 * Compleet van vorm -- het aantal rijen is het aantal mensen, niet het aantal
 * berichten -- dus de hemel kan niemand meer kwijtraken doordat een ander druk
 * was. Zonder limiet, en dat mag: dit schaalt met je kring.
 */
export function conversationHeads(slug) {
  try {
    // Twee rijen per persoon, niet een: het nieuwste bericht (dat bepaalt waar
    // iemand in de hemel hangt) EN het nieuwste bericht VAN HEM.
    //
    // Die tweede is er omdat het nieuwste bericht van jou kan zijn, en dan
    // draagt het jouw byline. De hemel zoekt de naam en het gezicht van de
    // ander in een bericht van de ander -- vond hij dat niet, dan viel hij
    // terug op het staartje van de actor-uri en heette tante opeens
    // 'hotelbreakfast'. Op het toestel gezien, 10-8.
    //
    // Valt het samen (het nieuwste is al van hem), dan is het een rij; dubbel
    // sturen doen we niet.
    return db.prepare(`
      SELECT other, stamp, direction, ref FROM (
        SELECT *, ROW_NUMBER() OVER (PARTITION BY other ORDER BY stamp DESC, ref DESC) AS rn
          FROM (${CONVERSATION_UNION})
      ) WHERE rn = 1
      UNION
      SELECT other, stamp, direction, ref FROM (
        SELECT *, ROW_NUMBER() OVER (PARTITION BY other ORDER BY stamp DESC, ref DESC) AS rn
          FROM (${CONVERSATION_UNION}) WHERE direction = 'in'
      ) WHERE rn = 1
      ORDER BY stamp DESC, ref DESC`).all({ slug });
  } catch { return []; }
}

/**
 * Een gesprek, nieuwste eerst, met een cursor.
 *
 * BEIDE KANTEN ONDER EEN LIMIET. In de oude lezing werden jouw kant
 * (getSentNotes) en hun kant apart afgekapt, waardoor een gesprek eenzijdig
 * kon lijken -- alsof iemand nooit geantwoord had. Hier is de limiet er een
 * voor het gesprek als geheel.
 *
 * `before` is de cursor van het OUDSTE bericht dat je al hebt; je krijgt wat
 * daarvoor ligt. Er komt er een extra op om te weten of er nog meer is: de
 * client hoort dat te weten zonder te moeten gokken, en zonder dat weten kan
 * 'load more' niet eerlijk verschijnen.
 *
 * DE CURSOR IS SAMENGESTELD -- '<stempel>|<ref>' -- en niet alleen de stempel.
 * Twee berichten in dezelfde seconde is bij DM's geen randgeval maar een
 * gesprek, en met 'stamp < before' zou alles wat die grensseconde deelt stil
 * overgeslagen worden. Je zou het niet merken: de pagina komt gewoon, er
 * ontbreekt alleen iets in het midden.
 */
const cursorOf = (r) => (r ? `${r.stamp}|${r.ref}` : null);

export function conversationHistory(slug, other, { before = null, limit = 60 } = {}) {
  try {
    const n = Math.min(Math.max(parseInt(limit, 10) || 60, 1), 200);
    const sep = String(before || '').indexOf('|');
    const bStamp = before && sep > 0 ? String(before).slice(0, sep) : null;
    const bRef = before && sep > 0 ? String(before).slice(sep + 1) : null;
    const rows = db.prepare(`
      SELECT other, stamp, direction, ref FROM (${CONVERSATION_UNION})
       WHERE other = @other
         AND (@bStamp IS NULL OR stamp < @bStamp OR (stamp = @bStamp AND ref < @bRef))
       ORDER BY stamp DESC, ref DESC LIMIT @n`).all({ slug, other, bStamp, bRef, n: n + 1 });
    const more = rows.length > n;
    const page = more ? rows.slice(0, n) : rows;
    return { rows: page, more, oldest: cursorOf(page[page.length - 1]) };
  } catch { return { rows: [], more: false, oldest: null }; }
}

/**
 * Alle gesprekken van begin tot eind, oudste bericht eerst, voor de download van
 * een lid (shaer-5k8g). Dezelfde unie als hierboven, aan beide kanten -- plus wat
 * iemand je persoonlijk antwoordde onder een bericht van JOU. Dat ligt bij dat
 * bericht (ap_interactions) en niet in de unie, en zonder die regel stond jouw
 * helft van zo'n gesprek in de download en de zijne niet.
 */
export function wholeConversations(slug) {
  const uit = new Map();
  for (const r of db.prepare(`SELECT other, direction, ref, stamp FROM (${CONVERSATION_UNION}
      UNION ALL
      SELECT i.actor_uri, ${STEMPEL('COALESCE(i.published, i.created_at)')}, 'in', i.object_uri
        FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id
       WHERE s.slug = @slug AND i.kind = 'reply' AND i.visibility = 'direct' AND ${papMessageVisible('i')}
    ) ORDER BY stamp, ref`).all({ slug })) {
    if (!uit.has(r.other)) uit.set(r.other, []);
    uit.get(r.other).push(r);
  }
  return uit;
}

/**
 * Een pagina van de inbox, nieuwste eerst, met een cursor (shaer-ewrt).
 *
 * De inbox-lezing is vier poten van elk de nieuwste zestig, en daaronder hield
 * het op: wat ouder was kon de app nergens vragen. Dit is de weg naar beneden.
 *
 * EEN LIMIET VOOR ALLE VIER SAMEN, om dezelfde reden als bij een gesprek: per
 * poot afkappen geeft een pagina die bij de ene poot tot vorige week reikt en
 * bij de andere tot gisteren, en dan valt er bij de volgende pagina iets in het
 * gat ertussen. Over de unie afgekapt is een pagina compleet voor zijn periode.
 *
 * Alleen referenties: welke poot, welk object, welk stempel. Het kaartwerk doet
 * de route met dezelfde bouwers als de verschil-lezing, zodat een kaart er
 * hetzelfde uitziet hoe hij ook binnenkwam.
 *
 * De poten zijn dezelfde als in de volle lezing: de berichtpoot slaat over wat
 * ook in de tijdlijn staat (getDirectMessages), en de stempels zijn die waarop
 * elke poot daar sorteert.
 */
const INBOX_UNION = `
  SELECT 'timeline' AS leg, t.id AS ref, ${STEMPEL('COALESCE(t.published, t.created_at)')} AS stamp
    FROM ap_timeline t WHERE t.slug = @slug AND ${papActorVisible('t.author_uri')}
  UNION ALL
  SELECT 'message', m.object_uri, ${STEMPEL('COALESCE(m.published, m.created_at)')}
    FROM ap_mentions m
   WHERE m.slug = @slug AND ${papMessageVisible('m', 'direct')}
     AND NOT EXISTS (SELECT 1 FROM ap_timeline t WHERE t.slug = m.slug AND t.id = m.object_uri)
  UNION ALL
  SELECT 'reply', i.object_uri, ${STEMPEL('COALESCE(i.published, i.created_at)')}
    FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id
   WHERE s.slug = @slug AND i.kind = 'reply' AND ${papMessageVisible('i')}
  UNION ALL
  SELECT 'sent', o.id, ${STEMPEL('o.created_at')}
    FROM ap_outbox o WHERE o.site_slug = @slug`;

export function inboxPage(slug, { before = null, limit = 60 } = {}) {
  try {
    const n = Math.min(Math.max(parseInt(limit, 10) || 60, 1), 200);
    const sep = String(before || '').indexOf('|');
    const bStamp = before && sep > 0 ? String(before).slice(0, sep) : null;
    const bRef = before && sep > 0 ? String(before).slice(sep + 1) : null;
    const rows = db.prepare(`
      SELECT leg, ref, stamp FROM (${INBOX_UNION})
       WHERE (@bStamp IS NULL OR stamp < @bStamp OR (stamp = @bStamp AND ref < @bRef))
       ORDER BY stamp DESC, ref DESC LIMIT @n`).all({ slug, bStamp, bRef, n: n + 1 });
    const more = rows.length > n;
    const page = more ? rows.slice(0, n) : rows;
    return { rows: page, more, oldest: cursorOf(page[page.length - 1]) };
  } catch { return { rows: [], more: false, oldest: null }; }
}

/**
 * Een pagina vanaf een willekeurige post in je geschiedenis (shaer-ewrt).
 *
 * Het anker is een TIJDLIJNRIJ, geen willekeurige rij uit de unie: de app
 * toont posts in het raster, en een greep die op een stapel berichten landt
 * laat niets zien. Vanaf daar is het een gewone pagina over alle poten, dus
 * `start` is een echte cursor en `next` loopt gewoon door.
 *
 * `rnd` is er voor de toetsen.
 */
export function inboxRandomPage(slug, { limit = 60, rnd = Math.random } = {}) {
  try {
    const { n } = db.prepare(`SELECT COUNT(*) AS n FROM ap_timeline t WHERE slug = ? AND ${papActorVisible('t.author_uri')}`).get(slug);
    const k = n ? Math.min(Math.floor(rnd() * n), n - 1) : 0;
    if (k === 0) return { ...inboxPage(slug, { limit }), start: null };
    // De rij er net boven: de pagina begint direct daaronder, met het anker
    // als eerste post. Zelfde stempel en volgorde als de unie.
    const boven = db.prepare(`
      SELECT id AS ref, ${STEMPEL('COALESCE(published, created_at)')} AS stamp
        FROM ap_timeline t WHERE slug = ? AND ${papActorVisible('t.author_uri')}
       ORDER BY stamp DESC, ref DESC LIMIT 1 OFFSET ?`).get(slug, k - 1);
    const start = cursorOf(boven);
    return { ...inboxPage(slug, { before: start, limit }), start };
  } catch { return { rows: [], more: false, oldest: null, start: null }; }
}

// ── Wat anderen deden (shaer-1jgw) ─────────────────────────────────
//
// Likes, boosts en antwoorden op je posts, nieuwe volgers, en polls die afliepen:
// die van jou en die waarin je stemde. Dezelfde vorm als de inboxpagina's: een
// limiet over alle poten samen en een samengestelde cursor.
//
// Gesprekken en vermeldingen staan er NIET in: die hebben in de app hun eigen
// plek, met een eigen teller. Een antwoord op je post wel, want dat stond
// nergens anders dan onder die post zelf.
//
// Het stempel is wanneer het HIER gebeurde (created_at), niet wanneer iemand het
// opschreef: een antwoord dat laat bezorgd wordt is voor jou nieuw.
const POLL = (kolom, veld) => `CASE WHEN json_valid(${kolom}) THEN json_extract(${kolom}, '$.${veld}') END`;
const NOTIFICATION_UNION = `
  SELECT i.kind AS leg, i.id AS rid, i.kind || '-' || i.id AS ref, ${STEMPEL('i.created_at')} AS stamp
    FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id
   WHERE s.slug = @slug AND p.status = 'published' AND i.actor_uri <> @self
     AND ((i.kind = 'reply' AND ${papMessageVisible('i')})
       OR (i.kind IN ('like', 'announce') AND ${papActorVisible('i.actor_uri')}))
  UNION ALL
  SELECT 'follow', f.id, 'follow-' || f.id, ${STEMPEL('f.created_at')}
    FROM ap_followers f WHERE f.slug = @slug AND f.actor_uri <> @self AND ${papActorVisible('f.actor_uri')}
  UNION ALL
  SELECT 'poll', p.id, 'poll-' || p.id, ${STEMPEL(POLL('p.poll_json', 'endTime'))}
    FROM posts p JOIN sites s ON s.id = p.site_id
   WHERE s.slug = @slug AND p.status = 'published' AND ${STEMPEL(POLL('p.poll_json', 'endTime'))} <= ${NU_ISO}
  UNION ALL
  SELECT 'voted', t.id, 'voted-' || t.id, ${STEMPEL(POLL('t.poll_json', 'endTime'))}
    FROM ap_timeline t
   WHERE t.slug = @slug AND ${POLL('t.poll_json', 'voted')} IS NOT NULL
     AND ${STEMPEL(POLL('t.poll_json', 'endTime'))} <= ${NU_ISO} AND ${papActorVisible('t.author_uri')}`;

/** Alleen referenties (welke poot, welke rij, welk stempel); de route maakt er kaarten van. */
export function notificationsPage(slug, self, { before = null, limit = 30 } = {}) {
  try {
    const n = Math.min(Math.max(parseInt(limit, 10) || 30, 1), 100);
    const sep = String(before || '').indexOf('|');
    const bStamp = before && sep > 0 ? String(before).slice(0, sep) : null;
    const bRef = before && sep > 0 ? String(before).slice(sep + 1) : null;
    const rows = db.prepare(`
      SELECT leg, rid, ref, stamp FROM (${NOTIFICATION_UNION})
       WHERE (@bStamp IS NULL OR stamp < @bStamp OR (stamp = @bStamp AND ref < @bRef))
       ORDER BY stamp DESC, ref DESC LIMIT @n`).all({ slug, self, bStamp, bRef, n: n + 1 });
    const more = rows.length > n;
    const page = more ? rows.slice(0, n) : rows;
    return { rows: page, more, oldest: cursorOf(page[page.length - 1]) };
  } catch (e) {
    console.warn('[AP] meldingen lezen mislukt:', e.message);
    return { rows: [], more: false, oldest: null };
  }
}

/** De rijen achter de poten like/announce/reply, op id. */
export function interactionRowsByIds(ids) {
  if (!ids.length) return [];
  return db.prepare(`SELECT i.id, i.kind, ${REPLY_COLUMNS} FROM ap_interactions i
                      WHERE i.id IN (${ids.map(() => '?').join(',')})`).all(...ids);
}

/** Wie er achter een volg-rij zit, op id. */
export function followerUrisByIds(ids) {
  if (!ids.length) return new Map();
  return new Map(db.prepare(`SELECT id, actor_uri FROM ap_followers WHERE id IN (${ids.map(() => '?').join(',')})`)
    .all(...ids).map((r) => [r.id, r.actor_uri]));
}

// De kolommen die een bericht tot kaart maken. Een constante, want de
// gesprekslezing haalt dezelfde rows op: twee lijsten die uiteenlopen leveren
// een kaart die op de ene plek een plaatje heeft en op de andere niet.
const MESSAGE_COLUMNS = `
      m.object_uri, m.note_url, m.actor_uri, m.actor_name, m.actor_handle, m.actor_icon, m.actor_url,
      m.content, m.published, m.created_at, m.wave, m.help_request, m.in_reply_to,
      m.emoji_json, m.actor_emoji_json, m.media_json, m.quote_json, m.embed_json, m.conv`;

/** Dezelfde berichtrijen, maar op object-uri -- voor een gesprek. */
export function messageRowsByUri(slug, uris) {
  const lijst = (uris || []).filter((u) => typeof u === 'string' && u);
  if (!lijst.length) return [];
  try {
    const gaten = lijst.map(() => '?').join(',');
    return db.prepare(`SELECT ${MESSAGE_COLUMNS} FROM ap_mentions m
                        WHERE m.slug = ? AND m.object_uri IN (${gaten}) AND ${papMessageVisible('m', 'direct')}`).all(slug, ...lijst);
  } catch { return []; }
}

/**
 * Tot waar deze lezer elk gesprek gelezen heeft (shaer-frontend-3tx).
 *
 * De markering komt uit AS2 `Read`-activiteiten, en die zijn OPTELLEND: het
 * lezen van bericht N maakt niets anders ongelezen. Daarom is achteruit gaan
 * geen regel die iemand moet onthouden maar een eigenschap van het model --
 * markRead neemt het maximum. Een 'zet mijn markering op X' zou een toestel
 * dat een week uit stond je gelezen berichten weer op ongelezen laten zetten.
 */
export function readMarkers(slug) {
  try {
    return new Map(db.prepare('SELECT other, cursor FROM ap_read_markers WHERE slug = ?')
      .all(slug).map((r) => [r.other, r.cursor]));
  } catch { return new Map(); }
}

/**
 * Markeer een gesprek als gelezen tot en met dit bericht.
 *
 * Het object van de Read is een berichturi; welk gesprek dat is en waar het in
 * de tijd staat weet de server zelf, dus de client hoeft niets uit te rekenen
 * en kan er ook niet naast zitten.
 */
export function markRead(slug, objectUri) {
  try {
    const rij = db.prepare(`SELECT other, stamp, ref FROM (${CONVERSATION_UNION})
                             WHERE ref = @ref ORDER BY stamp DESC LIMIT 1`)
      .get({ slug, ref: String(objectUri || '') });
    if (!rij) return null;
    const cursor = `${rij.stamp}|${rij.ref}`;
    db.prepare(`INSERT INTO ap_read_markers (slug, other, cursor) VALUES (?,?,?)
                ON CONFLICT(slug, other) DO UPDATE SET cursor = MAX(cursor, excluded.cursor), at = CURRENT_TIMESTAMP`)
      .run(slug, rij.other, cursor);
    return { other: rij.other, cursor };
  } catch { return null; }
}

/**
 * Hoeveel er per gesprek nog ongelezen is, en of daar een zwaai bij zit.
 *
 * Een COUNT en geen bijgehouden getal (Barts besluit): niets om op te hogen
 * bij bezorging, niets om te verlagen bij lezen, en bij een verwijdering klopt
 * het vanzelf weer.
 *
 * Een zwaai telt apart, want dat is geen gesprek maar een zetje van een
 * guardian -- die hoort een eigen teken te krijgen en niet opgeteld te worden.
 * Eigen berichten tellen nooit mee: je hebt jezelf gelezen.
 */
export function unreadPerConversation(slug, { messagesAllowed = true, guardians = new Set() } = {}) {
  try {
    // DE POORT TELT MEE. Staat messages dicht, dan toont de app die berichten
    // niet -- en dan mag een badge ze ook niet aankondigen, want dat getal
    // vertelt precies wat de poort verbergt. Wat er altijd door mag telt wel:
    // het guardian-kanaal en de boei. Zelfde regel als bij de serialisatie.
    const rijen = db.prepare(`
      SELECT u.other AS other,
             COUNT(*) AS n,
             MAX(CASE WHEN m.wave = 1 THEN 1 ELSE 0 END) AS wave
        FROM (${CONVERSATION_UNION}) u
        LEFT JOIN ap_read_markers r ON r.slug = @slug AND r.other = u.other
        LEFT JOIN ap_mentions m ON m.slug = @slug AND m.object_uri = u.ref
       WHERE u.direction = 'in'
         AND (r.cursor IS NULL OR (u.stamp || '|' || u.ref) > r.cursor)
         AND (@open = 1 OR m.help_request = 1 OR u.other IN (SELECT value FROM json_each(@guardians)))
       GROUP BY u.other`)
      .all({ slug, open: messagesAllowed ? 1 : 0, guardians: JSON.stringify([...guardians]) });
    return new Map(rijen.map((r) => [r.other, { n: r.n, wave: !!r.wave }]));
  } catch { return new Map(); }
}

export function getDirectMessages(slug, limit) {
  try {
    return db.prepare(`
      SELECT ${MESSAGE_COLUMNS}
      FROM ap_mentions m
      WHERE m.slug = ? AND ${papMessageVisible('m', 'direct')}
        AND NOT EXISTS (SELECT 1 FROM ap_timeline t WHERE t.slug = m.slug AND t.id = m.object_uri)
      ORDER BY ${STEMPEL('COALESCE(m.published, m.created_at)')} DESC LIMIT ?`).all(slug, limit || 60);
  } catch { return []; }
}

/**
 * A stored stamp as an ISO instant. SQLite's CURRENT_TIMESTAMP writes
 * 'YYYY-MM-DD HH:MM:SS' in UTC, which Date.parse reads as LOCAL time; on a
 * server two hours ahead that dated every message two hours early and put the
 * conversation in the wrong order. A `published` from the wire is already ISO
 * and passes through untouched.
 */
export function isoStamp(v) {
  if (!v) return undefined;
  const s = String(v);
  if (/^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}$/.test(s)) return `${s.replace(' ', 'T')}Z`;
  const t = Date.parse(s);
  return Number.isFinite(t) ? new Date(t).toISOString() : undefined;
}

// Inbox C2S read: a timeline row's media_json ([{url, type}], written on the
// inbound Create) → AS2 `attachment` array, so a client (Shaer) can render a
// friend's images/audio/video natively, exactly like own outbox posts. The
// stored `type` is the mediaType and may be ''. Malformed JSON yields
// undefined and never blocks the item.
export function timelineAttachments(mediaJson) {
  try {
    const list = mediaJson ? JSON.parse(mediaJson) : [];
    const rows = (Array.isArray(list) ? list : [])
      .filter((m) => m && (m.url || m.mixtape))
      .map((m) => {
        if (m.mixtape) return m.mixtape;
        // Een PeerTube-stream: een speler die HLS kent krijgt de lijst zelf. Als
        // `Video`, zodat de videopoort hem herkent.
        const a = m.hls ? { type: 'Video', mediaType: 'application/vnd.apple.mpegurl', url: m.hls }
          : { type: 'Document', mediaType: m.type || undefined, url: m.url };
        if (m.name) a.name = m.name;
        if (m.poster) a.icon = { type: 'Image', url: m.poster }; // the video's still (shaer-zowq)
        return a;
      });
    return rows.length ? rows : undefined;
  } catch { return undefined; }
}

// FEP-9098 custom emojis. Inbound: keep the note's Emoji tags (as JSON) so we
// can serve them back. `extractEmojiTags` returns the JSON to store (or null);
// `timelineEmojis` turns the stored JSON back into an AS2 `tag` array for the
// C2S inbox read, so a client (Shaer) can render :shortcode: as an image.
export function extractEmojiTags(tag) {
  const arr = Array.isArray(tag) ? tag : (tag ? [tag] : []);
  const emojis = arr.filter((t) => t && (Array.isArray(t.type) ? t.type[0] : t.type) === 'Emoji'
    && typeof t.name === 'string' && t.icon);
  return emojis.length ? JSON.stringify(emojis) : null;
}
// ── Gate-filters voor de C2S-serialisatie (shaer-ahy.1, 8-8) ──────
//
// Dezelfde regel als bij de embeds: de poort zit bij de AFLEVERING. Een
// bijlage die de client alleen verbergt is wel degelijk geleverd, dus wat
// dicht is wordt hier nooit geserialiseerd. Puur, zodat de regels los van de
// routes te toetsen zijn.

/** Bijlagen door de beeld- en muziekpoort. Leeg wordt undefined, zoals de
 *  serialisatie dat overal doet. */
export function gateAttachments(atts, { images = true, audio = true, video = true } = {}) {
  if (!atts) return atts;
  const list = Array.isArray(atts) ? atts : [atts];
  const out = list.filter((a) => {
    const mt = String((a && a.mediaType) || '');
    if (!images && mt.startsWith('image/')) return false;
    if (!audio && (mt.startsWith('audio/') || a?.type === 'Audio' || a?.type === 'Mixtape')) return false;
    // Film hoorde hier ook thuis (shaer-mxh2) en stond er niet: met plaatjes en
    // muziek dicht kwam een video er nog steeds gewoon doorheen.
    if (!video && (mt.startsWith('video/') || (a && a.type === 'Video'))) return false;
    return true;
  }).map((a) => {
    if (images || a?.type !== 'Mixtape') return a;
    return {
      ...a, image: undefined, icon: undefined,
      orderedItems: Array.isArray(a.orderedItems)
        ? a.orderedItems.map((track) => ({ ...track, image: undefined, icon: undefined }))
        : a.orderedItems,
    };
  });
  return Array.isArray(atts) ? (out.length ? out : undefined) : out[0];
}

/** Tag-array zonder de FEP-9098 Emoji-tags, voor een dichte emoji-poort. De
 *  :shortcode: blijft als tekst staan -- dat is eerlijk: er STAAT iets, het
 *  wordt alleen niet als plaatje van een vreemde server gerenderd. */
export function stripEmojiTags(tags) {
  if (!Array.isArray(tags)) return tags;
  const out = tags.filter((t) => (Array.isArray(t && t.type) ? t.type[0] : (t && t.type)) !== 'Emoji');
  return out.length ? out : undefined;
}

export function timelineEmojis(emojiJson) {
  try { const arr = emojiJson ? JSON.parse(emojiJson) : null; return (Array.isArray(arr) && arr.length) ? arr : undefined; }
  catch { return undefined; }
}

// FEP-e232 object links (quotes / inline references). Inbound: keep the note's
// Link tags whose mediaType marks an AP object (the AS2-profiled ld+json, or
// activity+json as its equivalent) as JSON, so the C2S inbox read can serve
// them back and a client (Shaer) can render the quote/reference. Mirrors
// extractEmojiTags. Plain hyperlinks (text/html) and Mentions are dropped.
export function extractObjectLinkTags(tag) {
  const arr = Array.isArray(tag) ? tag : (tag ? [tag] : []);
  const links = arr.filter((t) => {
    if (!t || (Array.isArray(t.type) ? t.type[0] : t.type) !== 'Link') return false;
    if (typeof t.href !== 'string' || !t.href) return false;
    const mt = String(t.mediaType || '').toLowerCase();
    return (mt.startsWith('application/ld+json') && mt.includes('activitystreams'))
      || mt.startsWith('application/activity+json');
  });
  return links.length ? JSON.stringify(links) : null;
}
export function timelineObjectLinks(linkJson) {
  try { const arr = linkJson ? JSON.parse(linkJson) : null; return (Array.isArray(arr) && arr.length) ? arr : undefined; }
  catch { return undefined; }
}

// FEP-044f quote posts: a quote is usually NOT an FEP-e232 tag but an
// object-level property. FEP-044f §"how to recognise" lists them all:
// `quote` (the FEP property, a string or an embedded Link/object), and the
// de-facto `quoteUrl` (as:), `quoteUri` (fedibird), `_misskey_quote` (misskey).
// This returns the quoted object's URL from whichever is present.
export function extractQuoteUrl(note) {
  if (!note || typeof note !== 'object') return null;
  const q = note.quote ?? note.quoteUrl ?? note.quoteUri ?? note['_misskey_quote'];
  if (!q) return null;
  if (typeof q === 'string') return q || null;
  if (typeof q === 'object') return (typeof q.id === 'string' && q.id) || (typeof q.href === 'string' && q.href) || null;
  return null;
}

// The note's object-link tags for storage: real FEP-e232 Link tags PLUS any
// FEP-044f object-level quote, normalised to one FEP-e232-shaped Link (rel
// _misskey_quote) so the client's single object-link path renders them all.
// Deduped by href. Returns the JSON to store (or null if the note has neither).
export function extractLinkJson(note) {
  const links = [];
  const fromTag = extractObjectLinkTags(note && note.tag);
  if (fromTag) { try { links.push(...JSON.parse(fromTag)); } catch { /* ignore */ } }
  const qUrl = extractQuoteUrl(note);
  if (qUrl && !links.some((l) => l && l.href === qUrl)) {
    links.push({ type: 'Link', mediaType: 'application/activity+json', href: qUrl,
      rel: ['https://misskey-hub.net/ns#_misskey_quote'], name: qUrl });
  }
  return links.length ? JSON.stringify(links) : null;
}

// The URL of the quoted post, from either an object-level quote (FEP-044f) or a
// quote-rel FEP-e232 Link tag. Used to resolve the embedded quote card.
export function quoteHrefOf(note) {
  const direct = extractQuoteUrl(note);
  if (direct) return direct;
  const arr = Array.isArray(note && note.tag) ? note.tag : (note && note.tag ? [note.tag] : []);
  for (const t of arr) {
    if (!t || (Array.isArray(t.type) ? t.type[0] : t.type) !== 'Link' || typeof t.href !== 'string') continue;
    const rel = Array.isArray(t.rel) ? t.rel : (t.rel ? [t.rel] : []);
    if (rel.some((r) => /quote/i.test(String(r)))) return t.href;
  }
  return null;
}

// Turn the stored quote snapshot back into the object the C2S inbox read serves
// as `shaer:quote`, so the client can render the embedded quote card.
export function timelineQuote(quoteJson) {
  try { const q = quoteJson ? JSON.parse(quoteJson) : null; return (q && typeof q === 'object') ? q : undefined; }
  catch { return undefined; }
}
