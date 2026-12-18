/**
 * related-posts.js — de drie kaarten onder een post (shaer-69g2).
 *
 * Eerst kwamen die alleen van de eigen site. Nu ook uit de Cirkel: wie je
 * uitlicht en wat je boostte. Uit DEZELFDE lezing als /cirkel (getCirkelPosts),
 * want de vraag wat er van een ander openbaar op jouw site mag staan is daar
 * al beantwoord en hoort geen tweede antwoord te krijgen.
 */
import { hashtagsIn, normalizeTags, tagKey } from './ap-core.js';
import { isoStamp } from './ap-timeline.js';
import { cirkelCard, htmlToText, tidySnippet } from './cirkel-card.js';

// "#12" in een tekst is een nummer en geen onderwerp.
const sleutels = (tags) => new Set(tags.map(tagKey).filter((k) => k && !/^\d+$/.test(k)));

/** De tags van een eigen post, uit zijn tagveld. */
export function eigenTags(raw) {
  return sleutels(normalizeTags(raw));
}

/**
 * De tags van een vreemde note, uit zijn lijf: ap_timeline bewaart ze niet
 * apart. Een blokeinde is een spatie, een inline-tag niets -- Mastodon schrijft
 * `#<span>Fediverse</span>`, en met een spatie ertussen is dat geen hashtag meer.
 */
export function noteTags(html) {
  return sleutels(hashtagsIn(String(html || '')
    .replace(/<\/?(?:br|p|div|li|ul|ol|blockquote|h[1-6])\b[^>]*>/gi, ' ')
    .replace(/<[^>]+>/g, '')));
}

/** Cirkel-rijen als kandidaten; `overslaan(rij)` houdt er een buiten. */
export function cirkelKandidaten(rows, overslaan = () => false) {
  return rows.filter((r) => !overslaan(r)).map((r) => {
    const kaart = cirkelCard(r);
    // Onder een waarschuwing hoort de tekst niet alsnog als titel te staan.
    if (kaart.nsfw && kaart.content_warning) kaart.title = kaart.content_warning;
    return { ...kaart, _tags: noteTags(r.content) };
  }).filter((k) => k.external_url);
}

/**
 * Een titel voor een eigen post zonder titel (een post uit de app), uit zijn
 * tekst -- maar alleen als die openbaar is: van een vriendenpost staat er in
 * een lijst nooit iets uit de tekst (shaer-8zew).
 */
export function eigenTitel(p) {
  if (p.title) return p.title;
  const openbaar = !p.fan_only && (p.ap_visibility || 'public') === 'public';
  if (!openbaar) return '';
  const tekst = tidySnippet(htmlToText(p.content));
  return tekst.length > 64 ? tekst.slice(0, 63).replace(/\s+\S*$/, '') + '…' : tekst;
}

/**
 * Kies er `aantal`. Wat een tag deelt gaat voor, de meeste gedeelde eerst, en
 * dan telt niet van wie het is. Is dat te weinig, dan vult aan wat qua datum
 * het dichtst bij `rond` ligt -- de post die je leest (shaer-m9ba). Eerst was
 * dat het nieuwste, en omdat bijna geen post tags heeft stonden er onder elke
 * post dezelfde drie. Om en om, want een Cirkel post vaker dan jij en zou je
 * eigen werk er anders altijd uit duwen (en andersom op een site die zelf veel
 * plaatst). Zonder `rond`: het nieuwste, zoals het was.
 */
export function kiesVerwant({ tags, eigen = [], cirkel = [], aantal = 3, rond = null }) {
  // isoStamp: een eigen stempel zonder zone is UTC, en Date.parse leest lokaal.
  const tijd = (p) => Date.parse(isoStamp(p.published_at)) || 0;
  const raak = (p) => [...p._tags].filter((k) => tags.has(k)).length;
  const alles = [
    ...eigen.map((p) => ({ p, van: 'eigen', raak: raak(p) })),
    ...cirkel.map((p) => ({ p, van: 'cirkel', raak: raak(p) })),
  ].sort((a, b) => b.raak - a.raak || tijd(b.p) - tijd(a.p));

  const uit = alles.filter((x) => x.raak > 0).slice(0, aantal);
  const anker = rond ? Date.parse(isoStamp(rond)) : NaN;
  const rest = alles.filter((x) => !x.raak);
  if (Number.isFinite(anker)) rest.sort((a, b) => Math.abs(tijd(a.p) - anker) - Math.abs(tijd(b.p) - anker) || tijd(b.p) - tijd(a.p));
  while (uit.length < aantal && rest.length) {
    const n = (van) => uit.filter((x) => x.van === van).length;
    const minst = n('eigen') === n('cirkel') ? null : (n('eigen') < n('cirkel') ? 'eigen' : 'cirkel');
    const i = minst ? rest.findIndex((x) => x.van === minst) : 0;
    uit.push(...rest.splice(Math.max(0, i), 1));
  }
  return uit.map(({ p: { _tags, ...kaart } }) => kaart);
}
