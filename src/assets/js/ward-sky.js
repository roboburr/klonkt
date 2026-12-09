/**
 * De avatarhemel: het model en de tekenlaag, met een naad ertussen.
 *
 * DE NAAD IS HET PUNT. `orbitPlacement` en `nearestFace` zijn pure wiskunde en
 * bestaan al in Swift en Kotlin; dit is de derde schrijving en dus de derde
 * kans op drift. Daarom staan ze hier apart, met dezelfde tests als daar, en
 * raakt de renderer ze niet aan. Blijkt Canvas 2D ooit te krap bij duizenden
 * gezichten, dan vervangt een WebGL-variant alleen `SkyRenderer` en merkt de
 * rest er niets van.
 *
 * Waarom Canvas en (nog) geen engine: de rem is niet het aantal sprites maar
 * het aantal texturen. Alle avatars gaan één keer in een atlas (één offscreen
 * canvas), en daarna is elk gezicht een `drawImage` uit datzelfde plaatje.
 */
'use strict';

const GOLDEN = Math.PI * (3 - Math.sqrt(5));

/**
 * Waar elk gezicht hangt, in eenheden van één avatarcel, met de oorsprong in
 * het midden. Hoe verder van het midden, hoe langer geleden je iets van
 * diegene hoorde: log-geschaald, want het verschil tussen een uur en een dag
 * telt zwaarder dan tussen een jaar en een jaar-en-een-dag.
 *
 * Letterlijke port van de Kotlin- en Swift-versie, inclusief de push-apart.
 */
export function orbitPlacement(agesMs) {
  const n = agesMs.length;
  if (!n) return [];
  const logs = agesMs.map((a) => Math.log(1 + Math.max(0, a) / 3600000));
  const lo = Math.min(...logs);
  const hi = Math.max(...logs);
  const norm = logs.map((l) => (hi > lo ? (l - lo) / (hi - lo) : 0.5));
  // De ruimte groeit met de drukte, zodat de push-apart convergeert in plaats
  // van tegen zichzelf te duwen.
  const spread = Math.max(3, Math.sqrt(n) * 1.1);
  // De hoek volgt de RANG in tijd, zodat mensen die kort na elkaar schreven
  // niet op een hoop komen.
  const rank = new Map(
    agesMs.map((a, i) => [i, a]).sort((p, q) => p[1] - q[1]).map(([i], r) => [i, r]),
  );
  const xs = new Float64Array(n);
  const ys = new Float64Array(n);
  for (let i = 0; i < n; i++) {
    const r = 1.4 + norm[i] * spread;
    const a = (rank.get(i) ?? i) * GOLDEN;
    xs[i] = r * Math.cos(a);
    ys[i] = r * Math.sin(a);
  }
  const minD = 1.15;
  for (let pass = 0; pass < 120; pass++) {
    let moved = false;
    for (let i = 0; i < n; i++) {
      for (let j = i + 1; j < n; j++) {
        const dx = xs[j] - xs[i];
        const dy = ys[j] - ys[i];
        const d = Math.sqrt(dx * dx + dy * dy);
        if (d < minD) {
          moved = true;
          const push = (minD - d) / 2 + 1e-3;
          // Precies samenvallende plekken splitsen langs hun eigen indexhoek.
          const ux = d > 1e-6 ? dx / d : Math.cos(i * GOLDEN);
          const uy = d > 1e-6 ? dy / d : Math.sin(i * GOLDEN);
          xs[i] -= ux * push; ys[i] -= uy * push;
          xs[j] += ux * push; ys[j] += uy * push;
        }
      }
    }
    if (!moved) break;
  }
  return Array.from({ length: n }, (_, i) => ({ x: xs[i], y: ys[i] }));
}

/**
 * Het gezicht dat het dichtst bij een punt ligt, of null als je ernaast mikte.
 *
 * Dezelfde rekensom als de plaatsing, ZONDER de ademhaling: die beweegt hooguit
 * een paar pixels en zou de treffer alleen maar grillig maken.
 */
export function nearestFace(px, py, spots, { cx, cy, cell, scale, panX, panY }) {
  const reach = (cell / 2) * Math.min(Math.max(scale, 0.5), 1.6);
  let best = -1;
  let bestD = Infinity;
  for (let i = 0; i < spots.length; i++) {
    const x = cx + panX + spots[i].x * cell * scale;
    const y = cy + panY + spots[i].y * cell * scale;
    const d = Math.hypot(px - x, py - y);
    if (d <= reach && d < bestD) { best = i; bestD = d; }
  }
  return best < 0 ? null : best;
}

/* ── De tekenlaag ─────────────────────────────────────────────────────────
   Alles hieronder raakt de DOM en is dus vervangbaar; alles hierboven niet. */

const CELL = 92;          // één avatarcel, zelfde maat als in de apps
const FACE = 44;          // de tekening zelf
const ATLAS_PAD = 4;

/**
 * Eén canvas met alle avatars naast elkaar, zodat tekenen één drawImage is.
 *
 * Tekent eerst direct voor elk gezicht de initiaal-schijf, en schildert elke
 * foto er direct overheen zodra hij binnenkomt (zonder `crossOrigin`: we lezen
 * nooit pixels terug uit de atlas, dus een remote server zonder CORS-header
 * hoeft een avatar niet kapot te maken — en één trage server houdt de rest van
 * de hemel niet meer op).
 */
function buildAtlas(faces, accent) {
  const size = FACE * 2;                       // retina-scherp
  const cols = Math.max(1, Math.ceil(Math.sqrt(faces.length || 1)));
  const rows = Math.max(1, Math.ceil((faces.length || 1) / cols));
  const atlas = document.createElement('canvas');
  atlas.width = cols * (size + ATLAS_PAD);
  atlas.height = rows * (size + ATLAS_PAD);
  const g = atlas.getContext('2d');

  const drawInitial = (f, x, y) => {
    // Geen plaatje (of nog aan het laden)? Dan de eerste letter op een
    // gekleurde schijf: een gezicht zonder foto is nog steeds een persoon.
    g.save();
    g.clearRect(x, y, size, size);
    g.beginPath(); g.arc(x + size / 2, y + size / 2, size / 2, 0, Math.PI * 2); g.clip();
    g.fillStyle = accent || '#5a32e6'; g.fillRect(x, y, size, size);
    g.fillStyle = '#fff';
    g.font = `600 ${size * 0.45}px system-ui, sans-serif`;
    g.textAlign = 'center'; g.textBaseline = 'middle';
    g.fillText((f.name || '?').replace(/^@/, '').trim().charAt(0).toUpperCase() || '?', x + size / 2, y + size / 2);
    g.restore();
  };

  const loads = faces.map((f, i) => {
    const col = i % cols;
    const row = Math.floor(i / cols);
    const x = col * (size + ATLAS_PAD);
    const y = row * (size + ATLAS_PAD);
    f.atlas = { x, y, size };

    drawInitial(f, x, y);
    if (!f.icon) return Promise.resolve();

    return new Promise((done) => {
      const img = new Image();
      img.decoding = 'async';
      img.onload = () => {
        const iw = img.naturalWidth || img.width || size;
        const ih = img.naturalHeight || img.height || size;
        // Center-crop (object-fit: cover) zodat niet-vierkante avatars niet vervormen.
        const side = Math.min(iw, ih);
        const sx = (iw - side) / 2;
        const sy = (ih - side) / 2;
        g.save();
        g.clearRect(x, y, size, size);
        g.beginPath(); g.arc(x + size / 2, y + size / 2, size / 2, 0, Math.PI * 2); g.clip();
        g.drawImage(img, sx, sy, side, side, x, y, size, size);
        g.restore();
        done();
      };
      img.onerror = () => done();
      img.src = f.icon;
    });
  });

  return { atlas, ready: Promise.all(loads) };
}

/**
 * Slik de click van deze tik in, waar die ook landt.
 *
 * Een tik op de hemel opent een laag OVER de hemel: het gesprek of de
 * vriendenkiezer. Op een telefoon komt de click van diezelfde tik pas na
 * pointerup, en de browser kijkt dan opnieuw wat er onder de vinger ligt: niet
 * meer het canvas, maar die net geopende laag. Lag daar een link, zoals de
 * @-vermelding aan het begin van een bericht, dan liep de PWA bij een tik op
 * een gezicht weg naar een profielpagina. Of de tik viel naast de bubbels en
 * sloot het gesprek meteen weer.
 *
 * Komt er geen click (niet elke browser stuurt er een), dan ruimt de timer de
 * luisteraar op, zodat een latere echte tik gewoon werkt.
 */
export function swallowNextClick(win = window, ms = 700) {
  let timer = null;
  const stop = (e) => {
    e.preventDefault();
    e.stopPropagation();
    clearTimeout(timer);
  };
  win.addEventListener('click', stop, { capture: true, once: true });
  timer = setTimeout(() => win.removeEventListener('click', stop, { capture: true }), ms);
}

export class SkyRenderer {
  /**
   * @param {HTMLCanvasElement} canvas
   * @param {(index:number)=>void} onPick  een gezicht aangetikt
   */
  constructor(canvas, onPick, onNew) {
    this.canvas = canvas;
    this.g = canvas.getContext('2d');
    this.onPick = onPick;
    // De (+) in het midden: de deur naar iemand NIEUW. Hij zit op de
    // OORSPRONG van het veld en pant en zoomt met de gezichten mee, zodat hij
    // altijd het midden van de vliegende avatars is, waar de hemel ook heen
    // drijft. De plaatsing houdt daar bewust ruimte vrij (elk gezicht hangt
    // minstens 1.4 cel naar buiten).
    this.onNew = onNew;
    this.faces = [];
    this.spots = [];
    this.scale = 1;
    this.panX = 0;
    this.panY = 0;
    this.running = false;
    this.interactive = false;
    this.hovered = null;
    this._labelAlpha = 0;
    this._resetAnim = null;
    this._lastEmptyTap = 0;
    this._wire();
  }

  /** @param {{name:string, icon:string|null, ageMs:number}[]} faces */
  async setFaces(faces) {
    this.faces = faces;
    this.spots = orbitPlacement(faces.map((f) => f.ageMs));
    const built = buildAtlas(faces, this._accent());
    this.atlas = built.atlas;
    this._resize();
    await built.ready;
  }

  /** De themakleur uit de CSS-variabele, voor de placeholder-schijfjes. */
  _accent() {
    return getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || '#5a32e6';
  }

  /** Het thema veranderde: de letters-op-schijf opnieuw in het nieuwe accent. */
  async reskin() {
    if (!this.faces.length) return;
    const built = buildAtlas(this.faces, this._accent());
    this.atlas = built.atlas;
    await built.ready;
  }

  /** Welk gezicht onder de zwaai-hand oplicht (of null). */
  setHover(idx) {
    this.hovered = idx == null ? null : idx;
  }

  /** Publiek mikken, voor de zwaai-hand: zelfde rekensom als een tik. */
  pick(px, py) {
    return nearestFace(px, py, this.spots, {
      cx: this.w / 2, cy: this.h / 2, cell: CELL, scale: this.scale,
      panX: this.panX, panY: this.panY,
    });
  }

  /** Terug naar het midden en net genoeg uitgezoomd om iedereen te zien. */
  fitView() {
    let maxR = 2.2;
    for (const sp of this.spots) {
      const d = Math.hypot(sp.x, sp.y);
      if (d > maxR) maxR = d;
    }
    const usable = Math.min(this.w || 400, this.h || 400) * 0.42;
    const targetScale = this._clampScale(Math.min(1, usable / ((maxR + 0.9) * CELL)));
    this._resetAnim = {
      start: performance.now(),
      dur: 340,
      fromPanX: this.panX,
      fromPanY: this.panY,
      fromScale: this.scale,
      toScale: targetScale,
    };
  }

  start() {
    if (!this.running) {
      this._resize();
      this.running = true;
      this._loop();
    }
  }
  stop() { this.running = false; }

  /** Publiek herschalen, bijv. bij openen van de berichtenstand. */
  resize() { this._resize(); }

  /** Zoomen rond het midden van de hemel (bijv. via toetsenbord + / -). */
  zoomBy(factor) {
    this._resetAnim = null;
    this._zoomAround((this.w || 0) / 2, (this.h || 0) / 2, factor);
  }

  _resize() {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const r = this.canvas.getBoundingClientRect();
    this.canvas.width = Math.max(1, r.width * dpr);
    this.canvas.height = Math.max(1, r.height * dpr);
    this.g.setTransform(dpr, 0, 0, dpr, 0, 0);
    this.w = r.width; this.h = r.height;
  }

  _loop() {
    if (!this.running) return;
    this._draw(performance.now());
    requestAnimationFrame(() => this._loop());
  }

  _fitLabel(g, text, maxW) {
    if (g.measureText(text).width <= maxW) return text;
    let lo = 0, hi = text.length;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (g.measureText(text.slice(0, mid) + '…').width <= maxW) lo = mid;
      else hi = mid - 1;
    }
    return text.slice(0, Math.max(1, lo)) + '…';
  }

  _draw(t) {
    const { g } = this;
    g.clearRect(0, 0, this.w, this.h);

    // Zacht terugglijden na een dubbeltik op een lege plek in de hemel.
    if (this._resetAnim) {
      const a = this._resetAnim;
      const p = Math.min(1, (t - a.start) / a.dur);
      const e = 1 - Math.pow(1 - p, 3);
      this.panX = a.fromPanX * (1 - e);
      this.panY = a.fromPanY * (1 - e);
      this.scale = a.fromScale + (a.toScale - a.fromScale) * e;
      if (p >= 1) this._resetAnim = null;
    }

    // Naamlabels en volle helderheid vloeien zacht in bij berichtenstand.
    const wantLabel = this.interactive ? 1 : 0;
    this._labelAlpha += (wantLabel - this._labelAlpha) * 0.14;
    if (Math.abs(wantLabel - this._labelAlpha) < 0.005) this._labelAlpha = wantLabel;

    const cx = this.w / 2;
    const cy = this.h / 2;
    // Eén gedeelde klok, elk gezicht zijn eigen fase: de hemel ademt zonder in
    // de pas te lopen. Zelfde beweging als in de apps (zeven punten, negen sec).
    const phase = ((t / 9000) % 1) * Math.PI * 2;
    const s = Math.min(Math.max(this.scale, 0.5), 1.6);
    const draw = FACE * s;

    // De (+) eerst, dan de gezichten eroverheen als het krap wordt.
    if (this._labelAlpha > 0.02 && this.onNew) {
      const px = cx + this.panX;
      const py = cy + this.panY;
      const pr = 22 * s;
      g.save();
      g.globalAlpha = this._labelAlpha;
      g.shadowColor = 'rgba(10, 14, 28, 0.28)';
      g.shadowBlur = 16 * s;
      g.shadowOffsetY = 4 * s;
      g.beginPath(); g.arc(px, py, pr, 0, Math.PI * 2);
      g.fillStyle = 'rgba(255,255,255,0.94)'; g.fill();
      g.shadowColor = 'transparent';
      g.strokeStyle = 'rgba(255,255,255,0.55)';
      g.lineWidth = 1.5;
      g.stroke();
      g.strokeStyle = '#141926';
      g.lineWidth = Math.max(2, 2.8 * s);
      g.lineCap = 'round';
      g.beginPath();
      g.moveTo(px - pr * 0.42, py); g.lineTo(px + pr * 0.42, py);
      g.moveTo(px, py - pr * 0.42); g.lineTo(px, py + pr * 0.42);
      g.stroke();
      g.restore();
    }

    if (!this.atlas || !this.spots.length) return;

    const faceAlpha = 0.72 + 0.28 * this._labelAlpha;
    const fontSize = Math.max(9.5, 11.5 * s);
    const labelMaxW = 88 * s;

    for (let i = 0; i < this.spots.length; i++) {
      const wob = { x: Math.sin(phase + i * 0.9) * 7, y: Math.cos(phase + i * 1.3) * 7 };
      const x = cx + this.panX + (this.spots[i].x * CELL + wob.x) * this.scale;
      const y = cy + this.panY + (this.spots[i].y * CELL + wob.y) * this.scale;
      // Buiten beeld niet tekenen: dat is de goedkoopste optimalisatie en de
      // enige die bij duizenden gezichten echt telt.
      if (x < -draw * 2 || y < -draw * 2 || x > this.w + draw * 2 || y > this.h + draw * 2) continue;

      const hot = this.interactive && this.hovered === i;
      const d = hot ? draw * 1.12 : draw;
      const r = d / 2;
      const a = this.faces[i].atlas;

      g.save();
      g.globalAlpha = hot ? 1 : faceAlpha;

      // De ring rond het gekozen doel (zoals Shaers SkyFace): buiten de bol,
      // met lucht ertussen zodat het gezicht heel blijft.
      if (hot) {
        g.save();
        g.shadowColor = 'rgba(0, 0, 0, 0.35)';
        g.shadowBlur = 10;
        g.strokeStyle = '#ffffff';
        g.lineWidth = Math.max(2.5, 3 * s);
        g.beginPath();
        g.arc(x, y, r + 6 * s, 0, Math.PI * 2);
        g.stroke();
        g.restore();
      }

      // Zachte schaduw + glazen randje zodat elk gezicht loskomt van de hemel.
      g.save();
      g.shadowColor = 'rgba(10, 14, 28, 0.28)';
      g.shadowBlur = 12 * s;
      g.shadowOffsetY = 3 * s;
      g.beginPath();
      g.arc(x, y, r, 0, Math.PI * 2);
      g.fillStyle = 'rgba(255, 255, 255, 0.14)';
      g.fill();
      g.restore();

      g.drawImage(this.atlas, a.x, a.y, a.size, a.size, x - r, y - r, d, d);

      g.beginPath();
      g.arc(x, y, r, 0, Math.PI * 2);
      g.strokeStyle = hot ? 'rgba(255, 255, 255, 0.92)' : 'rgba(255, 255, 255, 0.45)';
      g.lineWidth = hot ? 2 : 1.25;
      g.stroke();

      // De naam onder het gezicht met zachte halo, zoals Shaers SkyFace.
      if (this._labelAlpha > 0.04 && this.faces[i].name) {
        g.globalAlpha = this._labelAlpha;
        g.font = `600 ${fontSize}px system-ui, -apple-system, "Segoe UI", Roboto, sans-serif`;
        g.textAlign = 'center';
        g.textBaseline = 'top';
        g.shadowColor = 'rgba(0, 0, 0, 0.58)';
        g.shadowBlur = 5;
        g.shadowOffsetY = 1;
        g.fillStyle = '#ffffff';
        const label = this._fitLabel(g, this.faces[i].name, labelMaxW);
        g.fillText(label, x, y + r + 5 * s);
      }
      g.restore();
    }
  }

  /** De schaal binnen zijn grenzen. Eén plek, zodat wiel en pinch gelijk zijn. */
  _clampScale(s) { return Math.min(Math.max(s, 0.2), 2.5); }

  /**
   * Zoomen ROND een schermpunt, niet rond het canvas-midden: de wereld onder
   * je vingers (of je muis) blijft staan, zodat de hemel zich als een kaart
   * gedraagt in plaats van onder je weg te schuiven.
   */
  _zoomAround(px, py, factor) {
    const next = this._clampScale(this.scale * factor);
    const cx = this.w / 2, cy = this.h / 2;
    // Het wereldpunt onder (px,py) mag na de zoom op dezelfde plek blijven.
    const worldX = (px - cx - this.panX) / this.scale;
    const worldY = (py - cy - this.panY) / this.scale;
    this.panX = px - cx - worldX * next;
    this.panY = py - cy - worldY * next;
    this.scale = next;
  }

  _wire() {
    const c = this.canvas;
    // Alle vingers die nu op de hemel liggen. Eén = pannen of tikken, twee =
    // knijpen. Een Map want pointers komen en gaan in willekeurige volgorde.
    const pts = new Map();
    let moved = 0;                 // hoeveel de ENE vinger bewoog (tik vs sleep)
    let pinchDist = 0;             // vingerafstand bij het begin van een knijp
    let pinchMid = null;           // middelpunt tijdens een knijp (voor tegelijk pannen)
    let becamePinch = false;       // ooit twee vingers? dan geen tik aan het eind

    const local = (e) => {
      const r = c.getBoundingClientRect();
      return { x: e.clientX - r.left, y: e.clientY - r.top };
    };
    const twoPointerState = () => {
      const [a, b] = [...pts.values()];
      return {
        dist: Math.hypot(a.x - b.x, a.y - b.y),
        mx: (a.x + b.x) / 2, my: (a.y + b.y) / 2,
      };
    };

    c.addEventListener('pointerdown', (e) => {
      if (!this.interactive) return;
      this._resetAnim = null;
      try { c.setPointerCapture(e.pointerId); } catch { /* synthetisch event */ }
      pts.set(e.pointerId, local(e));
      if (pts.size === 1) {
        moved = 0;
        becamePinch = false;
        c.style.cursor = 'grabbing';
      } else if (pts.size === 2) {
        becamePinch = true;
        const st = twoPointerState();
        pinchDist = st.dist;
        pinchMid = { x: st.mx, y: st.my };
      }
    });

    c.addEventListener('pointermove', (e) => {
      if (!this.interactive) return;
      if (!pts.has(e.pointerId)) {
        // Desktop hover: subtiele aanwijzer boven een gezicht of de (+).
        if (e.pointerType === 'mouse') {
          const cur = local(e);
          const hit = nearestFace(cur.x, cur.y, this.spots, {
            cx: this.w / 2, cy: this.h / 2, cell: CELL, scale: this.scale,
            panX: this.panX, panY: this.panY,
          });
          const s2 = Math.min(Math.max(this.scale, 0.5), 1.6);
          const onPlus = Math.hypot(cur.x - (this.w / 2 + this.panX), cur.y - (this.h / 2 + this.panY)) <= 30 * s2;
          c.style.cursor = (hit != null || onPlus) ? 'pointer' : 'grab';
        }
        return;
      }
      const prev = pts.get(e.pointerId);
      const cur = local(e);
      pts.set(e.pointerId, cur);

      if (pts.size >= 2) {
        // Knijpen: schaal volgt de verhouding van de vingerafstand, en we
        // bewegen + zoomen om het midden tussen de vingers.
        const { dist, mx, my } = twoPointerState();
        if (pinchMid) {
          this.panX += mx - pinchMid.x;
          this.panY += my - pinchMid.y;
        }
        pinchMid = { x: mx, y: my };
        if (pinchDist > 0 && dist > 0) {
          this._zoomAround(mx, my, dist / pinchDist);
          pinchDist = dist;
        }
      } else {
        // Eén vinger: pannen.
        const dx = cur.x - prev.x, dy = cur.y - prev.y;
        moved += Math.abs(dx) + Math.abs(dy);
        this.panX += dx; this.panY += dy;
      }
    });

    const lift = (e) => {
      if (!pts.has(e.pointerId)) return;
      const cur = pts.get(e.pointerId);
      pts.delete(e.pointerId);
      // Nog één vinger over na een knijp: afstand en midden resetten, en
      // niet meteen als tik tellen.
      if (pts.size === 1) { pinchDist = 0; pinchMid = null; return; }
      if (pts.size > 1) return;

      c.style.cursor = this.interactive ? 'grab' : '';
      // Laatste vinger los. Een tik alleen als er nooit geknepen is en de
      // vinger nauwelijks bewoog (vinger op aanraakscherm trilt iets meer dan muis).
      const tapSlop = e.pointerType === 'mouse' ? 6 : 14;
      if (!becamePinch && moved < tapSlop) {
        const { x, y } = cur;
        const hit = nearestFace(x, y, this.spots, {
          cx: this.w / 2, cy: this.h / 2, cell: CELL, scale: this.scale,
          panX: this.panX, panY: this.panY,
        });
        if (hit != null) {
          this._lastEmptyTap = 0;
          swallowNextClick();
          this.onPick?.(hit);
        } else {
          // Geen gezicht? Dan misschien de (+): zelfde middelpunt als getekend,
          // met een raakzone die meeschaalt zodat mikken bij elke zoom klopt.
          const s2 = Math.min(Math.max(this.scale, 0.5), 1.6);
          const d = Math.hypot(x - (this.w / 2 + this.panX), y - (this.h / 2 + this.panY));
          if (d <= 30 * s2) {
            this._lastEmptyTap = 0;
            swallowNextClick();
            this.onNew?.();
          } else {
            // Dubbeltik op een lege plek in de hemel: zet iedereen terug in beeld (Shaer).
            const now = performance.now();
            if (now - this._lastEmptyTap < 340) {
              this._lastEmptyTap = 0;
              this.fitView();
            } else {
              this._lastEmptyTap = now;
            }
          }
        }
      }
      pinchDist = 0;
      pinchMid = null;
      becamePinch = false;
    };
    c.addEventListener('pointerup', lift);
    c.addEventListener('pointercancel', (e) => {
      pts.delete(e.pointerId);
      if (pts.size < 2) { pinchDist = 0; pinchMid = null; }
      if (pts.size === 0) {
        becamePinch = false;
        c.style.cursor = this.interactive ? 'grab' : '';
      }
    });

    // Het wiel op een desktop (en trackpad-knijp): zoomen om de muis.
    c.addEventListener('wheel', (e) => {
      if (!this.interactive) return;
      e.preventDefault();
      if (!e.deltaY) return;
      this._resetAnim = null;
      const { x, y } = local(e);
      const factor = e.ctrlKey
        ? Math.pow(1.01, -Math.min(Math.max(e.deltaY, -40), 40))
        : (e.deltaY < 0 ? 1.12 : 1 / 1.12);
      this._zoomAround(x, y, factor);
    }, { passive: false });

    // iOS Safari: voorkom dat pinch-zoom op de hemel de hele pagina schaalt.
    c.addEventListener('gesturestart', (e) => {
      if (this.interactive) e.preventDefault();
    });

    window.addEventListener('resize', () => this._resize());
  }
}
