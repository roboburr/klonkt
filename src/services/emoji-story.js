/**
 * Emoji Story (shaer-4tnc.3): een raster van 25 bij 25 met emoji erop, en per
 * emoji een optionele gedachtenballon. Shaer legt hem; hier komt hij binnen.
 *
 * Wat er op de Note staat, in drie vormen (Barts keuze, 6-12):
 *   - `shaer:emojiStory`: de BRON, deze JSON. Wat Shaer en Klonkt lezen om hem
 *     te tekenen, en waarmee hij later verder kan.
 *   - de content: een HTML-tabel, voor het web en wie tabellen toont.
 *   - een PNG als bijlage, voor de rest van het fediverse (Mastodon haalt een
 *     tabel weg). `render` in de bron wijst die bijlage aan, zodat wie de bron
 *     heeft hem kan overslaan -- ons eigen web incluis.
 *
 * Deze module controleert alleen de vorm. Wat erin staat wordt nergens als
 * HTML neergezet: de tabel in de content gaat door de gewone sanitizer.
 */

export const STORY_SIZE = 25;
const MAX_EMOJI = 16;     // code units: een emoji met huidskleur en ZWJ past ruim
const MAX_BUBBLE = 140;

/** De bron zoals hij bewaard en uitgestuurd mag worden, of null. */
export function normalizeEmojiStory(raw) {
  if (!raw || typeof raw !== 'object' || !Array.isArray(raw.cells)) return null;
  const gezien = new Set();
  const cells = [];
  for (const c of raw.cells.slice(0, STORY_SIZE * STORY_SIZE)) {
    if (!c || typeof c !== 'object') continue;
    const r = Number(c.r);
    const k = Number(c.c);
    if (!Number.isInteger(r) || !Number.isInteger(k) || r < 0 || k < 0 || r >= STORY_SIZE || k >= STORY_SIZE) continue;
    // Geen stuurtekens; verder is een emoji wat de client zegt dat het is.
    const e = typeof c.e === 'string' ? c.e.replace(/[\u0000-\u001f\u007f]/g, '').trim() : '';
    if (!e || e.length > MAX_EMOJI) continue;
    const plek = `${r}:${k}`;
    if (gezien.has(plek)) continue;
    gezien.add(plek);
    const cel = { r, c: k, e };
    const b = typeof c.b === 'string' ? c.b.replace(/[\u0000-\u001f\u007f]/g, ' ').trim().slice(0, MAX_BUBBLE) : '';
    if (b) cel.b = b;
    cells.push(cel);
  }
  if (!cells.length) return null;
  cells.sort((a, b) => a.r - b.r || a.c - b.c);
  const uit = { v: 1, cols: STORY_SIZE, rows: STORY_SIZE, cells };
  // Alleen een eigen upload, net als de bijlagen zelf.
  if (typeof raw.render === 'string' && /^\/media\/[\w./-]+$/.test(raw.render)) uit.render = raw.render;
  return uit;
}

/** Uit de kolom; null bij niets of onzin. */
export function parseEmojiStory(json) {
  if (!json) return null;
  try { return normalizeEmojiStory(JSON.parse(json)); } catch { return null; }
}
