/**
 * De themakleur (SkyPalette): één gekozen kleur die de hele ward kleurt.
 *
 * De acht presets en de luminantie-regel komen LETTERLIJK uit Shaer (iOS is de
 * bron): dezelfde kleuren, en dezelfde beslissing welke tekst erop leesbaar is
 * (donker op licht, wit op de rest). Een handgehouden lijstje zou uit de pas
 * gaan lopen; luminantie beslist.
 *
 * Opgeslagen in localStorage, per apparaat, net als in de app.
 */
'use strict';

export const PRESETS = [
  0x5A32E6, // paars, de vertrouwde
  0x1E6AE1, // oceaan
  0x0E9B8A, // zeegroen
  0x2E7D32, // bos
  0xF59E0B, // zon
  0xFF6B4A, // koraal
  0xE255A1, // roze
  0x1F2937, // nacht
];
export const PRESET_NAMES = [
  'Paars',
  'Oceaan',
  'Zeegroen',
  'Bos',
  'Zon',
  'Koraal',
  'Roze',
  'Nacht',
];
const FALLBACK = 0x5A32E6;
const KEY = 'ward.skyColor';

const hex = (rgb) => '#' + rgb.toString(16).padStart(6, '0');

/** Wit of donker, wat leesbaar is op deze kleur. Zelfde som als in de app. */
export function onSky(rgb) {
  const r = ((rgb >> 16) & 0xff) / 255;
  const g = ((rgb >> 8) & 0xff) / 255;
  const b = (rgb & 0xff) / 255;
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return lum > 0.5 ? '#1f2430' : '#ffffff';
}

/** De opgeslagen kleur, of de vertrouwde paarse als er nog niets gekozen is. */
export function loadColor() {
  const v = parseInt(localStorage.getItem(KEY) || '', 10);
  return Number.isFinite(v) && v >= 0 && v <= 0xffffff ? v : FALLBACK;
}

/**
 * De kleur toepassen zoals Shaers SkyBackdrop: de gekozen kleur als rijke
 * hemel-gradient die naar onderen verdiept (base -> mix met 45% zwart), waar
 * de avatarhemel en de frosted-glass kaarten op zweven.
 */
export function applyColor(rgb) {
  const root = document.documentElement.style;
  const base = hex(rgb);
  const r = (rgb >> 16) & 0xff, g = (rgb >> 8) & 0xff, b = rgb & 0xff;
  const mixBlack = (f) => `rgb(${Math.round(r * (1 - f))},${Math.round(g * (1 - f))},${Math.round(b * (1 - f))})`;
  const mixWhite = (f) => `rgb(${Math.round(r + (255 - r) * f)},${Math.round(g + (255 - g) * f)},${Math.round(b + (255 - b) * f)})`;

  root.setProperty('--accent', base);
  root.setProperty('--accent-rgb', `${r}, ${g}, ${b}`);
  root.setProperty('--on-accent', onSky(rgb));
  root.setProperty('--bg-top', mixWhite(0.06));
  root.setProperty('--bg-mid', base);
  root.setProperty('--bg-bottom', mixBlack(0.45));
  root.setProperty('--sky-glow', `rgba(${Math.min(255, r + 72)},${Math.min(255, g + 72)},${Math.min(255, b + 72)},0.34)`);

  const meta = document.querySelector?.('meta[name="theme-color"]');
  if (meta) meta.setAttribute('content', base);
}

export function saveColor(rgb) {
  localStorage.setItem(KEY, String(rgb));
  applyColor(rgb);
}
