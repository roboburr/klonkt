/**
 * De sleutelcache (shaer-94pb, punt 6): actor -> het actor-document waarmee een
 * handtekening al eens klopte.
 *
 * Zonder dit haalt verifyRequest bij ELK binnenkomend verzoek de sleutel van de
 * afzender opnieuw op. Een server die tien dingen per minuut aflevert, kost tien
 * ophaalacties per minuut, en sinds authorized fetch zijn dat vaak ondertekende
 * verzoeken -- precies wat we zo zuinig mogelijk willen houden. Een sleutel is
 * publiek en voor iedereen dezelfde, dus wie hem ophaalde doet er niet toe.
 *
 * Zoals Mastodon: bewaren, en opnieuw ophalen als een handtekening er niet mee
 * klopt (de afzender kan zijn sleutel vervangen hebben). Dat opnieuw ophalen is
 * per actor begrensd, want een kapotte handtekening kan iedereen sturen: zonder
 * grens is "klopt niet, haal opnieuw" weer een ophaalactie per verzoek, en
 * bepaalt een vreemde opnieuw hoe vaak wij aankloppen.
 *
 * Wat erin komt is wat verifyRequest toch al zou gebruiken: het document zoals
 * het van het adres van de actor kwam, met een sleutel die bij de keyId en de
 * actor hoort. Dus niet alleen na een geslaagde handtekening: als een actor zijn
 * sleutel vervangt en de eerste handtekening daarna kapot is, is het nieuwe
 * document nog steeds het juiste om te bewaren.
 *
 * In het geheugen, per proces. Na een herstart is hij leeg; dan kost het één
 * ophaalactie per actor, zoals nu bij elk verzoek.
 */

const TTL_MS = 12 * 60 * 60 * 1000;
const OPNIEUW_MS = 60 * 1000;
const MAX = 2000;
// Een actor-document is meestal een paar kB. Een uitschieter (honderden
// attachment-velden) laten we liever lopen dan dat hij de cache opblaast.
const MAX_BYTES = 64 * 1024;

const cache = new Map();   // actor-URL -> { doc, tot, herhaald }

export function getCachedActorKey(actorUrl, nu = Date.now()) {
  const e = cache.get(actorUrl);
  if (!e) return null;
  if (e.tot <= nu) { cache.delete(actorUrl); return null; }
  // Map houdt invoegvolgorde aan: opnieuw invoegen maakt hem de jongste (LRU).
  cache.delete(actorUrl);
  cache.set(actorUrl, e);
  return e.doc;
}

export function rememberActorKey(actorUrl, doc, nu = Date.now()) {
  if (!actorUrl || !doc || !doc.publicKey || !doc.publicKey.publicKeyPem) return;
  try { if (JSON.stringify(doc).length > MAX_BYTES) return; } catch { return; }
  const oud = cache.get(actorUrl);
  cache.delete(actorUrl);
  cache.set(actorUrl, { doc, tot: nu + TTL_MS, herhaald: oud ? oud.herhaald : 0 });
  while (cache.size > MAX) cache.delete(cache.keys().next().value);
}

/**
 * Mag de sleutel van deze actor nu opnieuw worden opgehaald, omdat een
 * handtekening niet klopte met wat we bewaarden? Eén keer per minuut per actor;
 * het antwoord telt meteen als een poging.
 */
export function mayRefetchActorKey(actorUrl, nu = Date.now()) {
  const e = cache.get(actorUrl);
  if (!e) return true;
  if (nu - e.herhaald < OPNIEUW_MS) return false;
  e.herhaald = nu;
  return true;
}

/** Vergeten: de actor stuurde een nieuw profiel, verdween of verhuisde. */
export function forgetActorKey(actorUrl) {
  if (actorUrl) cache.delete(actorUrl);
}

/** Voor de toetsen. */
export function clearActorKeyCache() { cache.clear(); }
export function actorKeyCacheSize() { return cache.size; }
