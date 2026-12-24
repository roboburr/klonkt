/**
 * Klonkt Audio Player — v9 mini-player + Spotify-style sheet.
 *
 * Two surfaces:
 *  1. .audio-player          — bottom strip: cover + meta + controls + progress + volume
 *  2. .audio-sheet           — full-height now-playing panel (slides up from bottom)
 *
 * Features:
 *  - Click cover/meta on mini-player → open sheet
 *  - Sheet handle (pill) or backdrop click → close
 *  - Touch swipe-down on the drag-zone → close (mobile only; desktop has the X)
 *  - Reads data-pcms-track-url + data-pcms-track + data-pcms-album from posts
 *  - body.has-audio-player adds bottom padding when player visible
 *  - body.audio-sheet-locked prevents body scroll when sheet open
 *  - Survives HTMX swaps + history-restores via event delegation on document.body
 *
 * Singleton — guards against double-init.
 */
(function() {
  if (window.pcmsAudioPlayer) return;

  const SVG = {
    play:  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 4l12 8-12 8z" fill="currentColor"/></svg>',
    pause: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 4h4v16H7zM13 4h4v16h-4z" fill="currentColor"/></svg>',
    prev:  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 5v14M20 5l-11 7 11 7V5z" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    next:  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M17 5v14M4 5l11 7-11 7V5z" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    vol:   '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 9v6h4l5 5V4L7 9H3zM16 8a5 5 0 010 8M19 5a9 9 0 010 14" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    mute:  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 9v6h4l5 5V4L7 9H3zM17 9l5 5M22 9l-5 5" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    // Dubbele driehoeken: het teken voor spoelen, niet voor overslaan.
    rew:   '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M11 12l9-7v14zM2 12l9-7v14z" fill="currentColor"/></svg>',
    ff:    '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M13 12L4 5v14zM22 12l-9-7v14z" fill="currentColor"/></svg>',
    // Een venster met een pijl eruit, en een huis met een noot: thuis verder.
    out:   '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M10 5H5v14h14v-5M14 4h6v6M20 4l-9 9" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    here:  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 15v-3a8 8 0 0116 0v3" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/><rect x="2.8" y="14" width="4.4" height="6.5" rx="1.6" fill="currentColor"/><rect x="16.8" y="14" width="4.4" height="6.5" rx="1.6" fill="currentColor"/></svg>',
    home:  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 11l9-7 9 7M5 10v10h14V10M11 17V11l4-1v6" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/><circle cx="9.6" cy="17" r="1.4" fill="currentColor"/><circle cx="13.6" cy="16" r="1.4" fill="currentColor"/></svg>',
    musicNote: '<svg class="audio-default-art" viewBox="0 0 120 120" fill="none" aria-hidden="true"><circle cx="60" cy="60" r="46" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-opacity="0.34" stroke-width="1.6"/><circle cx="60" cy="60" r="37" stroke="currentColor" stroke-opacity="0.22" stroke-width="1.2"/><circle cx="60" cy="60" r="29" stroke="currentColor" stroke-opacity="0.18" stroke-width="1"/><path d="M27 42 A38 38 0 0 1 78 27" stroke="currentColor" stroke-opacity="0.48" stroke-width="2.2" stroke-linecap="round"/><path d="M93 78 A38 38 0 0 1 42 93" stroke="currentColor" stroke-opacity="0.26" stroke-width="1.6" stroke-linecap="round"/><circle cx="60" cy="60" r="18" fill="currentColor" fill-opacity="0.22" stroke="currentColor" stroke-opacity="0.58" stroke-width="1.5"/><path d="M58 66 V51 L68 49 V62" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="55" cy="66" r="3.3" fill="currentColor"/><circle cx="65" cy="63.5" r="3.3" fill="currentColor"/></svg>',
  };

  // ============================================================
  // 1. Build DOM
  // ============================================================
  const root = document.createElement('aside');
  root.id = 'pcms-audio-player';
  root.className = 'audio-player';
  root.setAttribute('aria-label', 'Audio speler');
  root.innerHTML = `
    <div class="audio-player-inner">
      <button type="button" class="audio-player-expand-trigger" id="audio-expand-trigger" aria-label="Vergroot speler">
        <div class="audio-player-cover" id="audio-cover" aria-hidden="true">${SVG.musicNote}</div>
        <div class="audio-player-meta">
          <div class="audio-player-title-wrap"><span class="audio-player-title" id="audio-title">No track</span></div>
          <div class="audio-player-artist" id="audio-artist"></div>
        </div>
      </button>
      <div class="audio-player-controls">
        <button type="button" class="audio-btn" id="audio-prev" aria-label="Vorige" title="Vorige">${SVG.prev}</button>
        <button type="button" class="audio-btn audio-btn-play" id="audio-play" aria-label="Afspelen">
          <span class="icon-play">${SVG.play}</span><span class="icon-pause">${SVG.pause}</span>
        </button>
        <button type="button" class="audio-btn" id="audio-next" aria-label="Volgende" title="Volgende">${SVG.next}</button>
      </div>
      <div class="audio-player-progress">
        <span class="audio-time mono" id="audio-current">0:00</span>
        <div class="audio-seek" id="audio-seek" role="slider" aria-label="Voortgang" tabindex="0">
          <div class="audio-seek-bar"><div class="audio-seek-fill" id="audio-seek-fill"></div></div>
        </div>
        <span class="audio-time mono" id="audio-total">0:00</span>
      </div>
      <div class="audio-player-volume">
        <button type="button" class="audio-btn" id="audio-mute" aria-label="Mute">
          <span class="icon-vol">${SVG.vol}</span><span class="icon-mute">${SVG.mute}</span>
        </button>
        <div class="audio-volume-popup">
          <input type="range" id="audio-volume" min="0" max="100" value="80" aria-label="Volume">
        </div>
      </div>
      <div class="audio-player-leave">
        <button type="button" class="audio-btn" data-player-here hidden>${SVG.here}</button>
        <button type="button" class="audio-btn" data-player-home hidden>${SVG.home}</button>
        <button type="button" class="audio-btn" data-player-out hidden>${SVG.out}</button>
      </div>
    </div>
    <audio id="audio-element" preload="none" playsinline webkit-playsinline controlsList="nodownload"></audio>

    <div class="audio-sheet" id="audio-sheet" aria-hidden="true">
      <div class="audio-sheet-backdrop" id="audio-sheet-backdrop"></div>
      <div class="audio-sheet-panel" role="dialog" aria-label="Now playing">
        <div class="audio-sheet-drag-zone" id="audio-sheet-drag-zone">
          <button type="button" class="audio-sheet-handle" id="audio-sheet-close" aria-label="Speler verkleinen"></button>
          <div class="audio-sheet-cover" id="audio-sheet-cover" aria-hidden="true">${SVG.musicNote}</div>
          <div class="audio-sheet-tape post-tape" id="audio-sheet-tape" hidden>
            <div class="tape-shell">
              <div class="tape-stage">
              <svg class="tape-svg" viewBox="0 0 340 216" role="img" aria-label="Cassette" preserveAspectRatio="xMidYMid meet">
                <defs>
                  <clipPath id="tapewin-sheet"><rect x="74" y="102" width="192" height="60" rx="8"/></clipPath>
                  <linearGradient id="tapebody-sheet" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="currentColor" stop-opacity="0.16"/><stop offset="100%" stop-color="currentColor" stop-opacity="0.02"/></linearGradient>
                  <linearGradient id="tapeglass-sheet" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#ffffff" stop-opacity="0.14"/><stop offset="45%" stop-color="#ffffff" stop-opacity="0.02"/><stop offset="100%" stop-color="#000000" stop-opacity="0.18"/></linearGradient>
                </defs>
                <rect class="tape-body" x="3" y="3" width="334" height="210" rx="13"/>
                <rect x="3" y="3" width="334" height="210" rx="13" fill="url(#tapebody-sheet)"/>
                <rect class="tape-body-inner" x="11" y="11" width="318" height="194" rx="9"/>
                <rect class="tape-labelplate" x="24" y="21" width="292" height="70" rx="6"/>
                <path class="tape-label-stripe" d="M30 21 H310 A6 6 0 0 1 316 27 V31 H24 V27 A6 6 0 0 1 30 21 Z"/>
                <rect class="tape-window-bezel" x="68" y="96" width="204" height="72" rx="11"/>
                <rect class="tape-glass" x="74" y="102" width="192" height="60" rx="8"/>
                <g clip-path="url(#tapewin-sheet)">
                  <circle class="tape-pack tape-pack--left" cx="118" cy="132" r="33"/>
                  <circle class="tape-pack tape-pack--right" cx="222" cy="132" r="19"/>
                  <rect class="tape-ribbon" x="118" y="156" width="104" height="3.2" rx="1"/>
                  <g class="tape-scale"><line x1="154" y1="126" x2="154" y2="138"/><line x1="162" y1="129" x2="162" y2="135"/><line x1="170" y1="124" x2="170" y2="140"/><line x1="178" y1="129" x2="178" y2="135"/><line x1="186" y1="126" x2="186" y2="138"/></g>
                </g>
                <g transform="translate(118 132)">
                  <g class="tape-reel tape-reel--left">
                    <circle class="tape-hub-ring" cx="0" cy="0" r="16.5"/><circle class="tape-hub" cx="0" cy="0" r="13.5"/>
                    <rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(0)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(60)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(120)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(180)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(240)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(300)"/>
                    <circle class="tape-hub-core" cx="0" cy="0" r="5"/>
                  </g>
                </g>
                <g transform="translate(222 132)">
                  <g class="tape-reel tape-reel--right">
                    <circle class="tape-hub-ring" cx="0" cy="0" r="16.5"/><circle class="tape-hub" cx="0" cy="0" r="13.5"/>
                    <rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(0)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(60)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(120)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(180)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(240)"/><rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate(300)"/>
                    <circle class="tape-hub-core" cx="0" cy="0" r="5"/>
                  </g>
                </g>
                <rect x="74" y="102" width="192" height="60" rx="8" fill="url(#tapeglass-sheet)" pointer-events="none"/>
                <polygon class="tape-bridge" points="80,213 94,176 246,176 260,213"/>
                <circle class="tape-slot tape-slot--capstan" cx="114" cy="196" r="5.5"/><circle class="tape-slot tape-slot--capstan" cx="226" cy="196" r="5.5"/>
                <circle class="tape-slot" cx="142" cy="198" r="4"/><circle class="tape-slot" cx="198" cy="198" r="4"/>
                <rect class="tape-slot" x="157" y="189" width="26" height="14" rx="3"/>
                <circle class="tape-screw" cx="20" cy="20" r="4"/><circle class="tape-screw" cx="320" cy="20" r="4"/><circle class="tape-screw" cx="20" cy="196" r="4"/><circle class="tape-screw" cx="320" cy="196" r="4"/>
              </svg>
              <div class="tape-label">
                <div class="tape-label-top">
                  <span class="tape-kind">Mixtape</span>
                  <span class="tape-side" id="audio-sheet-tape-side">SIDE A</span>
                </div>
                <div class="tape-label-main">
                  <div class="tape-label-text">
                    <h3 class="tape-title" id="audio-sheet-tape-title">Mixtape</h3>
                    <p class="tape-meta-line" id="audio-sheet-tape-artist"></p>
                  </div>
                </div>
              </div>
              </div>
            </div>
          </div>
        </div>
        <div class="audio-sheet-info">
          <div class="audio-sheet-title" id="audio-sheet-title">—</div>
          <div class="audio-sheet-artist" id="audio-sheet-artist"></div>
          <div class="audio-sheet-album" id="audio-sheet-album"></div>
        </div>
        <p class="audio-sheet-embed-note" id="audio-sheet-embed-note" role="status" hidden></p>
        <div class="audio-sheet-progress">
          <span class="audio-time mono" id="audio-sheet-current">0:00</span>
          <div class="audio-seek" id="audio-sheet-seek" role="slider" aria-label="Voortgang" tabindex="0">
            <div class="audio-seek-bar"><div class="audio-seek-fill" id="audio-sheet-seek-fill"></div></div>
          </div>
          <span class="audio-time mono" id="audio-sheet-total">0:00</span>
        </div>
        <div class="audio-sheet-controls">
          <button type="button" class="audio-btn audio-sheet-btn" id="audio-sheet-prev" aria-label="Vorige">${SVG.prev}</button>
          <button type="button" class="audio-btn audio-sheet-play" id="audio-sheet-play" aria-label="Afspelen">
            <span class="icon-play">${SVG.play}</span><span class="icon-pause">${SVG.pause}</span>
          </button>
          <button type="button" class="audio-btn audio-sheet-btn audio-sheet-stop" id="audio-sheet-stop" aria-label="Stop" hidden>
            <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="1.5"/></svg>
          </button>
          <button type="button" class="audio-btn audio-sheet-btn" id="audio-sheet-next" aria-label="Volgende">${SVG.next}</button>
        </div>
        <p class="audio-sheet-place" id="audio-sheet-place" role="status" hidden></p>
        <div class="audio-sheet-leave">
          <button type="button" class="audio-sheet-leave-btn" data-player-here hidden>${SVG.here}<span></span></button>
          <button type="button" class="audio-sheet-leave-btn" data-player-out hidden>${SVG.out}<span></span></button>
          <button type="button" class="audio-sheet-leave-btn" data-player-home hidden>${SVG.home}<span></span></button>
          <form class="audio-sheet-leave-form" id="audio-home-form" hidden>
            <input type="text" id="audio-home-server" autocomplete="off" autocapitalize="off" spellcheck="false" inputmode="url">
            <button type="submit" class="audio-btn" aria-label="OK">&rarr;</button>
          </form>
        </div>
        <div class="audio-sheet-queue" id="audio-sheet-queue" hidden>
          <div class="audio-sheet-queue-label">Queue</div>
          <ol class="audio-sheet-queue-list" id="audio-sheet-queue-list"></ol>
        </div>
        <div class="audio-sheet-recent" id="audio-sheet-recent" hidden>
          <div class="audio-sheet-recent-tabs" role="tablist">
            <button type="button" class="audio-sheet-tab" id="audio-sheet-tab-you" role="tab" aria-selected="true" data-recent-tab="you">Played by You</button>
            <button type="button" class="audio-sheet-tab" id="audio-sheet-tab-hub" role="tab" aria-selected="false" data-recent-tab="hub">Recently at Hub</button>
          </div>
          <ul class="audio-sheet-recent-list" id="audio-sheet-recent-list"></ul>
        </div>
      </div>
    </div>
  `;
  document.body.appendChild(root);

  // FIX: Move .audio-sheet out of the .audio-player root so its
  // position:fixed is anchored to the viewport, not to the mini-bar.
  // The mini-bar has backdrop-filter, which makes it a containing
  // block for fixed descendants — that broke the sheet's left/right/top/bottom.
  const _detachedSheet = root.querySelector('.audio-sheet');
  if (_detachedSheet) document.body.appendChild(_detachedSheet);

  // Eén persistente embed-stage op document.body zodat video/Spotify/SoundCloud
  // zonder herladen meereist tussen /hub (rechterkolom), zwevende PiP en mobiel blad.
  const stage = document.createElement('div');
  stage.id = 'pcms-embed-stage';
  stage.className = 'audio-embed-stage';
  stage.hidden = true;
  stage.innerHTML = `
    <div class="audio-embed-stage-head">
      <span class="audio-embed-stage-title" id="audio-embed-stage-title"></span>
      <button type="button" class="audio-embed-stage-btn" id="audio-embed-stage-expand" aria-label="Open speler">↗</button>
      <button type="button" class="audio-embed-stage-btn" id="audio-embed-stage-close" aria-label="Sluiten">&times;</button>
    </div>
    <div class="audio-embed-stage-body" id="audio-embed-mount"></div>
  `;
  document.body.appendChild(stage);

  // ============================================================
  // 2. Element references
  // ============================================================
  const $ = (id) => document.getElementById(id);
  const audio = $('audio-element');
  const cover = $('audio-cover');
  const titleEl = $('audio-title');
  const artistEl = $('audio-artist');
  const seek = $('audio-seek');
  const seekFill = $('audio-seek-fill');
  const currentEl = $('audio-current');
  const totalEl = $('audio-total');
  const playBtn = $('audio-play');
  const prevBtn = $('audio-prev');
  const nextBtn = $('audio-next');
  // De vier knoppen die in bandmodus van betekenis veranderen: vorige/volgende
  // worden terugspoelen/vooruitspoelen. Ze staan hier bij elkaar zodat het
  // omzetten op EEN plek gebeurt.
  const SPOELKNOPPEN = ['audio-prev', 'audio-next', 'audio-sheet-prev', 'audio-sheet-next'];
  const muteBtn = $('audio-mute');
  const volumeSlider = $('audio-volume');
  const expandTrigger = $('audio-expand-trigger');

  const sheet = $('audio-sheet');
  const sheetBackdrop = $('audio-sheet-backdrop');
  const sheetPanel = sheet.querySelector('.audio-sheet-panel');
  const sheetClose = $('audio-sheet-close');
  const sheetCover = $('audio-sheet-cover');
  const sheetTape = $('audio-sheet-tape');
  const sheetTapeTitle = $('audio-sheet-tape-title');
  const sheetTapeArtist = $('audio-sheet-tape-artist');
  const sheetTapeSide = $('audio-sheet-tape-side');
  const sheetTapePackL = sheetTape?.querySelector('.tape-pack--left');
  const sheetTapePackR = sheetTape?.querySelector('.tape-pack--right');
  const sheetTitle = $('audio-sheet-title');
  const sheetArtist = $('audio-sheet-artist');
  const sheetAlbum = $('audio-sheet-album');
  const sheetEmbedNote = $('audio-sheet-embed-note');
  const sheetProgress = sheet.querySelector('.audio-sheet-progress');
  const sheetControls = sheet.querySelector('.audio-sheet-controls');
  const sheetSeek = $('audio-sheet-seek');
  const sheetSeekFill = $('audio-sheet-seek-fill');
  const sheetCurrent = $('audio-sheet-current');
  const sheetTotal = $('audio-sheet-total');
  const sheetPlay = $('audio-sheet-play');
  const sheetStop = $('audio-sheet-stop');
  const sheetPrev = $('audio-sheet-prev');
  const sheetNext = $('audio-sheet-next');
  const sheetQueue = $('audio-sheet-queue');
  const sheetQueueList = $('audio-sheet-queue-list');
  const sheetRecent = $('audio-sheet-recent');
  const sheetTabYou = $('audio-sheet-tab-you');
  const sheetTabHub = $('audio-sheet-tab-hub');
  const sheetRecentList = $('audio-sheet-recent-list');
  const dragZone = $('audio-sheet-drag-zone');
  const stageTitle = $('audio-embed-stage-title');
  const stageExpand = $('audio-embed-stage-expand');
  const stageClose = $('audio-embed-stage-close');
  const embedMount = $('audio-embed-mount');

  // ============================================================
  // 3. State
  // ============================================================
  let queue = [];
  let currentIndex = 0;
  let isPlaying = false;
  let albumName = '';
  let activeEmbed = null;
  let pendingEmbedProvider = '';
  let embedCur = 0;
  let embedDur = 0;
  let stageDismissed = false;
  let sheetClosing = false;
  let stageTrackRaf = 0;
  let stageTrackUntil = 0;
  let sheetCloseTimer = 0;
  let slotObserver = null;
  let observedSlot = null;
  // BANDMODUS (Robins eis, 21-8): een mixtape is EEN object, geen wachtrij met
  // nummers. De MSE-keten hieronder maakt van een wachtrij toch al een
  // doorlopende tijdlijn -- "een trackwissel is een positie, geen omschakeling"
  // -- dus een bandje is precies die tijdlijn, alleen anders getoond en anders
  // bediend: je ziet de titel van het bandje, de teller loopt over het geheel,
  // en spoelen gaat in seconden in plaats van per nummer.
  let tapeMode = false;
  // Speelt een ander venster van deze Klonkt, dan staat hier wat (shaer-fz0t).
  // Deze speler toont dat dan alleen: queue, currentIndex, albumName en
  // tapeMode zijn die van daar, en de knoppen gaan erheen. Zie player-windows.js.
  let far = null;
  let farWinding = false;
  let link = null;                     // de band met de andere vensters
  // De kamer (shaer-z8fl.1): een speler in een andere browser. `far.line` zegt
  // waar de knoppen heen gaan: naar een venster hier (link) of naar de kamer.
  let room = null;                     // de lijn naar je andere browsers, player-room.js
  let idle = null;                     // een kamer waar nog niets speelt: { line, place }
  let hosting = '';                    // is dit venster de kamer: '', 'first' of 'move' (verhuist hierheen)
  let roomId = '';
  const roomLine = { send: (what, ...args) => { if (room === visitLine) askHome(what, args); else room.send({ t: 'do', what, args }); } };
  // Op bezoek (shaer-z8fl.2): de bezoeker heeft een kamer op zijn eigen Klonkt, en
  // deze pagina bedient die. Zij is er nooit zelf de kamer. Zie player-visit.js.
  const visit = window.pcmsPlayerVisit || null;
  let ownLine = null;                  // de lijn van wie hier zelf is ingelogd
  let visitLine = null;
  // Een eigen kamer heeft een nummer; van die van een bezoeker weten we dat niet.
  const visiting = () => !!visit && !!visit.home() && !hosting && !(far || idle)?.room;
  // Wat na de wachtrij komt en er niet in past: een bandje is een geheel, dus
  // dat begint pas als de rij klaar is, en andersom. [{ tracks, albumName, asTape }]
  let later = [];
  let heirTimer = 0;
  let queueId = '';                    // welke wachtrij: verandert met elke nieuwe
  let seeded = false;                  // klaargezet door de pagina, nooit gespeeld
  const newQueueId = () => Math.random().toString(36).slice(2, 10);
  // /player: een venster met alleen de speler. Het eerste is vanzelf de kamer.
  const ownWindow = document.body.classList.contains('on-player');
  // Playback pipeline. We fetch each track's bytes ourselves (X-Audio-Player
  // gate; no plain media URL is ever exposed to the page) and feed them to the
  // <audio> element through one of two engines:
  //
  //  1. MSE chain (Chrome/Firefox/Android): ONE MediaSource + SourceBuffer
  //     ('audio/mpeg', sequence mode — every track is uniform transcoder mp3).
  //     The next track's bytes are APPENDED into the same buffer, so the whole
  //     queue is one continuous playback session. That is what keeps a
  //     backgrounded tab/PWA playing across track changes: Chrome's background
  //     media policy pauses NEW playback sessions started in the background
  //     (the old per-track src-swap + load() + play()), but never interrupts a
  //     continuing one. A track change becomes a timeline position, not a swap.
  //  2. Blob fallback (iOS Safari — no MSE; or MSE failed at runtime): one
  //     objectURL per track, the previous behaviour.
  let currentObjectUrl = null;
  // Monotonic load token: a fast prev/next can fire several loads before an
  // earlier fetch resolves. Only the latest load may touch the audio pipeline.
  let loadSeq = 0;
  // Next-track prefetch (blob engine; the MSE engine appends ahead instead).
  // Shape: { url, bytes } — bytes is null while the fetch is still in flight.
  let preload = null;
  // ── MSE chain state ──
  const MSE_SUPPORTED = !!(window.MediaSource && MediaSource.isTypeSupported && MediaSource.isTypeSupported('audio/mpeg'));
  let mseFailed = false;               // runtime bail → blob engine for the rest of this session
  const isMpegTrack = (t) => !t?.type || /^audio\/(?:mpeg|mp3)$/i.test(String(t.type).split(';')[0].trim());
  const useMse = () => MSE_SUPPORTED && !mseFailed;
  const useMseForTrack = (t) => useMse() && isMpegTrack(t) && (!tapeMode || queue.every(isMpegTrack));
  let ms = null;                       // MediaSource
  let sb = null;                       // SourceBuffer
  let chain = [];                      // appended segments: { qIndex, start, end } (timeline seconds)
  let chainFetching = false;           // a fetch+append for the NEXT track is in flight
  let sbOps = Promise.resolve();       // serializes SourceBuffer operations

  // Hide initially
  root.classList.add('audio-player-hidden');

  // ============================================================
  // 4. Track / queue loading
  // ============================================================
  function setCoverImage(el, url) {
    if (url) {
      el.style.backgroundImage = `url("${url}")`;
      el.classList.add('has-image');
      el.innerHTML = '';
    } else {
      el.style.backgroundImage = '';
      el.classList.remove('has-image');
      el.innerHTML = SVG.musicNote;
    }
  }

  // Fetch the track bytes (ArrayBuffer). The X-Audio-Player header +
  // same-origin credentials get us past the stream route's access gate.
  // Retries a few times with backoff: a single transient network blip used to
  // bump the error counter and SKIP the song (auto-advance past it). Now one
  // hiccup just costs a retry, and we only give up after genuinely failing.
  async function fetchTrackBytes(url, attempts) {
    attempts = attempts || 1;
    let lastErr;
    for (let i = 0; i < attempts; i++) {
      try {
        const r = await fetch(url, {
          credentials: 'same-origin',
          headers: { 'X-Audio-Player': '1' },
        });
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return await r.arrayBuffer();
      } catch (e) {
        lastErr = e;
        if (i < attempts - 1) {
          await new Promise((res) => setTimeout(res, 350 * (i + 1)));
        }
      }
    }
    throw lastErr;
  }

  // Blob fallback engine: wrap the bytes in an objectURL and swap audio.src.
  function applyBlobBytes(bytes, autoplay, mySeq, mimeType) {
    if (mySeq !== loadSeq) return;  // superseded
    const mime = (mimeType && /^audio\//i.test(mimeType)) ? mimeType : 'audio/mpeg';
    const objUrl = URL.createObjectURL(new Blob([bytes], { type: mime }));
    root.classList.remove('audio-loading');
    // Free the previously-playing track's blob — otherwise each track leaks a
    // copy. Never the same handle as objUrl (createObjectURL is unique), so this
    // can't revoke the source we're about to play.
    if (currentObjectUrl && currentObjectUrl !== objUrl) {
      try { URL.revokeObjectURL(currentObjectUrl); } catch (e) {}
    }
    currentObjectUrl = objUrl;
    // Clean transition: load forces a reset of internal state after
    // multiple src changes (prevents state corruption of the audio element).
    audio.src = objUrl;
    try { audio.load(); } catch (e) {}
    if (autoplay) play();
  }

  function onLoadError(err, mySeq) {
    if (mySeq !== loadSeq) return;  // superseded — ignore stale failure
    root.classList.remove('audio-loading');
    console.error('[pcms-audio] track load failed after retries', err);
    // Genuine failure (after retries): bump the counter and auto-skip, but stop
    // after 3 in a row so a fully-broken queue can't loop "next" forever.
    consecutiveErrors++;
    if (consecutiveErrors < 3 && queue.length > 1) setTimeout(next, 400);
  }

  // Discard any held/in-flight preload (plain bytes now — GC handles them).
  function dropPreload() { preload = null; }

  // Prefetch the *next* track's bytes in the background. Idempotent: re-calling
  // while the same track is already cached / in flight is a no-op. Called from
  // the `playing` event so the network is otherwise idle. Blob engine only —
  // the MSE engine "preloads" by appending ahead (ensureNextAppended).
  function preloadNext() {
    if (queue.length < 2) return;
    if ((tapeMode || later.length) && currentIndex >= queue.length - 1) return;   // einde band
    const ni = (currentIndex + 1) % queue.length;
    const t = queue[ni];
    if (!t || !t.url) return;
    if (preload && preload.url === t.url) return;  // already held or in flight
    const marker = { url: t.url, bytes: null };
    preload = marker;
    fetchTrackBytes(t.url, 2).then((bytes) => {
      // Only keep it if this is still the track we want next.
      if (preload === marker) marker.bytes = bytes;
    }).catch(() => { if (preload === marker) preload = null; });
  }

  // ============================================================
  // 4a. MSE chain engine — one continuous playback session
  // ============================================================
  // All tracks are uniform transcoder mp3 (192kbps), so raw frames can be
  // appended back-to-back into a single 'audio/mpeg' SourceBuffer (its
  // byte-stream format generates continuous timestamps — sequence mode).
  // Auto-advance = playback simply flowing into the next track's region.

  // Strip ID3v2 (leading) / ID3v1 (trailing) tags: tag bytes between two
  // appended tracks would glitch the MPEG frame parser.
  function stripId3(buf) {
    const u8 = new Uint8Array(buf);
    let start = 0, end = u8.length;
    if (end > 10 && u8[0] === 0x49 && u8[1] === 0x44 && u8[2] === 0x33) {  // "ID3"
      const size = ((u8[6] & 0x7f) << 21) | ((u8[7] & 0x7f) << 14) | ((u8[8] & 0x7f) << 7) | (u8[9] & 0x7f);
      const skip = 10 + size + ((u8[5] & 0x10) ? 10 : 0);  // +10 when a footer is flagged
      if (skip < end) start = skip;
    }
    if (end - start > 128 && u8[end - 128] === 0x54 && u8[end - 127] === 0x41 && u8[end - 126] === 0x47) end -= 128;  // "TAG"
    return (start === 0 && end === u8.length) ? buf : buf.slice(start, end);
  }

  function teardownChain() {
    aheadSeq++;
    appendAt = null;
    chain = [];
    chainFetching = false;
    sbOps = Promise.resolve();
    sb = null;
    ms = null;
  }

  // Serialize a SourceBuffer operation (append/remove): they throw if issued
  // while the buffer is still updating, so everything funnels through a queue.
  function sbRun(fn) {
    const run = () => new Promise((resolve, reject) => {
      if (!sb || !ms || ms.readyState === 'closed') return resolve();   // 'ended' gaat vanzelf weer open
      const ok  = () => { cleanup(); resolve(); };
      const err = (e) => { cleanup(); reject(e); };
      function cleanup() { sb.removeEventListener('updateend', ok); sb.removeEventListener('error', err); }
      sb.addEventListener('updateend', ok);
      sb.addEventListener('error', err);
      try { fn(); } catch (e) { cleanup(); reject(e); }
    });
    const p = sbOps.then(run, run);
    sbOps = p.catch(() => {});
    return p;
  }

  // Append one track's bytes as the next segment of the chain.
  async function appendSegment(t, bytes, mySeq, ahead = aheadSeq) {
    const clean = stripId3(bytes);
    // Is wat hierna kwam eruit gehaald, dan sluit het nieuwe stuk daar aan.
    const add = () => { if (appendAt !== null) { sb.timestampOffset = appendAt; appendAt = null; } sb.appendBuffer(clean); };
    try {
      await sbRun(add);
    } catch (e) {
      if (e && e.name === 'QuotaExceededError' && chain.length > 1) {
        // Evict already-played data and retry once.
        const seg = currentSegment();
        if (seg && seg.start > 1) {
          await sbRun(() => sb.remove(0, seg.start - 0.5));
          chain = chain.filter((s) => s.end > seg.start - 0.5);
        }
        await sbRun(add);
      } else {
        throw e;
      }
    }
    if (mySeq !== loadSeq || !sb) return;
    if (ahead !== aheadSeq) { cutAhead(); return; }   // intussen is de rij veranderd
    const qIndex = queue.indexOf(t);
    const buffered = sb.buffered;
    const chainEnd = buffered.length ? buffered.end(buffered.length - 1) : 0;
    const start = chain.length
      ? Math.max(chain[chain.length - 1].end, buffered.length > 1 ? buffered.start(buffered.length - 1) : 0)
      : (buffered.length ? buffered.start(0) : 0);
    chain.push({ qIndex, t, start, end: chainEnd });
    if (queue[qIndex] && !(Number(queue[qIndex].duration) > 0) && chainEnd > start) {
      queue[qIndex].duration = chainEnd - start;
    }
    // DE STREAM MOET DICHT ALS ER NIETS MEER KOMT, anders vuurt `ended` nooit.
    // Bij een wachtrij van een was dat al zo. Een BANDJE heeft nu hetzelfde
    // nodig: sinds hij niet meer rondloopt haakt de keten na het laatste nummer
    // niets meer aan, en dan bleef de band aan het eind hangen -- de teller
    // stilstaand op de laatste seconde, isPlaying() waar, en de spoelen
    // draaiend. Gemeten op dev (22-8): 125,6 van 125,7 en daar bleef hij.
    const laatsteVanDeBand = tapeMode && qIndex >= queue.length - 1;
    // En als er na deze rij nog iets komt: dat laadt next(), dus `ended` moet vuren.
    const naarLater = later.length > 0 && qIndex >= queue.length - 1;
    if ((queue.length === 1 || laatsteVanDeBand || naarLater) && ms && ms.readyState === 'open') {
      // Single-track queue: close the stream so `ended` fires (which replays
      // it, matching the old engine's behaviour). Bij een bandje stopt `ended`
      // hem juist, want next() pauzeert daar aan het eind.
      try { ms.endOfStream(); } catch (e) {}
    }
    emitUpdate();
  }

  // Keep one full track appended ahead for normal queues; in tapeMode append
  // ALL tracks sequentially so the entire mixtape forms ONE continuous seekbar.
  function ensureNextAppended() {
    if (!useMse() || !sb || !ms || ms.readyState === 'closed' || chainFetching) return;
    if (queue.length < 2 || !chain.length) return;
    const seg = currentSegment();
    if (!tapeMode && (!seg || chain.length - 1 - chain.indexOf(seg) >= 1)) return;  // already one ahead
    // EEN BANDJE LOOPT NIET ROND (Robins eis, 22-8). Deze modulo is precies wat
    // een cassette eindeloos maakte: na het laatste nummer hing hij nummer een
    // er weer achter, en omdat het een doorlopende keten is merk je dat niet
    // eens als een trackwissel -- de band gaat gewoon door.
    const volgendeInRij = chain[chain.length - 1].qIndex + 1;
    if (tapeMode && volgendeInRij > queue.length - 1) return;   // einde band
    if (later.length && volgendeInRij > queue.length - 1) return;   // hierna komt iets anders
    const nextIdx = volgendeInRij % queue.length;
    const t = queue[nextIdx];
    if (!t || !t.url) return;
    chainFetching = true;
    const mySeq = loadSeq;
    const ahead = aheadSeq;
    const bytesP = (preload && preload.url === t.url && preload.bytes)
      ? Promise.resolve(preload.bytes)
      : fetchTrackBytes(t.url, 2);
    bytesP.then((bytes) => {
      if (mySeq !== loadSeq || ahead !== aheadSeq) return;
      if (preload && preload.url === t.url) preload = null;
      return appendSegment(t, bytes, mySeq, ahead);
    }).catch((e) => {
      if (ahead !== aheadSeq) return;
      console.warn('[pcms-audio] next-track append failed', e);
      // Sluit de huidige MSE-stream zodat `ended` wél vuurt aan het eind van
      // dit nummer en `next()` het volgende nummer vers kan laden.
      if (mySeq === loadSeq && ms && ms.readyState === 'open') {
        try { ms.endOfStream(); } catch (err) {}
      }
    }).finally(() => {
      if (ahead !== aheadSeq) return;   // er loopt al een nieuwe
      chainFetching = false;
      if (tapeMode && mySeq === loadSeq && ms && ms.readyState === 'open' && chain.length && chain[chain.length - 1].qIndex < queue.length - 1) {
        ensureNextAppended();
      }
    });
  }

  // De rij is veranderd en wat klaarstaat is niet meer het volgende: eruit.
  let aheadSeq = 0;
  let appendAt = null;
  function cutAhead() {
    const last = chain[chain.length - 1];
    if (!last) return;
    appendAt = last.end;
    sbRun(() => sb.remove(last.end, Infinity)).catch(() => {});
  }
  function dropAhead() {
    aheadSeq++;
    chainFetching = false;
    dropPreload();
    if (!sb || !chain.length) return;
    chain = chain.slice(0, chain.indexOf(currentSegment()) + 1);
    cutAhead();
  }

  // Er komt niets meer achter: dan vuurt `ended` aan het eind.
  function closeStream() {
    const mine = ms;
    sbOps = sbOps.then(() => { if (mine && mine === ms && mine.readyState === 'open') try { mine.endOfStream(); } catch (e) {} });
  }

  // Drop played-out data so the buffer holds ~2 tracks at most (skip in tapeMode
  // so the whole mixtape remains one continuous seekable timeline).
  function pruneBuffer(curSeg) {
    if (tapeMode || !useMse() || !sb || !ms || ms.readyState !== 'open') return;
    const cut = curSeg.start - 0.5;
    if (cut <= 1) return;
    sbRun(() => sb.remove(0, cut)).catch(() => {});
    chain = chain.filter((s) => s.end > cut);
  }

  function currentSegment() {
    const t = audio.currentTime || 0;
    for (let i = 0; i < chain.length; i++) if (t < chain[i].end - 0.05) return chain[i];
    return chain[chain.length - 1] || null;
  }

  // Playback flowed across a track boundary (the gapless auto-advance):
  // update chrome/metadata, top the buffer up, evict what's been played.
  function maybeCrossBoundary() {
    const seg = currentSegment();
    if (!seg || seg.qIndex === currentIndex) return;
    currentIndex = seg.qIndex;
    const t = queue[currentIndex];
    if (t) {
      console.log('[pcms-audio] gapless auto-advance →', t.title);
      updateTrackChrome(t, { fromBoundary: true });
      reportHubPlay(t);
    }
    ensureNextAppended();
    pruneBuffer(seg);
    updatePositionState();
    savePlayerState();
  }

  // Start a fresh chain at queue[index]. Manual actions only (start/jump/
  // prev/next/restore) — those happen in the foreground, where starting a
  // new playback session is allowed.
  function chainStart(index, autoplay, mySeq, bytes) {
    teardownChain();
    ms = new MediaSource();
    const msUrl = URL.createObjectURL(ms);
    if (currentObjectUrl && currentObjectUrl !== msUrl) {
      try { URL.revokeObjectURL(currentObjectUrl); } catch (e) {}
    }
    currentObjectUrl = msUrl;
    try { audio.pause(); } catch (e) {}
    audio.src = msUrl;
    try { audio.load(); } catch (e) {}
    const bailToBlob = (e) => {
      console.warn('[pcms-audio] MSE unavailable, using blob playback', e);
      mseFailed = true;
      teardownChain();
      if (mySeq === loadSeq) applyBlobBytes(bytes, autoplay, mySeq, queue[index]?.type);
    };
    ms.addEventListener('sourceopen', () => {
      if (mySeq !== loadSeq || !ms) return;
      try {
        sb = ms.addSourceBuffer('audio/mpeg');
      } catch (e) { return bailToBlob(e); }
      appendSegment(queue[index], bytes, mySeq).then(() => {
        if (mySeq !== loadSeq) return;
        // Session-restore: land at the saved in-track position.
        if (pendingSeek > 0 && chain.length) {
          const seg = chain[0];
          try { audio.currentTime = Math.min(pendingSeek, Math.max(0, (seg.end - seg.start) - 0.25)); } catch (e) {}
          pendingSeek = 0;
        }
        ensureNextAppended();
      }).catch(bailToBlob);
    }, { once: true });
    if (autoplay) play();
  }

  // Current position/duration in TRACK coordinates (the MSE timeline is the
  // whole chain; the UI always shows the single playing track).
  // De positie BINNEN het huidige nummer. Apart van displayTimes(), want die
  // geeft in bandmodus de teller over de hele band -- en het opslaan van de
  // sessie heeft juist de trackpositie nodig: bij het herstellen begint de
  // keten opnieuw en start dit nummer weer op nul.
  function trackTijd() {
    if (far) return { cur: farCur(far.cur, far.dur), dur: far.dur };
    if (useMse() && chain.length) {
      const seg = currentSegment();
      if (seg) return { cur: Math.max(0, (audio.currentTime || 0) - seg.start), dur: seg.end - seg.start };
    }
    const rawDur = audio.duration;
    const dur = (isFinite(rawDur) && rawDur > 0) ? rawDur : (Number(queue[currentIndex]?.duration) || 0);
    const rawCur = audio.currentTime || 0;
    const cur = rawCur > 0
      ? rawCur
      : ((pendingSeek > 0 && pendingSeek < Number.MAX_SAFE_INTEGER) ? (dur > 0 ? Math.min(pendingSeek, dur) : pendingSeek) : 0);
    return { cur, dur };
  }

  // Een ander venster meldt zich hooguit een keer per seconde; ertussen tellen
  // we zelf door, maar niet eindeloos: wie zwijgt speelt misschien niet meer.
  const FAR_SILENT = 5;
  function farAge() { return (Date.now() - far.at) / 1000; }
  function farCur(cur, dur) {
    const now = (Number(cur) || 0) + (far.playing && farAge() < FAR_SILENT ? farAge() : 0);
    return dur > 0 ? Math.min(now, dur) : now;
  }

  // De lengte van de hele band, uit de bekende trackduren. Null zodra er van
  // een nummer geen duur bekend is: een som met gaten is een verzonnen getal,
  // en dan valt de teller liever terug op wat hij wel zeker weet.
  function bandDuur() {
    if (!queue.length) return null;
    let som = 0;
    for (const t of queue) {
      const d = Number(t && t.duration) || 0;
      if (d <= 0) return null;
      som += d;
    }
    return som;
  }

  /** Hoeveel band ligt er voor nummer `i`. */
  function bandOffset(i) {
    let som = 0;
    for (let n = 0; n < i && n < queue.length; n++) som += Number(queue[n].duration) || 0;
    return som;
  }

  /** Totale bandpositie en -duur (over alle nummers van de mixtape heen),
   *  gebruikt voor de twee rollende bandjes en het cassette-label. */
  function tapeTijden() {
    if (far) return { cur: farCur(far.bandCur, far.bandDur), dur: far.bandDur };
    if (tapeMode) {
      if (useMse() && chain.length && chain[0].qIndex === 0 && chain[chain.length - 1].qIndex === queue.length - 1) {
        return { cur: audio.currentTime || 0, dur: chain[chain.length - 1].end };
      }
      const totaal = bandDuur();
      if (totaal) return { cur: bandOffset(currentIndex) + (trackTijd().cur || 0), dur: totaal };
      if (useMse() && chain.length) return { cur: audio.currentTime || 0, dur: chain[chain.length - 1].end };
    }
    return trackTijd();
  }

  function totalTapeDuration() {
    if (!tapeMode) return 0;
    if (far) return far.bandDur || 0;
    if (useMse() && chain.length && chain[0].qIndex === 0 && chain[chain.length - 1].qIndex === queue.length - 1) {
      return chain[chain.length - 1].end || 0;
    }
    return bandDuur() || 0;
  }

  // EEN BANDJE HEEFT EEN TELLER, geen nummerpositie (shaer-tmyn). In bandmodus
  // lopen de balk en de teller over de hele band, door de nummers heen; in een
  // gewone wachtrij over het lopende nummer. Op 9-12 werd dit per nummer
  // (f9733aad); 18-12 terug naar de band, want een mixtape is een bandje en
  // geen lijst om uit te kiezen (Bart).
  function displayTimes() {
    return tapeMode ? tapeTijden() : trackTijd();
  }

  /**
   * Verhouding (0..1) over de hele mixtape voor de twee bandpakketten in de
   * cassette-graphic. Gebruikt de exacte totaaltijd wanneer alle duren of de
   * hele MSE-keten bekend zijn; bij ontbrekende duren (bijv. na direct klikken
   * op nummer k van N in een Fediverse-mixtape) wegen bekende duren met hun
   * eigen lengte en onbekende met het gemiddelde (of gewicht 1), zodat de twee
   * rollende bandjes direct op de juiste plek in de mixtape staan.
   */
  function tapeRatio() {
    if (!queue.length) return 0;
    if (far) return far.ratio || 0;
    const fullChain = useMse() && chain.length
      && chain[0].qIndex === 0
      && chain[chain.length - 1].qIndex === queue.length - 1;
    const knownTotal = bandDuur();
    if (fullChain || knownTotal) {
      const times = tapeTijden();
      return times.dur > 0 ? Math.max(0, Math.min(1, times.cur / times.dur)) : 0;
    }
    const tt = trackTijd();
    const curTrackDur = (Number(queue[currentIndex]?.duration) > 0)
      ? Number(queue[currentIndex].duration)
      : (isFinite(tt.dur) && tt.dur > 0 ? tt.dur : 0);
    const curTrackPos = Math.max(0, Number(tt.cur) || 0);
    let knownSum = 0;
    let knownCount = 0;
    for (let i = 0; i < queue.length; i++) {
      const d = (i === currentIndex && curTrackDur > 0) ? curTrackDur : (Number(queue[i]?.duration) || 0);
      if (d > 0) { knownSum += d; knownCount++; }
    }
    const fallbackW = knownCount > 0 ? (knownSum / knownCount) : 1;
    let totalW = 0;
    let beforeW = 0;
    for (let i = 0; i < queue.length; i++) {
      const w = (i === currentIndex && curTrackDur > 0)
        ? curTrackDur
        : ((Number(queue[i]?.duration) > 0) ? Number(queue[i].duration) : fallbackW);
      if (i < currentIndex) beforeW += w;
      totalW += w;
    }
    if (totalW <= 0) return 0;
    const within = curTrackDur > 0 ? Math.min(curTrackPos, curTrackDur) : 0;
    return Math.max(0, Math.min(1, (beforeW + within) / totalW));
  }

  // metaOnly: show the track in the UI but DON'T download its bytes yet.
  // Used by the site pre-seed so opening a page doesn't auto-download audio;
  // the blob is fetched lazily on the first play().
  // Persistently mark the current track (stays highlighted as long as it's active).
  function markPlaying(trackId) {
    document.querySelectorAll('.pat-playing').forEach((e) => e.classList.remove('pat-playing'));
    if (!trackId) return;
    const el = document.getElementById('track-' + trackId);
    if (el) el.classList.add('pat-playing');
  }
  // After an htmx navigation the post DOM is replaced → reapply the highlight.
  document.body.addEventListener('htmx:afterSettle', () => {
    const t = queue[currentIndex];
    if (t) markPlaying(t.id);
  });

  // Media Session metadata (lock-screen / notification info + artwork). Set per
  // track; the action handlers are wired once below. Keeping a live media session
  // is what lets iOS continue a programmatic auto-advance play() instead of
  // pausing it immediately.
  function updateMediaMetadata(t) {
    if (!('mediaSession' in navigator) || typeof MediaMetadata === 'undefined') return;
    try {
      const art = [];
      if (t && t.cover) {
        let u = t.cover; try { u = new URL(t.cover, location.href).href; } catch (e) {}
        art.push({ src: u, sizes: '512x512', type: '' });
      }
      navigator.mediaSession.metadata = new MediaMetadata({
        title: (t && t.title) || 'Untitled',
        artist: (t && t.artist) || '',
        album: albumName || '',
        artwork: art,
      });
    } catch (e) { /* non-fatal */ }
  }

  // All the visible per-track chrome: titles, covers, queue highlight, media
  // session metadata. Called from loadTrack AND from the gapless boundary-cross.
  function isVideoTrack(t) {
    return !!(t && (t.isVideo || /^video\//i.test(t.type || '')));
  }

  function trackEmbed(t) {
    if (!t) return null;
    if (t.embed && t.embed.provider) return t.embed;
    if (isVideoTrack(t) && t.url) return { provider: 'video', url: t.url, cover: t.cover || '', hls: !!t.hls };
    return null;
  }

  function recentTabLabels() {
    const lang = (document.documentElement.lang || 'en').toLowerCase().slice(0, 2);
    if (lang === 'nl') return { you: 'Door jou gespeeld', hub: 'Recent op de Hub', empty: 'Nog niets afgespeeld.' };
    if (lang === 'de') return { you: 'Von dir gespielt', hub: 'Zuletzt im Hub', empty: 'Noch nichts gespielt.' };
    return { you: 'Played by You', hub: 'Recently at Hub', empty: 'Nothing played yet.' };
  }

  function clipText(raw, max = 80) {
    const s = String(raw || '').replace(/\s+/g, ' ').trim();
    if (s.length <= max) return s;
    const cut = s.slice(0, max - 1);
    const sp = cut.lastIndexOf(' ');
    return (sp > max * 0.55 ? cut.slice(0, sp) : cut).trimEnd() + '\u2026';
  }

  function recordLocalRecentPlay(t, { fromBoundary = false } = {}) {
    if (!t || (!t.url && !t.embed)) return;
    if (fromBoundary && tapeMode) return;
    try {
      const key = 'klonkt.recent.plays';
      const prev = JSON.parse(localStorage.getItem(key) || '[]');
      const list = Array.isArray(prev) ? prev : [];
      const badge = t.isVideo ? 'Video'
        : (t.embed?.provider ? (t.embed.provider.charAt(0).toUpperCase() + t.embed.provider.slice(1)) : (tapeMode ? 'Mixtape' : 'Audio'));
      const cleanTitle = clipText(tapeMode ? (albumName || t.title || 'Mixtape') : (t.title || 'Untitled'), 80);
      const cleanArtist = clipText(t.artist || '', 60);
      const rawAlbum = tapeMode
        ? (albumName || t.title || 'Mixtape')
        : (queue.length > 1 ? (albumName || t.album || '') : '');
      const cleanAlbum = (tapeMode || (rawAlbum && rawAlbum !== t.title)) ? clipText(rawAlbum, 60) : '';
      const entry = {
        id: t.id || '',
        title: cleanTitle,
        artist: cleanArtist,
        album: cleanAlbum,
        cover: t.cover || '',
        url: tapeMode ? (queue[0]?.url || t.url || '') : (t.url || ''),
        type: t.type || '',
        isVideo: !!t.isVideo,
        ...(t.hls ? { hls: true } : {}),
        embed: t.embed || null,
        postUrl: t.postUrl || '',
        hubPlay: t.hubPlay || null,
        tape: !!tapeMode,
        tracks: (tapeMode || queue.length > 1) ? queue.slice() : null,
        startIndex: (!tapeMode && queue.length > 1) ? currentIndex : 0,
        badge,
        playedAt: Date.now(),
      };
      const sigFor = (x) => {
        if (!x) return '';
        if (x.tape) return 'tape:' + (x.tracks?.[0]?.url || x.url || x.album || x.title);
        return x.url || (x.embed && (x.embed.url || x.embed.ref)) || x.title;
      };
      const entrySig = sigFor(entry);
      const existing = list.find((x) => {
        const sig = sigFor(x);
        return sig && sig === entrySig;
      });
      entry.playCount = (Number(existing?.playCount) || 0) + 1;
      const filtered = list.filter((x) => {
        const sig = sigFor(x);
        return sig && sig !== entrySig;
      });
      filtered.unshift(entry);
      localStorage.setItem(key, JSON.stringify(filtered.slice(0, 15)));
      window.dispatchEvent(new CustomEvent('pcms:recent-plays'));
    } catch {}
  }

  let sheetRecentMode = 'you';
  let sheetHubCache = null;
  function renderSheetRecentTab(mode) {
    if (!sheetRecent || !sheetRecentList) return;
    const labels = recentTabLabels();
    sheetRecentMode = mode === 'hub' ? 'hub' : 'you';
    if (sheetTabYou) {
      sheetTabYou.textContent = labels.you;
      sheetTabYou.setAttribute('aria-selected', String(sheetRecentMode === 'you'));
    }
    if (sheetTabHub) {
      sheetTabHub.textContent = labels.hub;
      sheetTabHub.setAttribute('aria-selected', String(sheetRecentMode === 'hub'));
    }
    sheetRecent.hidden = false;
    if (sheetRecentMode === 'hub') {
      const renderHubHtml = (html) => {
        const doc = new DOMParser().parseFromString(html, 'text/html');
        const items = [...doc.querySelectorAll('.hub-recent-item')].slice(0, 8);
        sheetRecentList.replaceChildren();
        if (!items.length) {
          const empty = document.createElement('li');
          empty.className = 'audio-sheet-recent-empty';
          empty.textContent = labels.empty;
          sheetRecentList.appendChild(empty);
          return;
        }
        items.forEach((srcItem) => {
          const li = document.createElement('li');
          li.className = 'audio-sheet-recent-item';
          const title = clipText(srcItem.querySelector('.hub-recent-title')?.textContent?.trim() || 'Audio', 72);
          const sub = clipText(srcItem.querySelector('.fd-handle')?.textContent?.trim() || '', 64);
          const badge = srcItem.querySelector('.hub-media-badge')?.textContent?.trim() || '';
          const count = srcItem.querySelector('.hub-recent-count')?.textContent?.trim() || '';
          li.innerHTML = `<span class="asr-meta"><span class="asr-title">${escapeHtml(title)}</span>`
            + (sub ? `<span class="asr-sub">${escapeHtml(sub)}</span>` : '')
            + `</span>`
            + ((badge || count) ? `<span class="asr-aside">`
              + (badge ? `<span class="asr-badge">${escapeHtml(badge)}</span>` : '')
              + (count ? `<span class="asr-count">${escapeHtml(count)}</span>` : '')
              + `</span>` : '');
          const qAttr = srcItem.getAttribute('data-hub-queue');
          if (qAttr) {
            li.addEventListener('click', () => {
              try {
                const payload = JSON.parse(qAttr);
                if (Array.isArray(payload.tracks) && payload.tracks.length) {
                  setQueue(payload.tracks, 0, { albumName: payload.albumName || payload.album || '', asTape: !!(payload.asTape || payload.tape) });
                }
              } catch {}
            });
          }
          sheetRecentList.appendChild(li);
        });
      };
      if (sheetHubCache) {
        renderHubHtml(sheetHubCache);
      } else {
        fetch('/hub/recent', { credentials: 'same-origin' })
          .then((r) => (r.ok ? r.text() : ''))
          .then((html) => { if (html) { sheetHubCache = html; if (sheetRecentMode === 'hub') renderHubHtml(html); } })
          .catch(() => {});
      }
      return;
    }
    let items = [];
    try { items = JSON.parse(localStorage.getItem('klonkt.recent.plays') || '[]'); } catch {}
    items = Array.isArray(items) ? items.filter((it) => it && it.embed?.provider !== 'klonkt') : [];
    sheetRecentList.replaceChildren();
    if (!items.length) {
      const empty = document.createElement('li');
      empty.className = 'audio-sheet-recent-empty';
      empty.textContent = labels.empty;
      sheetRecentList.appendChild(empty);
      return;
    }
    items.slice(0, 8).forEach((item) => {
      const li = document.createElement('li');
      li.className = 'audio-sheet-recent-item';
      const count = `${Number(item.playCount) || 1}\u00d7`;
      const dispTitle = clipText(item.title || 'Audio', 72);
      const dispArtist = item.artist ? clipText(item.artist, 54) : '';
      li.innerHTML = `<span class="asr-meta"><span class="asr-title">${escapeHtml(dispTitle)}</span>`
        + (dispArtist ? `<span class="asr-sub">${escapeHtml(dispArtist)}</span>` : '')
        + `</span>`
        + `<span class="asr-aside">`
        + (item.badge ? `<span class="asr-badge">${escapeHtml(item.badge)}</span>` : '')
        + `<span class="asr-count">${escapeHtml(count)}</span>`
        + `</span>`;
      li.addEventListener('click', () => {
        const list = Array.isArray(item.tracks) && item.tracks.length ? item.tracks : [item];
        const startIdx = (!item.tape && Number.isInteger(item.startIndex) && item.startIndex >= 0 && item.startIndex < list.length) ? item.startIndex : 0;
        setQueue(list, startIdx, {
          albumName: item.tape ? (item.album || item.title || 'Mixtape') : (item.album || ''),
          asTape: !!item.tape,
        });
      });
      sheetRecentList.appendChild(li);
    });
  }

  function renderSheetRecent(t) {
    renderSheetRecentTab(t && t.hubPlay ? 'hub' : 'you');
  }

  if (sheetTabYou) sheetTabYou.addEventListener('click', () => renderSheetRecentTab('you'));
  if (sheetTabHub) sheetTabHub.addEventListener('click', () => renderSheetRecentTab('hub'));

  function updateTrackChrome(t, opts) {
    // In bandmodus staat het BANDJE op de speler. Wat er op dit moment klinkt
    // staat eronder, zoals een cassette een titel op het label heeft en de
    // nummers op het doosje.
    const hoofd = clipText(tapeMode ? (albumName || 'Mixtape') : (t.title || 'Untitled'), 80);
    const onder = clipText(tapeMode ? (t.title || '') : (t.artist || ''), 64);
    const albumLabel = (albumName && albumName !== t.title) ? clipText(albumName, 64) : '';
    titleEl.textContent  = hoofd;
    artistEl.textContent = onder;
    sheetTitle.textContent  = hoofd;
    sheetArtist.textContent = onder;
    sheetAlbum.textContent  = albumLabel;
    setCoverImage(cover,      t.cover);
    setCoverImage(sheetCover, t.cover);
    root.classList.toggle('has-jump', !!(t && (t.postUrl || t.id)));
    root.classList.remove('audio-player-hidden');
    document.body.classList.add('has-audio-player');
    if (!opts?.far) recordLocalRecentPlay(t, opts);
    renderQueue();
    renderSheetRecent(t);
    markPlaying(t.id);
    if (!opts?.far) updateMediaMetadata(t);
    if (ownWindow) document.title = [hoofd, onder].filter(Boolean).join(' · ');
    syncLeave();
  }

  function isVisualEmbed(provider, adapter) {
    const p = String(provider || '').toLowerCase();
    if (!p) return false;
    if (window.pcmsEmbedPlayer?.isVisualProvider?.(p)) return true;
    if (window.pcmsEmbedPlayer?.isVideoProvider?.(p)) return true;
    if (adapter && adapter.isFallback) return true;
    return p === 'klonkt' || p === 'spotify' || p === 'applemusic' || p === 'bandcamp' || p === 'tidal' || p === 'deezer';
  }

  function stopStageTracking() {
    if (stageTrackRaf) {
      cancelAnimationFrame(stageTrackRaf);
      stageTrackRaf = 0;
    }
  }

  function trackSheetStage(durationMs = 420) {
    const now = performance.now();
    stageTrackUntil = Math.max(stageTrackUntil, now + durationMs);
    if (stageTrackRaf) return;
    const step = (ts) => {
      syncStagePosition();
      if (ts < stageTrackUntil && (sheet.classList.contains('is-open') || sheetClosing)) {
        stageTrackRaf = requestAnimationFrame(step);
      } else {
        stageTrackRaf = 0;
        if (sheetClosing && !sheet.classList.contains('is-open')) {
          sheetClosing = false;
          syncStagePosition();
        }
      }
    };
    stageTrackRaf = requestAnimationFrame(step);
  }

  function destroyActiveEmbed() {
    if (activeEmbed) {
      try { if (activeEmbed.destroy) activeEmbed.destroy(); } catch (e) {}
      activeEmbed = null;
    }
    pendingEmbedProvider = '';
    embedCur = 0;
    embedDur = 0;
    stageDismissed = false;
    sheetClosing = false;
    stopStageTracking();
    if (sheetCloseTimer) { clearTimeout(sheetCloseTimer); sheetCloseTimer = 0; }
    embedMount.replaceChildren();
    stage.hidden = true;
    stage.classList.remove('is-audio-only', 'is-dragging');
    stage.removeAttribute('data-mode');
    stage.style.cssText = '';
    root.classList.remove('has-embed');
  }

  function syncStagePosition() {
    const provider = String((activeEmbed && activeEmbed.provider) || pendingEmbedProvider || '').toLowerCase();
    if ((!activeEmbed && !pendingEmbedProvider) || stageDismissed) {
      stage.hidden = true;
      stage.style.clipPath = '';
      return;
    }
    const isVisual = isVisualEmbed(provider, activeEmbed);
    if (!isVisual) {
      stage.hidden = false;
      stage.classList.add('is-audio-only');
      stage.removeAttribute('data-mode');
      stage.style.cssText = '';
      return;
    }
    stage.hidden = false;

    const applyRect = (mode, rect, subpixel) => {
      stage.classList.remove('is-audio-only');
      stage.dataset.mode = mode;
      stage.style.left = (subpixel ? rect.left.toFixed(1) : Math.round(rect.left)) + 'px';
      stage.style.top = (subpixel ? rect.top.toFixed(1) : Math.round(rect.top)) + 'px';
      stage.style.width = (subpixel ? rect.width.toFixed(1) : Math.round(rect.width)) + 'px';
      stage.style.height = (subpixel ? rect.height.toFixed(1) : Math.round(rect.height)) + 'px';
    };

    if (sheet.classList.contains('is-open') || sheetClosing) {
      const r = sheetCover.getBoundingClientRect();
      if (r.width > 40 && r.height > 40) {
        const pr = sheetPanel.getBoundingClientRect();
        const visTop = Math.max(0, pr.top);
        const visBottom = Math.min(window.innerHeight, pr.bottom);
        const visLeft = Math.max(0, pr.left);
        const visRight = Math.min(window.innerWidth, pr.right);
        if (r.bottom <= visTop + 2 || r.top >= visBottom - 2 || r.right <= visLeft + 2 || r.left >= visRight - 2) {
          if (sheetClosing && !sheet.classList.contains('is-open')) {
            stage.classList.add('is-audio-only');
            stage.removeAttribute('data-mode');
            stage.style.cssText = '';
            return;
          }
          applyRect('sheet', r, true);
          stage.style.clipPath = 'inset(100% 0 0 0)';
          return;
        }
        applyRect('sheet', r, true);
        const ct = Math.max(0, Math.round(visTop - r.top));
        const cb = Math.max(0, Math.round(r.bottom - visBottom));
        const cl = Math.max(0, Math.round(visLeft - r.left));
        const cr = Math.max(0, Math.round(r.right - visRight));
        stage.style.clipPath = (ct || cb || cl || cr) ? `inset(${ct}px ${cr}px ${cb}px ${cl}px)` : '';
        return;
      }
    }
    const slot = document.getElementById('hub-player-slot');
    if (slot) {
      if (observedSlot !== slot) {
        if (slotObserver) slotObserver.disconnect();
        observedSlot = slot;
        if (typeof ResizeObserver !== 'undefined') {
          slotObserver = new ResizeObserver(() => syncStagePosition());
          slotObserver.observe(slot);
        }
      }
      const r = slot.getBoundingClientRect();
      if (slot.offsetParent !== null && r.width > 40 && r.height > 40) {
        const host = slot.closest('#speler');
        const hr = host ? host.getBoundingClientRect() : { top: 0, bottom: window.innerHeight, left: 0, right: window.innerWidth };
        const visTop = Math.max(0, hr.top);
        const visBottom = Math.min(window.innerHeight, hr.bottom);
        const visLeft = Math.max(0, hr.left);
        const visRight = Math.min(window.innerWidth, hr.right);
        if (r.bottom <= visTop + 4 || r.top >= visBottom - 4 || r.right <= visLeft + 4 || r.left >= visRight - 4) {
          stage.classList.add('is-audio-only');
          stage.removeAttribute('data-mode');
          stage.style.cssText = '';
          return;
        }
        applyRect('dock', r, false);
        const ct = Math.max(0, Math.round(visTop - r.top));
        const cb = Math.max(0, Math.round(r.bottom - visBottom));
        const cl = Math.max(0, Math.round(visLeft - r.left));
        const cr = Math.max(0, Math.round(r.right - visRight));
        stage.style.clipPath = (ct || cb || cl || cr) ? `inset(${ct}px ${cr}px ${cb}px ${cl}px)` : '';
        return;
      }
    }
    // Op losse desktoppagina's zonder eigen speler-slot (zoals /news) tonen we
    // een compacte zwevende speler zodat video/Klonkt zichtbaar opent. Wie van
    // /hub of /news/preview wegnavigeert (of op mobiel de sheet sluit) houdt
    // rustig audio-only op de achtergrond.
    const curPostUrl = String((queue[currentIndex] && queue[currentIndex].postUrl) || '');
    const fromDashboard = /(?:^|\/)(?:hub|news\/preview)(?:$|[/?#])/.test(curPostUrl);
    if (!hasFullPlayer() && !slot && !fromDashboard) {
      stage.classList.remove('is-audio-only');
      stage.dataset.mode = 'pip';
      stage.style.cssText = '';
      if (provider === 'klonkt') stage.style.height = '280px';
      return;
    }
    stage.classList.add('is-audio-only');
    stage.removeAttribute('data-mode');
    stage.style.cssText = '';
  }

  function currentEmbedMeta() {
    // Een video die in een ander venster speelt is hier een titel met knoppen.
    if (far) return { provider: '', isEmbed: false, isVideo: false, isVisual: false };
    const cur = queue[currentIndex] || null;
    const em = trackEmbed(cur);
    const provider = String((activeEmbed && activeEmbed.provider) || pendingEmbedProvider || (em && em.provider) || '').toLowerCase();
    return {
      provider,
      isEmbed: !!(activeEmbed || pendingEmbedProvider || provider),
      isVideo: !!(provider && window.pcmsEmbedPlayer?.isVideoProvider?.(provider)),
      isVisual: isVisualEmbed(provider, activeEmbed),
    };
  }

  function embedBgWarningText() {
    const lang = (document.documentElement.lang || 'en').toLowerCase().slice(0, 2);
    if (lang === 'nl') return 'Let op: ingesloten media (zoals YouTube of Spotify) speelt op mobiel niet door op de achtergrond.';
    if (lang === 'de') return 'Hinweis: Eingebettete Medien (wie YouTube oder Spotify) spielen auf Mobilgeräten nicht im Hintergrund weiter.';
    return 'Note: embedded media (like YouTube or Spotify) does not keep playing in the background on mobile.';
  }

  function setPackRadius(el, r) {
    if (!el) return;
    const val = typeof r === 'number' ? r.toFixed(1) : String(r);
    el.setAttribute('r', val);
    el.style.r = val + 'px';
  }

  function syncSheetVisuals(dt, em) {
    const provider = String((em && em.provider) || '').toLowerCase();
    const isVisual = !!(em && (em.isVisual || em.isVideo || (activeEmbed && activeEmbed.isFallback)));
    const isKlonkt = provider === 'klonkt';
    const isAudioEmbed = isVisual && !em?.isVideo && !isKlonkt;
    const isThirdPartyEmbed = !!(em && em.isEmbed && provider && provider !== 'video');
    const isIframeOnly = !!(isVisual && provider !== 'video' && (
      (activeEmbed && activeEmbed.isFallback)
      || isKlonkt || provider === 'spotify' || provider === 'applemusic'
      || provider === 'bandcamp' || provider === 'tidal' || provider === 'deezer'
      || provider === 'vimeo' || provider === 'peertube'
    ));
    const showTape = !!tapeMode && !isVisual && currentIndex >= 0;
    if (sheetEmbedNote) {
      sheetEmbedNote.hidden = !isThirdPartyEmbed;
      if (isThirdPartyEmbed) sheetEmbedNote.textContent = embedBgWarningText();
    }
    if (sheetCover) {
      sheetCover.hidden = showTape;
      sheetCover.classList.toggle('is-video', isVisual);
      sheetCover.classList.toggle('is-klonkt', isKlonkt);
      sheetCover.classList.toggle('is-audio-embed', isAudioEmbed);
    }
    if (sheetProgress) sheetProgress.hidden = isIframeOnly;
    if (sheetControls) sheetControls.hidden = isIframeOnly && queue.length <= 1;
    const playingNow = livePlaying();
    if (sheetStop) sheetStop.hidden = !showTape;
    const wind = windDir();
    if (sheet) {
      sheet.classList.toggle('is-tape-mode', showTape);
      sheet.classList.toggle('is-playing', showTape && playingNow);
      sheet.classList.toggle('is-winding', showTape && !!wind);
      sheet.classList.toggle('is-winding-back', showTape && wind < 0);
    }
    if (sheetTape) {
      sheetTape.hidden = !showTape;
      sheetTape.classList.toggle('is-playing', showTape && playingNow);
      sheetTape.classList.toggle('is-winding', showTape && !!wind);
      sheetTape.classList.toggle('is-winding-back', showTape && wind < 0);
      if (showTape) {
        const curT = queue[currentIndex] || {};
        const tapeTotal = totalTapeDuration();
        if (sheetTapeTitle) sheetTapeTitle.textContent = clipText(albumName || curT.title || 'Mixtape', 54);
        if (sheetTapeArtist) sheetTapeArtist.textContent = clipText(curT.title || curT.artist || '', 60);
        if (sheetTapeSide) sheetTapeSide.textContent = tapeTotal > 0 ? `SIDE A · ${formatTime(tapeTotal)}` : 'SIDE A';
        const ratio = tapeRatio();
        setPackRadius(sheetTapePackL, 33 - ratio * 14);
        setPackRadius(sheetTapePackR, 19 + ratio * 14);
      } else {
        setPackRadius(sheetTapePackL, '33');
        setPackRadius(sheetTapePackR, '19');
      }
    }
  }

  function syncSeekUi(dt) {
    if (activeEmbed || !dt) return;
    const cur = Math.max(0, Number(dt.cur) || 0);
    const dur = (isFinite(dt.dur) && dt.dur > 0) ? dt.dur : 0;
    // Op een bandje dezelfde verhouding als de spoelen en als seekToRatio:
    // die rekent ook met geschatte duren als er nog een ontbreekt.
    const pct = tapeMode
      ? tapeRatio() * 100
      : (dur > 0 ? Math.max(0, Math.min(100, (cur / dur) * 100)) : 0);
    seekFill.style.width = pct + '%';
    sheetSeekFill.style.width = pct + '%';
    currentEl.textContent = formatTime(cur);
    sheetCurrent.textContent = formatTime(cur);
    totalEl.textContent = formatTime(dur);
    sheetTotal.textContent = formatTime(dur);
  }

  const windDir = () => (far ? far.wind || 0 : (winder ? winder.richting : 0));

  function livePlaying() {
    if (far) return !!far.playing;
    return activeEmbed ? !!isPlaying : (!!isPlaying && !audio.paused && !audio.ended);
  }

  function emitUpdate() {
    const dt = activeEmbed ? { cur: embedCur, dur: embedDur } : displayTimes();
    const em = currentEmbedMeta();
    const playingNow = livePlaying();
    if (!playingNow && root.classList.contains('is-playing')) {
      isPlaying = false;
      root.classList.remove('is-playing');
    }
    syncSeekUi(dt);
    syncSheetVisuals(dt, em);
    window.dispatchEvent(new CustomEvent('pcms:player-update', {
      detail: {
        queue: queue.slice(),
        currentIndex,
        isPlaying: playingNow,
        albumName,
        tapeMode,
        tapeRatio: tapeMode ? tapeRatio() : 0,
        tapeDur: totalTapeDuration(),
        windDir: windDir(),
        isEmbed: em.isEmbed,
        isVideo: em.isVideo,
        isVisualEmbed: em.isVisual,
        embedProvider: em.provider,
        cur: dt.cur,
        dur: dt.dur,
      },
    }));
    if (link && (!far || far.line === roomLine)) link.changed();
  }

  // Rapporteer daadwerkelijk afgespeelde Hub-tracks/bandjes/embeds aan de eigen
  // Klonkt-proxy, met dezelfde ontdubbeling als op hub.klonkt.com.
  let lastHubPlayKey = '';
  let lastHubPlayAt = 0;
  let lastHubTapePost = '';
  function reportHubPlay(t) {
    const hp = t && t.hubPlay;
    if (!hp || !hp.url || !hp.post) { lastHubTapePost = ''; return; }
    const now = Date.now();
    if (hp.tape) {
      if (lastHubTapePost === hp.post) return;
      if (now - lastHubPlayAt < 5000) return;
      lastHubTapePost = hp.post;
      lastHubPlayAt = now;
    } else {
      lastHubTapePost = '';
      const key = hp.post + '#' + (hp.track ?? 0);
      if (key === lastHubPlayKey && now - lastHubPlayAt < 60000) return;
      if (now - lastHubPlayAt < 5000) return;
      lastHubPlayKey = key;
      lastHubPlayAt = now;
    }
    fetch(hp.url, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        post: hp.post,
        track: hp.track ?? 0,
        before: hp.before || '',
        actor: hp.actor || '',
        tape: !!hp.tape,
        ...(hp.ref ? { ref: hp.ref } : {}),
      }),
    }).then((res) => {
      if (res && res.ok) window.dispatchEvent(new CustomEvent('pcms:hub-played'));
    }).catch(() => {});
  }

  async function startEmbedTrack(t, mySeq) {
    if (!window.pcmsEmbedPlayer?.mount) {
      console.error('[pcms-audio] pcmsEmbedPlayer niet beschikbaar');
      return;
    }
    const em = trackEmbed(t);
    if (!em || !em.provider) return;
    const trackUrl = t.url || '';
    stageTitle.textContent = t.title || t.artist || em.provider || 'Media';
    const provider = String(em.provider || '').toLowerCase();
    pendingEmbedProvider = provider;
    const visualPending = isVisualEmbed(provider, null);
    stage.classList.toggle('is-audio-only', !visualPending);
    stageDismissed = false;
    root.classList.add('has-embed', 'audio-loading');
    emitUpdate();
    // Position and unhide the stage BEFORE mounting so YouTube/iframes never
    // initialize inside display:none (which stalls YT.Player onReady).
    syncStagePosition();
    if (sheet.classList.contains('is-open')) trackSheetStage(450);
    try {
      const adapter = await window.pcmsEmbedPlayer.mount(embedMount, { ...em, cover: em.cover || t.cover || '' }, {
        onReady(meta) {
          if (mySeq !== loadSeq) return;
          root.classList.remove('audio-loading');
          if (meta && meta.duration) {
            embedDur = meta.duration;
            totalEl.textContent = formatTime(embedDur);
            sheetTotal.textContent = formatTime(embedDur);
          }
          if (meta && meta.title && !t.title) {
            t.title = meta.title;
            updateTrackChrome(t);
          }
          if (meta && meta.artwork && !t.cover) {
            t.cover = meta.artwork;
            updateTrackChrome(t);
          }
          emitUpdate();
        },
        onPlay() {
          if (mySeq !== loadSeq) return;
          isPlaying = true;
          root.classList.add('is-playing');
          root.classList.remove('audio-loading', 'audio-needs-tap');
          if (pendingSeek > 0 && activeEmbed && activeEmbed.seek) activeEmbed.seek(pendingSeek);
          pendingSeek = 0;
          mediaRegistry().setActive(registrySelf);
          if ('mediaSession' in navigator) { try { navigator.mediaSession.playbackState = 'playing'; } catch (e) {} }
          reportHubPlay(t);
          emitUpdate();
        },
        onPause() {
          if (mySeq !== loadSeq) return;
          isPlaying = false;
          root.classList.remove('is-playing');
          if ('mediaSession' in navigator) { try { navigator.mediaSession.playbackState = 'paused'; } catch (e) {} }
          emitUpdate();
        },
        onEnded() {
          if (mySeq !== loadSeq) return;
          next();
        },
        onProgress(cur, total) {
          if (mySeq !== loadSeq) return;
          embedCur = cur || 0;
          if (total > 0) embedDur = total;
          const pct = embedDur > 0 ? Math.max(0, Math.min(100, (embedCur / embedDur) * 100)) : 0;
          seekFill.style.width = pct + '%';
          sheetSeekFill.style.width = pct + '%';
          currentEl.textContent = formatTime(embedCur);
          totalEl.textContent = formatTime(embedDur);
          sheetCurrent.textContent = formatTime(embedCur);
          sheetTotal.textContent = formatTime(embedDur);
          emitUpdate();
        },
      });
      if (mySeq !== loadSeq) {
        try { adapter.destroy?.(); } catch (e) {}
        return;
      }
      pendingEmbedProvider = '';
      activeEmbed = adapter;
      if (adapter.setVolume) {
        try { adapter.setVolume(audio.muted ? 0 : Math.round(audio.volume * 100)); } catch (e) {}
      }
      const visualActive = isVisualEmbed(activeEmbed.provider, activeEmbed);
      stage.classList.toggle('is-audio-only', !visualActive);
      emitUpdate();
      syncStagePosition();
      if (sheet.classList.contains('is-open')) trackSheetStage(450);
      adapter.play();
    } catch (err) {
      if (mySeq !== loadSeq) return;
      pendingEmbedProvider = '';
      root.classList.remove('audio-loading');
      syncStagePosition();
      emitUpdate();
      console.error('[pcms-audio] embed load failed', trackUrl, err);
    }
  }

  function loadTrack(index, autoplay, metaOnly) {
    if (!queue[index]) {
      console.warn('[pcms-audio] loadTrack: no track at index', index);
      return;
    }
    currentIndex = index;
    const t = queue[index];
    if (!metaOnly) {
      if (autoplay) takeSpeaker();
      stopWind(true);
      teardownChain();
      isPlaying = false;
      root.classList.remove('is-playing');
      try {
        if (useMse()) audio.pause();
        audio.removeAttribute('src');
        audio.load();
      } catch (e) {}
      if (currentObjectUrl) {
        try { URL.revokeObjectURL(currentObjectUrl); } catch (e) {}
        currentObjectUrl = null;
      }
      syncSeekUi(displayTimes());
    }
    destroyActiveEmbed();
    const em = trackEmbed(t);
    if (!t.url && !(em && em.provider)) {
      console.error('[pcms-audio] track has no url or embed', t);
      return;
    }
    console.log('[pcms-audio] loading', t.title, t.url || em?.provider, metaOnly ? '(meta only)' : '');
    // Metadata + chrome update synchronously so the UI reacts instantly while
    // the bytes download.
    updateTrackChrome(t);
    emitUpdate();

    if (metaOnly) return;

    const mySeq = ++loadSeq;

    if (em && em.provider) {
      dropPreload();
      mediaRegistry().setActive(registrySelf);
      if (autoplay) startEmbedTrack(t, mySeq);
      return;
    }

    // Fast path: the bytes for this exact track were already prefetched while
    // the previous track played → no gap, no fetch window.
    let bytesP;
    if (preload && preload.url === t.url && preload.bytes) {
      bytesP = Promise.resolve(preload.bytes);
      preload = null;
    } else {
      // Not preloaded (or still in flight) → drop any stale preload and fetch
      // fresh, retrying transient failures before giving up.
      dropPreload();
      root.classList.add('audio-loading');
      bytesP = fetchTrackBytes(t.url, 3);
    }
    bytesP.then((bytes) => {
      if (mySeq !== loadSeq) return;
      root.classList.remove('audio-loading');
      if (useMseForTrack(t)) chainStart(index, autoplay, mySeq, bytes);
      else applyBlobBytes(bytes, autoplay, mySeq, t.type);
    }).catch((err) => onLoadError(err, mySeq));
  }

  // True when the viewport is in the mobile sheet-layout — matches the CSS
  // breakpoint where .audio-sheet slides up full-width from the bottom
  // (@media max-width:719.98px). On wider/desktop widths the sheet is a centered
  // panel, so we do NOT auto-open it there.
  // Three layouts (Robin 2026-06-15): phone (<768) = fullscreen sheet;
  // tablet/car (768–1199) = large landscape full-player (tablet + car-mode);
  // desktop (≥1200) = mini-player only, NO full player. matchMedia so this
  // exactly follows the CSS breakpoints.
  function playerTier() {
    if (window.matchMedia('(min-width: 1200px)').matches) return 'desktop';
    if (window.matchMedia('(min-width: 768px)').matches) return 'tablet';
    return 'phone';
  }
  function hasFullPlayer() { return ownWindow || playerTier() !== 'desktop'; }
  function isMobileView() { return playerTier() === 'phone'; }

  function setQueue(tracks, startIdx, opts) {
    const there = far && far.own ? far : idle;
    if (there && Array.isArray(tracks) && tracks.length) {
      there.line.send('setQueue', tracks, startIdx, opts);   // daar is de kamer
      return;
    }
    far = null;
    idle = null;
    queueId = newQueueId();
    pendingSeek = Number(opts && opts.at) || 0;
    // Wat je zelf in de rij zette blijft staan als je iets anders start.
    const mine = tapeMode ? [] : queue.slice(currentIndex + 1).filter((t) => t.added);
    queue = Array.isArray(tracks) ? tracks.slice() : [];
    albumName = (opts && opts.albumName) || '';
    tapeMode = !!(opts && opts.asTape);
    if (opts && Array.isArray(opts.later)) later = opts.later;
    if (mine.length && tapeMode) later.unshift({ tracks: mine, albumName: '', asTape: false });
    else if (mine.length) queue.splice(Math.max(0, Math.min(Number(startIdx) || 0, queue.length - 1)) + 1, 0, ...mine);
    zetKnopStanden();
    if (!queue.length) return;
    const resolvedIdx = typeof startIdx === 'number' ? Math.max(0, Math.min(startIdx, queue.length - 1)) : 0;
    currentIndex = resolvedIdx;
    // Open the full sheet first on mobile/tablet so visual embeds (YouTube,
    // Klonkt, video) mount directly into a visible sheet stage and animate up
    // cleanly with the sheet instead of measuring an off-screen rect.
    if (hasFullPlayer()) openSheet();
    loadTrack(resolvedIdx, true);
  }

  /** Dit venster gaat klinken: de luidspreker is nu van ons. */
  function takeSpeaker() {
    clearTimeout(heirTimer);
    heirTimer = 0;
    seeded = false;
    if (link) link.claim();
  }

  /**
   * Een knop, terwijl een ander venster de speler heeft. Speelt het daar, dan
   * gaat de knop daarheen (true). Staat het stil, dan speelt het hier verder:
   * het geluid komt uit het venster waar je op afspelen drukt, en alleen daar
   * weet de browser zeker dat jij het wilde. Is er een kamer, dan klinkt alles
   * daar.
   */
  function elsewhere(what, ...args) {
    if (far) {
      if (far.playing || far.own) { far.line.send(what, ...args); return true; }
      pendingSeek = what === 'play' ? trackTijd().cur : 0;
      far = null;
      return false;
    }
    if (!idle || !queue.length) return false;
    // De kamer is leeg en hier staat nog iets klaar: dat gaat erheen.
    const n = queue.length;
    const index = { next: (currentIndex + 1) % n, prev: (currentIndex + n - 1) % n, jumpTo: args[0] }[what] ?? currentIndex;
    setQueue(queue, index, { albumName, asTape: tapeMode, later, at: what === 'play' ? trackTijd().cur : 0 });
    return true;
  }

  function play() {
    if (elsewhere('play')) return;
    takeSpeaker();
    const t = queue[currentIndex];
    const em = trackEmbed(t);
    if (em && em.provider) {
      stageDismissed = false;
      if (!activeEmbed) {
        loadTrack(currentIndex, true);
      } else {
        activeEmbed.play();
        syncStagePosition();
      }
      return;
    }
    if (!audio.src) {
      // Nothing fetched yet (pre-seed showed metadata only, or a load is still
      // in flight). Kick off the blob load for the current track and autoplay.
      if (t) loadTrack(currentIndex, true);
      return;
    }
    const p = audio.play();
    if (p && typeof p.catch === 'function') {
      p.catch((err) => {
        console.warn('[pcms-audio] play() rejected:', err.name, err.message);
        // Browser autoplay policy blocked it (typically after 3-4
        // auto-plays on iOS Safari, or when the tab was temporarily inactive).
        // Show a visual hint for the user to tap play.
        if (err && err.name === 'NotAllowedError') {
          root.classList.add('audio-needs-tap');
          if (sheet) sheet.classList.add('audio-needs-tap');
          leaveRoom();   // een kamer die niet mag klinken is er geen
        }
        isPlaying = false;
        root.classList.remove('is-playing');
        emitUpdate();
      });
    }
  }
  function pause()      {
    if (far) { far.line.send('pause'); return; }
    if (heirTimer) { clearTimeout(heirTimer); heirTimer = 0; root.classList.remove('audio-loading'); }
    stopWind();
    if (activeEmbed) { activeEmbed.pause(); return; }
    audio.pause();
    isPlaying = false;
    root.classList.remove('is-playing');
    if ('mediaSession' in navigator) { try { navigator.mediaSession.playbackState = 'paused'; } catch (e) {} }
    emitUpdate();
  }
  function togglePlay() {
    if (far) { far.playing ? pause() : play(); return; }
    const t = queue[currentIndex];
    if (activeEmbed || trackEmbed(t)) {
      isPlaying ? pause() : play();
      return;
    }
    audio.paused ? play() : pause();
  }
  function next() {
    if (!queue.length || elsewhere('next')) return;
    pendingSeek = 0;
    if (later.length && currentIndex >= queue.length - 1) {
      const { tracks, ...how } = later[0];
      setQueue(tracks, 0, { ...how, later: later.slice(1) });
      return;
    }
    // Aan het eind van een bandje: stoppen. `ended` roept deze functie aan, dus
    // zonder deze tak begint de band na het laatste nummer weer vooraan.
    if (tapeMode && currentIndex >= queue.length - 1) { pause(); return; }
    loadTrack((currentIndex + 1) % queue.length, true);
  }
  function prev() {
    if (!queue.length || elsewhere('prev')) return;
    // seekBy zet hem op 'het eind' als je over het begin heen terugspoelt.
    if (pendingSeek !== Number.MAX_SAFE_INTEGER) pendingSeek = 0;
    // En aan het begin ook niet omlopen. Terugspoelen voorbij het begin levert
    // de kop van de band op, niet het laatste nummer.
    if (tapeMode && currentIndex === 0) {
      try { audio.currentTime = 0; } catch (e) { /* nog niets geladen */ }
      return;
    }
    loadTrack(currentIndex === 0 ? queue.length - 1 : currentIndex - 1, true);
  }
  function close() {
    if (far) { far.line.send('close'); return; }
    pause();
    unload();
    mediaRegistry().release(registrySelf);
    clearPlayer();
    savePlayerState();
  }
  /** Alles wat klinkt of laadt weg; wat er op de speler staat blijft staan. */
  function unload() {
    destroyActiveEmbed();
    isPlaying = false;
    root.classList.remove('is-playing');
    loadSeq++;  // cancel any in-flight load
    dropPreload();
    teardownChain();
    if (currentObjectUrl) { try { URL.revokeObjectURL(currentObjectUrl); } catch (e) {} }
    currentObjectUrl = null;
    try { audio.pause(); audio.removeAttribute('src'); audio.load(); } catch (e) {}
  }
  /** Een lege speler, uit beeld. */
  function clearPlayer() {
    root.classList.add('audio-player-hidden');
    document.body.classList.remove('has-audio-player');
    closeSheet();
    queue = [];
    later = [];
    albumName = '';
    tapeMode = false;
    isPlaying = false;
    root.classList.remove('is-playing');
    zetKnopStanden();
    emitUpdate();
  }

  if (sheetQueueList) {
    sheetQueueList.addEventListener('click', (e) => {
      const gone = e.target.closest('[data-queue-remove]');
      if (gone) removeFromQueue(gone.dataset.queueRemove);
    });
    sheetQueueList.addEventListener('click', (e) => {
      if (tapeMode) return;   // op een bandje kies je geen nummer
      const target = e.target.closest('[data-idx]');
      if (!target || e.target.closest('[data-queue-remove]')) return;
      const idx = parseInt(target.dataset.idx, 10);
      if (isNaN(idx) || idx < 0 || idx >= queue.length) return;
      if (idx !== currentIndex) jumpTo(idx);
      else if (!livePlaying()) play();
    });
  }

  function removeButton(index, title) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'audio-sheet-queue-remove';
    b.dataset.queueRemove = String(index);
    b.textContent = '×';
    b.setAttribute('aria-label', `${leaveText.remove}: ${title || ''}`);
    return b;
  }

  function renderQueue() {
    if (!queue.length) { sheetQueue.hidden = true; return; }
    sheetQueueList.innerHTML = '';
    queue.forEach((t, i) => {
      const li = document.createElement('li');
      li.className = 'audio-sheet-queue-item' + (i === currentIndex ? ' is-current' : '');
      li.dataset.idx = String(i);
      // OP EEN BANDJE KIES JE NIET. De lijst blijft staan -- je mag zien wat
      // erop staat -- maar als tekst en niet als knop: dezelfde opmaak, zonder
      // de belofte dat je erin kunt prikken. Zie ook de cassette in de post.
      const btn = document.createElement(tapeMode ? 'div' : 'button');
      if (!tapeMode) { btn.type = 'button'; btn.dataset.idx = String(i); }
      btn.className = 'audio-sheet-queue-btn';
      btn.setAttribute('aria-current', i === currentIndex ? 'true' : 'false');
      btn.innerHTML = `<span class="aqi-num">${i + 1}.</span> <span class="aqi-title">${escapeHtml(clipText(t.title || 'Untitled', 72))}</span>`
                  + (t.artist ? `<span class="aqi-artist">${escapeHtml(clipText(t.artist, 48))}</span>` : '');
      li.appendChild(btn);
      if (!tapeMode && i > currentIndex) li.appendChild(removeButton(i, t.title));
      sheetQueueList.appendChild(li);
    });
    // Wat daarna komt: een bandje, of wat je tijdens een bandje toevoegde.
    later.forEach((batch, i) => {
      const li = document.createElement('li');
      li.className = 'audio-sheet-queue-item is-later';
      const what = document.createElement('div');
      what.className = 'audio-sheet-queue-btn';
      const title = batch.albumName || (batch.tracks[0] && batch.tracks[0].title) || '';
      what.innerHTML = `<span class="aqi-num" aria-hidden="true">${batch.asTape ? '📼' : '↳'}</span> <span class="aqi-title">${escapeHtml(clipText(title, 72))}</span>`
        + (batch.tracks.length > 1 ? `<span class="aqi-artist">${batch.tracks.length}×</span>` : '');
      li.append(what, removeButton(queue.length + i, title));
      sheetQueueList.appendChild(li);
    });
    sheetQueue.hidden = queue.length + later.length < 2;
    sheetQueueList.classList.toggle('is-tape', tapeMode);
  }

  function escapeHtml(s) {
    return String(s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;');
  }

  // ============================================================
  // 4b. Mutual exclusion — shared media registry (see embed-player.js).
  // ============================================================
  // All players (this site player + YouTube/SoundCloud/Spotify embeds)
  // register themselves in window.pcmsMediaRegistry. Starting one pauses
  // the previous. This is the precise replacement for the old focus/blur
  // heuristic for embeds with a real JS API. (The blur fallback below stays
  // for iframe-only embeds without an API: Bandcamp/Apple Music/Vimeo.)
  function mediaRegistry() {
    if (window.pcmsMediaRegistry) return window.pcmsMediaRegistry;
    const r = {
      _active: null,
      setActive(player) {
        if (this._active && this._active !== player && this._active.pause) {
          try { this._active.pause(); } catch (e) {}
        }
        this._active = player;
        // Een embed in deze pagina begint: ook een ander venster zwijgt dan.
        if (player !== registrySelf && far && far.playing) far.line.send('pause');
      },
      release(player) { if (this._active === player) this._active = null; },
    };
    window.pcmsMediaRegistry = r;
    return r;
  }
  const registrySelf = { pause() {
    if (activeEmbed) { try { activeEmbed.pause(); } catch (e) {} }
    try { audio.pause(); } catch (e) {}
  } };
  mediaRegistry();   // hier maken, zodat embed-player.js deze gebruikt

  // ============================================================
  // 5. Audio element events → UI sync
  // ============================================================
  // Error counter prevents an infinite loop when ALL tracks are broken.
  let consecutiveErrors = 0;

  audio.addEventListener('play',  () => {
    isPlaying = true;
    root.classList.add('is-playing');
    root.classList.remove('audio-needs-tap');  // hide tap hint
    if (sheet) sheet.classList.remove('audio-needs-tap');
    mediaRegistry().setActive(registrySelf);   // pause any currently playing embeds
    if ('mediaSession' in navigator) { try { navigator.mediaSession.playbackState = 'playing'; } catch (e) {} }
    emitUpdate();
  });

  // Media Session action handlers (wired once): lock-screen / headset / car
  // controls, and — crucially — an active session so iOS keeps a programmatic
  // auto-advance playing instead of pausing it the instant it starts.
  if ('mediaSession' in navigator) {
    const ms = navigator.mediaSession;
    const wire = (action, fn) => { try { ms.setActionHandler(action, fn); } catch (e) { /* unsupported action */ } };
    wire('play', () => play());
    wire('pause', () => pause());
    wire('previoustrack', () => prev());
    wire('nexttrack', () => next());
    wire('seekto', (e) => {
      if (!e || e.seekTime == null) return;
      // Lock-screen scrubber works in TRACK coordinates (positionState below).
      if (useMse() && chain.length) {
        const seg = currentSegment();
        if (seg) { try { audio.currentTime = seg.start + Math.min(e.seekTime, seg.end - seg.start - 0.1); } catch (er) {} }
        return;
      }
      if (audio.duration) { try { audio.currentTime = e.seekTime; } catch (er) {} }
    });
  }
  // Lock-screen / notification scrubber: report per-track position, not the
  // whole-chain timeline.
  function updatePositionState() {
    if (!('mediaSession' in navigator) || !navigator.mediaSession.setPositionState) return;
    try {
      const dt = displayTimes();
      if (!isFinite(dt.dur) || !dt.dur) return;
      navigator.mediaSession.setPositionState({
        duration: dt.dur,
        playbackRate: audio.playbackRate || 1,
        position: Math.min(dt.cur, dt.dur),
      });
    } catch (e) { /* non-fatal */ }
  }
  // Reset the error counter only on a REAL playback start (`playing`), not the
  // eager `play` event. `play` fires before any network/decode error, so resetting
  // there would prevent the 3-strikes stop from ever triggering on a broken
  // track → infinite "next" loop. `playing` only fires when audio is actually playing.
  audio.addEventListener('playing', () => {
    consecutiveErrors = 0;
    if (useMse()) ensureNextAppended(); else preloadNext();
    updatePositionState();
    reportHubPlay(queue[currentIndex]);
  });
  audio.addEventListener('pause', () => { isPlaying = false; root.classList.remove('is-playing'); if ('mediaSession' in navigator) { try { navigator.mediaSession.playbackState = 'paused'; } catch (e) {} } emitUpdate(); });
  audio.addEventListener('ended', next);
  audio.addEventListener('error', (e) => {
    if (!audio.getAttribute('src')) return;
    const code = audio.error ? audio.error.code : '?';
    console.error('[pcms-audio] playback error', code, audio.src, e);
    if (useMse() && ms) {
      // The MSE pipeline failed (decode/append) → permanently fall back to the
      // blob engine for this session and retry the SAME track.
      console.warn('[pcms-audio] MSE failed, falling back to blob playback');
      mseFailed = true;
      teardownChain();
      if (queue[currentIndex]) loadTrack(currentIndex, true);
      return;
    }
    consecutiveErrors++;
    // On network/decode error: skip to next track instead of stalling.
    // Max 3 consecutive errors before giving up (otherwise infinite loop).
    if (consecutiveErrors < 3 && queue.length > 1) {
      console.warn('[pcms-audio] auto-skip to next after error', consecutiveErrors);
      setTimeout(next, 400);
    }
  });
  function bridgeMseGapOrAdvance() {
    if (!useMse() || !chain.length) return;
    const cur = audio.currentTime || 0;
    if (sb && sb.buffered.length > 1) {
      for (let r = 0; r < sb.buffered.length - 1; r++) {
        const rangeEnd = sb.buffered.end(r);
        const nextStart = sb.buffered.start(r + 1);
        if (cur >= rangeEnd - 0.2 && cur < nextStart) {
          try { audio.currentTime = nextStart + 0.01; } catch (e) {}
          maybeCrossBoundary();
          return;
        }
      }
    }
    const lastSeg = chain[chain.length - 1];
    if (!chainFetching && lastSeg && cur >= lastSeg.end - 0.15 && lastSeg.qIndex <= currentIndex) {
      const hasMore = tapeMode ? currentIndex < queue.length - 1 : queue.length > 1;
      if (hasMore) next();
    }
  }
  audio.addEventListener('waiting', () => bridgeMseGapOrAdvance());
  audio.addEventListener('stalled', () => {
    console.warn('[pcms-audio] stalled at', audio.currentTime);
    bridgeMseGapOrAdvance();
  });
  audio.addEventListener('volumechange', () => { root.classList.toggle('is-muted', audio.muted || audio.volume === 0); });
  audio.addEventListener('timeupdate', () => {
    // Gapless boundary: in MSE mode a track change is just the timeline
    // flowing past a segment edge — detect it here and update the chrome.
    if (useMse() && chain.length) {
      maybeCrossBoundary();
      bridgeMseGapOrAdvance();
    }
    const dt = displayTimes();
    if (!dt.dur || isNaN(dt.dur) || !isFinite(dt.dur)) {
      if (tapeMode) emitUpdate();
      return;
    }
    emitUpdate();
  });

  function formatTime(s) {
    if (!s || isNaN(s)) return '0:00';
    const m = Math.floor(s / 60), sec = Math.floor(s % 60);
    return m + ':' + (sec < 10 ? '0' : '') + sec;
  }

  /**
   * Waar op de BAND ligt deze verhouding? Geeft het nummer en de positie erin.
   *
   * Dit is de hele truc van hele-band-seek (shaer-tmyn). De balk toont de hele
   * band, dus aanklikken moet ook over de hele band gaan -- en de keten houdt
   * maar een nummer vooruit, dus een balk die de hele band belooft maar binnen
   * het lopende nummer zoekt, ziet eruit alsof het werkt en doet het niet.
   * Dezelfde omrekening werkt op BEIDE motoren: de blob-motor (iOS) heeft geen
   * doorlopende tijdlijn, dus daar is dit de enige manier.
   */
  function bandPositie(ratio) {
    const totaal = bandDuur();
    if (!totaal) return null;
    const doel = Math.max(0, Math.min(ratio, 1)) * totaal;
    for (let i = 0; i < queue.length; i++) {
      const start = bandOffset(i);
      const eind = start + (Number(queue[i].duration) || 0);
      if (doel < eind || i === queue.length - 1) {
        return { index: i, binnen: Math.max(0, Math.min(doel - start, (Number(queue[i].duration) || 0) - 0.25)) };
      }
    }
    return null;
  }

  /** Naar een plek op de band: binnen de keten, het lopende nummer, of laden. */
  function naarBandPlek(index, binnen) {
    const inChain = useMse() && chain.length ? chain.find((s) => s.qIndex === index) : null;
    if (inChain) {
      try { audio.currentTime = inChain.start + Math.min(binnen, Math.max(0, (inChain.end - inChain.start) - 0.15)); } catch (er) {}
      maybeCrossBoundary();
    } else if (index === currentIndex && isFinite(audio.duration) && audio.duration > 0) {
      try { audio.currentTime = Math.min(binnen, Math.max(0, audio.duration - 0.25)); } catch (er) {}
    } else {
      pendingSeek = binnen;
      loadTrack(index, !audio.paused);
      return;
    }
    updatePositionState();
    emitUpdate();
  }

  /**
   * Seek op een bandje: de verhouding geldt voor de hele band. Met de hele band
   * in de MSE-keten is dat een gewone sprong; anders rekenen we om naar nummer
   * + positie, en ontbreekt er een duur, dan wegen onbekende nummers met het
   * gemiddelde -- dezelfde weging als tapeRatio(), zodat balk, spoelen en
   * klikplek elkaar niet tegenspreken (die weging is van Robin, 8f16eb0e).
   */
  function seekTape(ratio) {
    if (useMse() && chain.length && chain[0].qIndex === 0 && chain[chain.length - 1].qIndex === queue.length - 1) {
      const totalEnd = chain[chain.length - 1].end;
      try { audio.currentTime = Math.max(0, Math.min(ratio * totalEnd, Math.max(0, totalEnd - 0.15))); } catch (er) {}
      maybeCrossBoundary();
      updatePositionState();
      emitUpdate();
      return;
    }
    const plek = bandPositie(ratio);
    if (plek) { naarBandPlek(plek.index, plek.binnen); return; }
    const tt = trackTijd();
    const curTrackDur = (Number(queue[currentIndex]?.duration) > 0)
      ? Number(queue[currentIndex].duration)
      : (isFinite(tt.dur) && tt.dur > 0 ? tt.dur : 0);
    let knownSum = 0;
    let knownCount = 0;
    for (let i = 0; i < queue.length; i++) {
      const d = (i === currentIndex && curTrackDur > 0) ? curTrackDur : (Number(queue[i]?.duration) || 0);
      if (d > 0) { knownSum += d; knownCount++; }
    }
    const fallbackW = knownCount > 0 ? (knownSum / knownCount) : 1;
    const weights = queue.map((q, i) => (i === currentIndex && curTrackDur > 0)
      ? curTrackDur
      : ((Number(q?.duration) > 0) ? Number(q.duration) : fallbackW));
    const totalW = weights.reduce((a, b) => a + b, 0);
    if (!(totalW > 0)) return;
    const doel = ratio * totalW;
    let acc = 0;
    for (let i = 0; i < queue.length; i++) {
      const w = weights[i];
      if (doel < acc + w || i === queue.length - 1) {
        const frac = w > 0 ? Math.max(0, Math.min(1, (doel - acc) / w)) : 0;
        const bekend = (i === currentIndex && curTrackDur > 0) ? curTrackDur : (Number(queue[i]?.duration) || 0);
        naarBandPlek(i, bekend > 0 ? Math.min(frac * bekend, Math.max(0, bekend - 0.25)) : 0);
        return;
      }
      acc += w;
    }
  }

  // Een bandje zoekt over de hele band (seekTape); een gewone wachtrij binnen
  // het lopende nummer, en speelt aan het eind door naar het volgende.
  function seekToRatio(rawRatio) {
    const ratio = Math.max(0, Math.min(1, Number(rawRatio) || 0));
    if (far) { far.line.send('seekToRatio', ratio); return; }
    if (activeEmbed) {
      if (activeEmbed.seek && embedDur > 0) activeEmbed.seek(ratio * embedDur);
      return;
    }
    if (tapeMode && queue.length > 1) { seekTape(ratio); return; }
    if (useMse() && chain.length) {
      const seg = currentSegment();
      if (seg) {
        const segDur = Math.max(0, seg.end - seg.start);
        const within = Math.min(ratio * segDur, Math.max(0, segDur - 0.15));
        try { audio.currentTime = seg.start + within; } catch (er) {}
        updatePositionState();
        emitUpdate();
      }
      return;
    }
    const dur = (isFinite(audio.duration) && audio.duration > 0)
      ? audio.duration
      : (Number(queue[currentIndex]?.duration) || 0);
    if (!dur) return;
    const targetTime = Math.min(ratio * dur, Math.max(0, dur - 0.15));
    if (isFinite(audio.duration) && audio.duration > 0) {
      try { audio.currentTime = targetTime; } catch (er) {}
    } else {
      pendingSeek = targetTime;
    }
    updatePositionState();
    emitUpdate();
  }

  function attachSeek(seekEl) {
    seekEl.addEventListener('click', (e) => {
      const rect = seekEl.getBoundingClientRect();
      if (!rect.width) return;
      seekToRatio((e.clientX - rect.left) / rect.width);
    });
  }
  attachSeek(seek);
  attachSeek(sheetSeek);

  // Volume + mute persist across sessions/pages via localStorage.
  const VOL_KEY = 'pcmsVolume', MUTE_KEY = 'pcmsMuted';
  const saveVol = () => { try { localStorage.setItem(VOL_KEY, String(audio.volume)); localStorage.setItem(MUTE_KEY, audio.muted ? '1' : '0'); } catch (e) { /* private mode */ } };
  let _initVol = parseFloat(localStorage.getItem(VOL_KEY));
  if (!isFinite(_initVol) || _initVol < 0 || _initVol > 1) _initVol = 0.8;
  audio.volume = _initVol;
  volumeSlider.value = Math.round(_initVol * 100);
  if (localStorage.getItem(MUTE_KEY) === '1') audio.muted = true;
  root.classList.toggle('is-muted', audio.muted || audio.volume === 0);
  volumeSlider.addEventListener('input', () => {
    audio.volume = volumeSlider.value / 100;
    if (volumeSlider.value > 0) audio.muted = false;
    if (activeEmbed?.setVolume) { try { activeEmbed.setVolume(audio.muted ? 0 : Math.round(audio.volume * 100)); } catch (e) {} }
    saveVol();
  });
  muteBtn.addEventListener('click', () => {
    audio.muted = !audio.muted;
    if (activeEmbed?.setVolume) { try { activeEmbed.setVolume(audio.muted ? 0 : Math.round(audio.volume * 100)); } catch (e) {} }
    saveVol();
  });

  // ============================================================
  // 6. Control wiring
  // ============================================================
  playBtn.addEventListener('click', togglePlay);
  /**
   * De vier knoppen in de juiste stand zetten. In bandmodus zijn het
   * spoelknoppen: ander teken, ander woord, en vasthouden spoelt door.
   */
  function zetKnopStanden() {
    for (const id of SPOELKNOPPEN) {
      const b = $(id);
      if (!b) continue;
      const vooruit = id.endsWith('next');
      b.innerHTML = tapeMode ? (vooruit ? SVG.ff : SVG.rew) : (vooruit ? SVG.next : SVG.prev);
      const label = tapeMode ? (vooruit ? 'Vooruitspoelen' : 'Terugspoelen') : (vooruit ? 'Volgende' : 'Vorige');
      b.setAttribute('aria-label', label);
      b.setAttribute('title', label);
      b.classList.toggle('is-wind', tapeMode);
    }
  }

  // Een KLIK: een nummer verder, of in bandmodus een stukje spoelen. Dat laatste
  // is er voor toetsenbord en schermlezer, want vasthouden is met een
  // spatiebalk geen gebaar.
  const TIK_SPOEL_S = 5;
  let lastWindStepAt = 0;
  const tapSpoel = (dir) => {
    if (Date.now() - lastWindStepAt < 260) return;
    seekBy(dir * TIK_SPOEL_S);
  };
  prevBtn.addEventListener('click', () => (tapeMode ? tapSpoel(-1) : prev()));
  nextBtn.addEventListener('click', () => (tapeMode ? tapSpoel(1) : next()));
  sheetPlay.addEventListener('click', () => (tapeMode ? (!livePlaying() && play()) : togglePlay()));
  if (sheetStop) sheetStop.addEventListener('click', () => pause());
  sheetPrev.addEventListener('click', () => (tapeMode ? tapSpoel(-1) : prev()));
  sheetNext.addEventListener('click', () => (tapeMode ? tapSpoel(1) : next()));

  // VASTHOUDEN spoelt door. Op de knop zelf indrukken, maar loslaten op
  // document: glijdt je vinger van de knop af, dan hoort de band te stoppen en
  // niet door te blijven spoelen.
  for (const id of SPOELKNOPPEN) {
    const b = $(id);
    if (!b) continue;
    b.addEventListener('pointerdown', () => { if (tapeMode) startWind(id.endsWith('next') ? 1 : -1); });
  }
  document.addEventListener('pointerup', () => stopWind());
  document.addEventListener('pointercancel', () => stopWind());

  // ============================================================
  // 7. Sheet expand/close + drag-down-to-close
  // ============================================================
  // Back button closes the sheet on mobile: on open we push a history entry
  // so the phone back button (popstate) closes the sheet first instead of
  // leaving the page. We balance it on a UI-initiated close via history.back().
  let sheetHistoryPushed = false;

  function openSheet() {
    if (!hasFullPlayer()) return; // desktop (≥1200): no full player, mini-player only
    if (sheetCloseTimer) { clearTimeout(sheetCloseTimer); sheetCloseTimer = 0; }
    sheetClosing = false;
    if (sheet.classList.contains('is-open')) {
      syncSheetVisuals(displayTimes(), currentEmbedMeta());
      syncStagePosition();
      trackSheetStage(420);
      return;
    }
    sheet.classList.add('is-open');
    sheet.setAttribute('aria-hidden', 'false');
    document.body.classList.add('audio-sheet-locked');
    syncSheetVisuals(displayTimes(), currentEmbedMeta());
    // Phone + tablet: push a history entry so the back button closes the sheet first.
    if (!ownWindow) try { history.pushState({ pcmsSheet: true }, ''); sheetHistoryPushed = true; } catch (e) {}
    syncStagePosition();
    trackSheetStage(450);
  }
  function closeSheet(fromPopstate) {
    if (ownWindow || !sheet.classList.contains('is-open')) return;
    if (sheetCloseTimer) { clearTimeout(sheetCloseTimer); sheetCloseTimer = 0; }
    const provider = String((activeEmbed && activeEmbed.provider) || pendingEmbedProvider || '').toLowerCase();
    const shouldTrackClose = hasFullPlayer() && !!(activeEmbed || pendingEmbedProvider) && isVisualEmbed(provider, activeEmbed) && !stageDismissed;
    sheet.classList.remove('is-open');
    sheet.setAttribute('aria-hidden', 'true');
    document.body.classList.remove('audio-sheet-locked');
    sheetPanel.style.removeProperty('--pcms-drag-y');
    sheetBackdrop.style.removeProperty('--pcms-sheet-progress');
    if (shouldTrackClose) {
      sheetClosing = true;
      trackSheetStage(450);
      sheetCloseTimer = setTimeout(() => {
        sheetCloseTimer = 0;
        if (sheetClosing && !sheet.classList.contains('is-open')) {
          sheetClosing = false;
          stopStageTracking();
          syncStagePosition();
        }
      }, 380);
    } else {
      sheetClosing = false;
      stopStageTracking();
      syncStagePosition();
    }
    // UI close (X / swipe / backdrop / Esc): pop our own history entry so the
    // next back button navigates normally. On a popstate close (back button itself)
    // the entry is already popped.
    const wasPushed = sheetHistoryPushed;
    sheetHistoryPushed = false;
    if (wasPushed && !fromPopstate) { try { history.back(); } catch (e) {} }
  }
  sheetPanel.addEventListener('transitionend', (e) => {
    if (e.target !== sheetPanel || e.propertyName !== 'transform') return;
    if (sheetCloseTimer) { clearTimeout(sheetCloseTimer); sheetCloseTimer = 0; }
    if (sheetClosing && !sheet.classList.contains('is-open')) {
      sheetClosing = false;
    }
    stopStageTracking();
    syncStagePosition();
  });
  sheetPanel.addEventListener('scroll', () => {
    if (activeEmbed || pendingEmbedProvider) syncStagePosition();
  }, { passive: true });
  window.addEventListener('popstate', () => {
    if (sheet.classList.contains('is-open')) closeSheet(true);
  });
  // Clicking the mini-player track info:
  //  - DESKTOP (≥1200px): jump to the post the track came from (if known),
  //    via htmx so audio keeps playing. No post known → fall back to the sheet.
  //  - MOBILE/TABLET: always open the full now-playing sheet.
  function scrollToTrack(trackId) {
    if (!trackId) { window.scrollTo(0, 0); return; }
    const el = document.getElementById('track-' + trackId);
    if (!el) { window.scrollTo(0, 0); return; }
    el.scrollIntoView({ block: 'center', behavior: 'smooth' });
    el.classList.add('pat-flash');
    setTimeout(() => el.classList.remove('pat-flash'), 1600);
  }
  function resolveTrackPostUrl(t) {
    if (!t) return '';
    if (t.hubPlay?.post && (!t.postUrl || !/[?&]post=/.test(t.postUrl))) {
      const p = new URLSearchParams();
      if (t.hubPlay.actor) p.set('actor', t.hubPlay.actor);
      p.set('post', t.hubPlay.post);
      return '/hub?' + p.toString();
    }
    return t.postUrl || '';
  }
  function goToPost(url, trackId, isHub) {
    const hash = (!isHub && trackId) ? ('#track-' + trackId) : '';
    if (window.htmx && url.charAt(0) === '/') {
      try {
        const readerFeed = isHub ? document.getElementById('reader-feed') : null;
        const hubSection = isHub ? document.getElementById('hub-feed') : null;
        const swapReaderOnly = !!(readerFeed && (!hubSection || !hubSection.hasAttribute('data-fd-inactive')));
        const p = swapReaderOnly
          ? window.htmx.ajax('GET', url, { target: '#reader-feed', swap: 'outerHTML scroll:#hub-feed:top show:#hub-feed:top' })
          : window.htmx.ajax('GET', url, { target: '#pcms-main', swap: 'innerHTML' });
        history.pushState({}, '', url + hash);
        const go = () => {
          syncStagePosition();
          if (!isHub) setTimeout(() => scrollToTrack(trackId), 60);
        };
        if (p && typeof p.then === 'function') p.then(go); else setTimeout(go, 150);
        return;
      } catch (e) { /* fall back to full navigation */ }
    }
    location.href = url + hash;
  }
  expandTrigger.addEventListener('click', () => {
    const t = queue[currentIndex];
    // Only on true desktop (≥1200, no full-player) do we jump to the post/hub.
    // Tablet + phone have a full-player → open it (same as mobile behaviour).
    const jumpToPost = !hasFullPlayer();
    if (jumpToPost && t) {
      // 1) Track played from a post or the Hub → return right to that single post.
      const targetUrl = resolveTrackPostUrl(t);
      if (targetUrl) {
        const isHub = /^\/hub(?:$|[/?#])/.test(targetUrl) || !!t.hubPlay;
        goToPost(targetUrl, t.id, isHub);
        return;
      }
      // 2) Site-wide track (no postUrl) → look up the post via the track id.
      if (t.id) {
        fetch('/audio/track/' + encodeURIComponent(t.id) + '/post')
          .then((r) => (r.ok ? r.json() : null))
          .then((d) => { if (d && d.url) goToPost(d.url, t.id); else openSheet(); })
          .catch(() => openSheet());
        return;
      }
    }
    openSheet();
  });
  sheetClose.addEventListener('click', () => closeSheet());
  sheetBackdrop.addEventListener('click', () => closeSheet());
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && sheet.classList.contains('is-open')) closeSheet();
  });
  // Resized to desktop width (≥1200) while the full player is open? Close it —
  // the full player doesn't exist on desktop.
  window.addEventListener('resize', () => {
    if (!hasFullPlayer() && sheet.classList.contains('is-open')) closeSheet();
    syncStagePosition();
  });
  document.addEventListener('htmx:afterSettle', () => syncStagePosition());
  document.body.addEventListener('pcmsNav', () => syncStagePosition());
  document.addEventListener('scroll', () => { if (activeEmbed || pendingEmbedProvider) syncStagePosition(); }, { passive: true, capture: true });
  stageClose.addEventListener('click', () => close());
  stageExpand.addEventListener('click', () => {
    const t = queue[currentIndex];
    const targetUrl = resolveTrackPostUrl(t);
    if (hasFullPlayer()) openSheet();
    else if (targetUrl) goToPost(targetUrl, t.id, /^\/hub(?:$|[/?#])/.test(targetUrl) || !!t.hubPlay);
  });

  // Fallback for mutual exclusion. For YouTube/SoundCloud/Spotify embeds the
  // registry already handles this precisely (real play events). But for
  // iframe-only embeds WITHOUT a JS API (Bandcamp/Apple/Vimeo) and for the
  // iframe FALLBACK (when an ad-blocker blocks the player API) there is no
  // play event: we catch those via focus. User clicks such an iframe →
  // window 'blur' → pause our player. (For API embeds this is at worst a
  // harmless double-pause.)
  window.addEventListener('blur', () => {
    setTimeout(() => {
      const el = document.activeElement;
      // Only embed iframes (inside .folio-embed) pause the player — not a
      // random iframe (captcha/ad/map) that happens to receive focus.
      if (el && el.tagName === 'IFRAME' && el.closest('.folio-embed') && audio.src && !audio.paused) {
        pause();
      }
    }, 0);
  });

  // Drag-down-to-close on touch devices.
  //
  // We set --pcms-drag-y as a CSS custom prop instead of writing
  // sheetPanel.style.transform directly. The reason: on desktop the panel
  // uses `transform: translate(-50%, 0)` for horizontal centering. Writing
  // `style.transform = translateY(...)` would obliterate the -50% and the
  // panel would jump rightward. With a custom prop, audio.css composes the
  // final transform per breakpoint:
  //   mobile:   transform: translateY(var(--pcms-drag-y, 0))
  //   desktop:  transform: translate(-50%, var(--pcms-drag-y, 0))
  let dragStartX = 0, dragStartY = 0, dragLastY = 0, isDragging = false, dragMoved = false, dragEligible = false;
  function onTouchStart(e) {
    if (!e.touches || e.touches.length !== 1) { dragEligible = false; return; }
    if (!sheet.classList.contains('is-open') || sheetPanel.scrollTop > 0) { dragEligible = false; return; }
    const target = e.target;
    if (target && target.closest && target.closest('.audio-seek, input, select, textarea')) {
      dragEligible = false;
      return;
    }
    dragEligible = true;
    dragStartX = e.touches[0].clientX;
    dragStartY = dragLastY = e.touches[0].clientY;
    isDragging = false;
    dragMoved = false;
  }
  function onStageTouchStart(e) {
    if (!e.touches || e.touches.length !== 1) { dragEligible = false; return; }
    if (!sheet.classList.contains('is-open') || stage.dataset.mode !== 'sheet' || activeEmbed?.provider !== 'video') {
      dragEligible = false;
      return;
    }
    if (sheetPanel.scrollTop > 0) { dragEligible = false; return; }
    // Laat de onderste balk van de native HTML5-videospeler (scrubber/controls) vrij.
    const rect = stage.getBoundingClientRect();
    if (rect.bottom - e.touches[0].clientY < 54) { dragEligible = false; return; }
    dragEligible = true;
    dragStartX = e.touches[0].clientX;
    dragStartY = dragLastY = e.touches[0].clientY;
    isDragging = false;
    dragMoved = false;
  }
  function onTouchMove(e) {
    if (!dragEligible || !e.touches || e.touches.length !== 1) return;
    const x = e.touches[0].clientX;
    const y = e.touches[0].clientY;
    const dx = x - dragStartX;
    const dy = y - dragStartY;
    if (!isDragging) {
      // Alleen omlaag-swipe vanaf de top sluit de sheet; omhoog-swipe laat
      // het paneel vrij naar de Queue scrollen.
      if (sheetPanel.scrollTop > 0 || dy <= 10 || Math.abs(dx) > dy) return;
      isDragging = true;
      dragMoved = true;
      stopStageTracking();
      sheetPanel.classList.add('is-dragging');
      sheetBackdrop.classList.add('is-dragging');
      stage.classList.add('is-dragging');
    }
    if (e.cancelable) e.preventDefault();
    dragLastY = y;
    const clamped = Math.max(0, dy);
    sheetPanel.style.setProperty('--pcms-drag-y', clamped + 'px');
    const progress = Math.max(0, 1 - clamped / Math.max(1, sheetPanel.offsetHeight));
    sheetBackdrop.style.setProperty('--pcms-sheet-progress', String(progress));
    syncStagePosition();
  }
  function onTouchEnd() {
    dragEligible = false;
    if (!isDragging) return;
    isDragging = false;
    sheetPanel.classList.remove('is-dragging');
    sheetBackdrop.classList.remove('is-dragging');
    stage.classList.remove('is-dragging');
    const dy = dragLastY - dragStartY;
    if (dy > 100) {
      closeSheet();
    } else {
      sheetPanel.style.removeProperty('--pcms-drag-y');
      sheetBackdrop.style.removeProperty('--pcms-sheet-progress');
      trackSheetStage(420);
    }
  }
  sheetPanel.addEventListener('touchstart', onTouchStart, { passive: true });
  sheetPanel.addEventListener('touchmove', onTouchMove, { passive: false });
  sheetPanel.addEventListener('touchend', onTouchEnd, { passive: true });
  sheetPanel.addEventListener('touchcancel', onTouchEnd, { passive: true });
  stage.addEventListener('touchstart', onStageTouchStart, { passive: true });
  stage.addEventListener('touchmove', onTouchMove, { passive: false });
  stage.addEventListener('touchend', onTouchEnd, { passive: true });
  stage.addEventListener('touchcancel', onTouchEnd, { passive: true });
  if (sheetTape) {
    sheetTape.addEventListener('click', () => {
      if (dragMoved) { dragMoved = false; return; }
      togglePlay();
    });
  }

  // ============================================================
  // 8. Hook up post-audio-track + post-album-cover-btn + .pat-row + .post-album-playall
  // ============================================================
  // Four entry points fire the same play action:
  //   - .pat-play              → single-track widget in a post
  //   - .pat-row               → track row inside an album/playlist tracklist
  //   - .post-album-cover-btn  → big cover button (plays album from track 0)
  //   - .post-album-playall    → "Speel album" / "Speel playlist" button
  //
  // For .pat-play the metadata lives on the surrounding .post-audio-track
  // wrapper. For the other three the data is on the button itself. The
  // handler reads from button-first, falls back to wrapper.
  // Event delegation on document.body instead of per-button listeners. This
  // survives HTMX history-restores: the mobile back button (popstate) lets HTMX
  // restore #pcms-main from its snapshot; a per-element `data-pcms-attached` flag
  // would leave dead buttons (flag baked into the snapshot, listener gone). One
  // delegated listener works regardless of how many times the DOM is (re)swapped.
  // WELKE KNOPPEN DEZE SPELER BEDIENT. Let op: dit is een LIJST MET NAMEN, geen
  // regel over data-attributen. Een nieuwe knop die keurig data-pcms-track-url
  // en data-pcms-album-id draagt doet dus niets zolang hij hier niet bij staat.
  // Precies daar liep de cassetteknop op vast (21-8): de opmaak klopte, de
  // gegevens klopten, en er gebeurde niets.
  const PLAY_SELECTOR =
    '.post-audio-track .pat-play, .post-album-tracks .pat-row, .post-album-cover-btn, .post-album-playall, .tape-btn--play';
  document.body.addEventListener('click', (e) => {
    // Media-kaarten buiten .fd-layout (bijv. losse /news-pagina) gebruiken dezelfde
    // data-hub-queue + data-hub-play markup als het Fediverse/Hub-dashboard.
    const hubBtn = e.target.closest('[data-hub-play]');
    if (hubBtn && !hubBtn.closest('.fd-layout')) {
      const item = hubBtn.closest('[data-hub-queue]');
      if (!item) return;
      e.preventDefault();
      e.stopPropagation();
      try {
        const data = JSON.parse(item.dataset.hubQueue);
        if (!Array.isArray(data.tracks) || !data.tracks.length) return;
        const playIndex = Number(hubBtn.dataset.hubPlay);
        const startIdx = Math.max(0, data.tracks.findIndex((tr) => tr.index === playIndex));
        const sameTape = !!data.asTape && tapeMode
          && queue.length === data.tracks.length
          && data.tracks.every((tr, idx) => queue[idx]?.url === tr.url);
        if (sameTape) {
          jumpTo(startIdx);
          if (hasFullPlayer()) openSheet();
        } else {
          setQueue(data.tracks, startIdx, {
            albumName: data.albumName || '',
            asTape: !!data.asTape,
          });
        }
      } catch (err) { console.error('[pcms-audio] bad hub queue JSON', err); }
      return;
    }
    const btn = e.target.closest(PLAY_SELECTOR);
    if (!btn || btn.closest('[data-hub-queue]') || btn.hasAttribute('data-hub-play')) return;
    e.preventDefault();
    e.stopPropagation();
    // The post you're playing FROM = the current page (embeds live in post content).
    // Store it on the track(s) so the desktop mini-player can jump back to it —
    // survives the sessionStorage resume as well.
    const postUrl = location.pathname + location.search;
    // Resolve metadata: button-first, then closest .post-audio-track wrapper
    // (only inline single-track widgets put the data on the wrapper).
    const wrapper = btn.closest('.post-audio-track');
    const albumId   = btn.dataset.pcmsAlbumId  || (wrapper && wrapper.dataset.pcmsAlbumId);
    const trackData = btn.dataset.pcmsTrack    || (wrapper && wrapper.dataset.pcmsTrack);
    const trackUrl  = btn.dataset.pcmsTrackUrl || (wrapper && wrapper.dataset.pcmsTrackUrl);
    console.log('[pcms-audio] click', { btn: btn.className, albumId, trackUrl, hasTrackData: !!trackData });

    if (albumId) {
      const album = document.getElementById(albumId);
      if (!album) { console.error('[pcms-audio] album not found:', albumId); return; }
      try {
        const tracks = JSON.parse(album.dataset.pcmsAlbum);
        tracks.forEach((t) => { t.postUrl = postUrl; });
        // Start at the clicked track if we know its index or URL, else start at 0
        // (cover-btn and playall both want to start from the beginning).
        const explicitIdx = btn.dataset.tapeTrack != null ? parseInt(btn.dataset.tapeTrack, 10) : NaN;
        const startIdx = Number.isInteger(explicitIdx) && explicitIdx >= 0 && explicitIdx < tracks.length
          ? explicitIdx
          : (trackUrl ? tracks.findIndex(t => t.url === trackUrl) : 0);
        const resolvedIdx = startIdx >= 0 ? startIdx : 0;
        const isMixtape = album.dataset.pcmsAlbumKind === 'mixtape';
        // Als deze mixtape al actief is, spring dan direct naar het gekozen nummer
        // (gapless binnen de MSE-keten wanneer die er al in zit).
        if (isMixtape && tapeMode && queue.length === tracks.length
            && tracks.every((t, idx) => queue[idx]?.url === t.url)) {
          jumpTo(resolvedIdx);
          if (hasFullPlayer()) openSheet();
        } else {
          // Een mixtape gaat als EEN object de speler in: de titel van het bandje
          // op de speler, de teller over de hele band, en spoelen in seconden.
          // De soort staat al op het blok (data-pcms-album-kind), dus hier is het
          // een doorgeefje en geen tweede plek die iets afleidt.
          setQueue(tracks, resolvedIdx, {
            albumName: album.dataset.pcmsAlbumTitle || '',
            asTape: album.dataset.pcmsAlbumKind === 'mixtape',
          });
        }
      } catch(err) { console.error('[pcms-audio] bad album JSON', err, album.dataset.pcmsAlbum); }
    } else if (trackData) {
      try {
        const t = JSON.parse(trackData);
        t.postUrl = postUrl;
        setQueue([t], 0);
      } catch(err) { console.error('[pcms-audio] bad track JSON', err, trackData); }
    } else if (trackUrl) {
      // Fallback: at minimum we have the signed URL
      setQueue([{ url: trackUrl, title: 'Track', artist: '', cover: '', postUrl }], 0);
    } else {
      console.error('[pcms-audio] no track data or url on button or wrapper', btn);
    }
  });

  // ============================================================
  // 8b. Admin playlist delete (event delegation)
  // ============================================================
  // The post-album embed renders a [data-pcms-playlist-delete] button
  // top-right when the viewer is admin (server decides; not client).
  // We delegate from document.body so HTMX-swapped content works too.
  document.body.addEventListener('click', async (e) => {
    const btn = e.target.closest('[data-pcms-playlist-delete]');
    if (!btn) return;
    e.preventDefault();
    e.stopPropagation();
    const id = btn.dataset.pcmsPlaylistDelete;
    const title = btn.dataset.pcmsPlaylistTitle || id;
    if (!id) return;
    if (!confirm(`Playlist "${title}" verwijderen? De embed in deze post toont vanaf nu een placeholder.`)) return;
    btn.disabled = true;
    try {
      const r = await fetch(`/admin/playlists/api/${encodeURIComponent(id)}/delete`, {
        method: 'POST',
        headers: { 'X-CSRF-Token': '' },
        credentials: 'same-origin',
      });
      const j = await r.json().catch(() => ({}));
      if (j && j.ok) {
        location.reload();
      } else {
        alert('Verwijderen mislukt: ' + ((j && j.error) || 'onbekende fout'));
        btn.disabled = false;
      }
    } catch (err) {
      alert('Verwijderen mislukt: ' + err.message);
      btn.disabled = false;
    }
  });

  // ============================================================
  // 9. Public API
  // ============================================================
  /**
   * SPOELEN, in seconden over de hele band.
   *
   * Op de MSE-motor is dit precies wat een cassette doet: `audio.currentTime`
   * IS de tijdlijn van de hele keten, dus over een nummergrens heen spoelen is
   * gewoon doortellen. Geen trackwissel, geen nieuwe afspeelsessie.
   *
   * Op de blob-motor (iOS Safari, geen MSE) bestaat die doorlopende tijdlijn
   * niet: daar is elk nummer een eigen bron. Spoelen loopt daar dus tot de rand
   * van het huidige nummer en stapt dan naar de buur. Grover, maar het is
   * eerlijker dan doen alsof de band doorloopt terwijl hij dat niet doet.
   */
  function seekBy(seconden) {
    const d = Number(seconden) || 0;
    if (!d || !audio) return;
    if (far) { far.line.send('seekBy', d); return; }
    if (useMse() && chain.length) {
      const firstSeg = chain[0];
      const lastSeg = chain[chain.length - 1];
      const eind = lastSeg.end;
      const nu = audio.currentTime || 0;
      if (d < 0 && nu + d < 0 && firstSeg.qIndex > 0) {
        pendingSeek = Number.MAX_SAFE_INTEGER;
        loadTrack(firstSeg.qIndex - 1, !audio.paused);
        return;
      }
      if (d > 0 && nu + d >= eind - 0.2 && lastSeg.qIndex < queue.length - 1) {
        if (!chainFetching && ms && ms.readyState === 'open') ensureNextAppended();
        if ((nu >= eind - 0.35 || !ms || ms.readyState !== 'open') && !chainFetching) {
          loadTrack(lastSeg.qIndex + 1, !audio.paused);
          return;
        }
      }
      const doel = Math.max(0, Math.min(nu + d, Math.max(0, eind - 0.25)));
      try { audio.currentTime = doel; } catch (e) { /* buffer nog niet zover */ }
      maybeCrossBoundary();
      updatePositionState();
      return;
    }
    // Blob-motor: binnen het nummer blijven, en anders naar de buur.
    const duur = audio.duration || 0;
    const nu = audio.currentTime || 0;
    if (duur && nu + d >= duur) {
      // Vooruit voorbij het eind. In bandmodus stopt next() aan het eind van de
      // band; daarbuiten loopt hij door naar het volgende nummer.
      next();
      return;
    }
    if (nu + d < 0) {
      // TERUGSPOELEN VOORBIJ HET BEGIN moet in het vorige nummer landen aan het
      // EIND, niet aan het begin -- dat is wat terugspoelen doet. Zonder dit
      // sprong je bij elke druk naar de kop van het vorige nummer en kwam je
      // nooit ergens in het midden uit.
      if (!(tapeMode && currentIndex === 0)) pendingSeek = Number.MAX_SAFE_INTEGER;
      prev();
      return;
    }
    try { audio.currentTime = Math.max(0, nu + d); } catch (e) {}
    updatePositionState();
    emitUpdate();
  }

  /**
   * SPOELEN, met de knop ingedrukt.
   *
   * Stond eerst in assets/js/mod/tape.js, want daar zat de cassette. Nu de
   * speler zelf ook spoelknoppen krijgt zou dezelfde lus op twee plekken staan,
   * en dan lopen ze uit elkaar zodra iemand aan de versnelling draait. Hier is
   * de enige plek; de cassette op de pagina roept deze aan.
   */
  const WIND_START = 4;        // maal de normale snelheid bij het indrukken
  const WIND_MAX = 16;
  const WIND_VERSNELLING = 1.35;
  const WIND_STAP_MS = 120;
  let winder = null;

  function stopWind(silent) {
    if (far) { if (farWinding) { farWinding = false; far.line.send('stopWind'); } return; }
    if (winder) { clearInterval(winder.timer); winder = null; if (silent !== true) emitUpdate(); }
  }

  function startWind(richting) {
    if (far) { farWinding = true; far.line.send('startWind', richting); return; }
    stopWind();
    const r = richting < 0 ? -1 : 1;
    let snelheid = WIND_START;
    let vorige = null;
    let stil = 0;
    const timer = setInterval(() => {
      snelheid = Math.min(WIND_MAX, snelheid * WIND_VERSNELLING);
      lastWindStepAt = Date.now();
      seekBy(r * snelheid * (WIND_STAP_MS / 1000));
      emitUpdate();
      // AAN DE KOP EN DE STAART STOPPEN. De positie wordt afgeklemd, dus daar
      // gebeurt niets meer -- maar zonder deze controle blijft de knop malen en
      // draaien de spoelen door alsof er nog band is.
      const nu = tapeTijden().cur;
      if (vorige !== null && Math.abs(nu - vorige) < 0.05) {
        if (++stil >= 2) { stopWind(); return; }
      } else stil = 0;
      vorige = nu;
    }, WIND_STAP_MS);
    winder = { timer, richting: r };
    emitUpdate();
  }

  /**
   * Zet nummers in de wachtrij. Ze komen na het lopende nummer, achter wat je er
   * al eerder zelf in zette, en voor de rest van het album. Met `first` komen ze
   * vooraan, ook als je ze net al had toegevoegd. Een bandje onderbreek je niet: dan is het hierna aan de beurt.
   */
  function enqueue(tracks, opts) {
    const list = (Array.isArray(tracks) ? tracks : []).filter((t) => t && (t.url || t.embed));
    if (!list.length) return;
    if (far) { far.line.send('enqueue', list, opts); return; }
    if (idle || !queue.length || seeded) { setQueue(list, 0, opts); return; }
    const first = !!(opts && opts.first);
    const asTape = !!(opts && opts.asTape);
    const again = (t) => first && list.some((x) => (x.url || x.embed?.url || x.embed?.ref) === (t.url || t.embed?.url || t.embed?.ref));
    if (first) later = later.map((b) => ({ ...b, tracks: b.tracks.filter((t) => !again(t)) })).filter((b) => b.tracks.length);
    if (tapeMode || asTape) {
      const batch = { tracks: list, albumName: (opts && opts.albumName) || '', asTape };
      const beside = later[first ? 0 : later.length - 1];
      if (!asTape && beside && !beside.asTape) beside.tracks[first ? 'unshift' : 'push'](...list);
      else later[first ? 'unshift' : 'push'](batch);
      changeQueue(() => {});
      return;
    }
    changeQueue(() => {
      queue = queue.filter((t, i) => i <= currentIndex || !t.added || !again(t));
      let at = currentIndex + 1;
      if (!first) while (queue[at] && queue[at].added) at++;
      queue.splice(at, 0, ...list.map((t) => ({ ...t, added: true })));
    });
  }
  /** Een nummer uit de rij, of (vanaf queue.length) iets wat daarna zou komen. */
  function removeFromQueue(index) {
    const i = Number(index);
    if (!Number.isInteger(i) || i < 0 || i === currentIndex) return;
    if (far) { far.line.send('removeFromQueue', i); return; }
    if (i >= queue.length) changeQueue(() => { later.splice(i - queue.length, 1); });
    else if (!tapeMode) changeQueue(() => { queue.splice(i, 1); });
  }
  /** Verander de rij terwijl het lopende nummer gewoon doorspeelt. */
  function changeQueue(change) {
    const now = queue[currentIndex];
    change();
    currentIndex = Math.max(0, queue.indexOf(now));
    for (const s of chain) s.qIndex = queue.indexOf(s.t);
    const ahead = chain[chain.indexOf(currentSegment()) + 1];
    const last = currentIndex >= queue.length - 1;
    const expected = !last ? currentIndex + 1 : (later.length ? -1 : 0);
    if (!tapeMode && (ahead ? ahead.qIndex !== expected : chainFetching)) dropAhead();
    if (useMse()) {
      ensureNextAppended();
      if (last && later.length && chain.length) closeStream();   // next() laadt wat hierna komt
    } else if (!audio.paused) preloadNext();
    queueId = newQueueId();
    renderQueue();
    savePlayerState();
    emitUpdate();
  }

  function jumpTo(idx) {
    const i = Number(idx);
    if (!Number.isInteger(i) || i < 0 || i >= queue.length) return;
    if (elsewhere('jumpTo', i)) return;
    if (tapeMode && useMse() && chain.length) {
      const seg = chain.find((s) => s.qIndex === i);
      if (seg) {
        stopWind(true);
        try { audio.currentTime = seg.start; } catch (e) {}
        currentIndex = i;
        const t = queue[i];
        if (t) {
          updateTrackChrome(t, { fromBoundary: true });
          reportHubPlay(t);
        }
        if (audio.paused) play();
        updatePositionState();
        savePlayerState();
        emitUpdate();
        return;
      }
    }
    pendingSeek = 0;
    loadTrack(i, true);
  }

  function getState() {
    const dt = activeEmbed ? { cur: embedCur, dur: embedDur } : displayTimes();
    const em = currentEmbedMeta();
    return {
      queue: queue.slice(),
      currentIndex,
      isPlaying: livePlaying(),
      albumName,
      tapeMode,
      tapeRatio: tapeMode ? tapeRatio() : 0,
      tapeDur: totalTapeDuration(),
      windDir: windDir(),
      isEmbed: em.isEmbed,
      isVideo: em.isVideo,
      isVisualEmbed: em.isVisual,
      embedProvider: em.provider,
      cur: dt.cur,
      dur: dt.dur,
    };
  }

  window.pcmsAudioPlayer = {
    setQueue, play, pause, next, prev, close, openSheet, closeSheet, seekBy, seekToRatio, tapeTijden,
    startWind, stopWind, getState, syncStage: syncStagePosition, jumpTo, enqueue, removeFromQueue, listenHere,
    isTape: () => tapeMode,
    isWinding: () => !!windDir(),
    windDirection: windDir,
    isPlaying: () => livePlaying(),
    currentTrack: () => queue[currentIndex] || null,
  };

  // ============================================================
  // 10. Session persistence — player "survives" across page navigations
  // ============================================================
  // An <audio> element doesn't survive a full page load (and cross-context
  // navigation — e.g. to the headerless hub overview — is intentionally a
  // full-nav). We save the session and restore + resume it on the next page:
  // the player comes back with the same track at the same position. In Chrome
  // (high media engagement) it resumes immediately; if the browser blocks
  // autoplay it waits at that position (one tap = play).
  //
  // Twee plekken (shaer-fz0t): sessionStorage is van dit venster en speelt na
  // een herlaad vanzelf door. localStorage blijft als het laatste venster
  // dichtgaat: open je Klonkt weer, dan staat de speler stil op dezelfde
  // seconde. De nieuwste van de twee telt; na een dag is het voorbij.
  const PLAYER_STATE_KEY = 'pcms-player-state';
  const RESUME_FOR = 24 * 60 * 60 * 1000;
  let pendingSeek = 0;
  function savePlayerState() {
    // Alleen wie de luidspreker heeft weet hoe het ervoor staat.
    if (far || seeded || (link && !link.speaking())) return;
    try {
      // Gesloten is ook een stand: anders komt het nummer terug in een venster
      // dat nog een oudere sessie heeft.
      const state = JSON.stringify(!queue.length ? { savedAt: Date.now() } : {
        queue, currentIndex, albumName, tapeMode, queueId, later, hosting: hosting ? roomId : '',
        // In-TRACK position (the MSE timeline spans the whole chain; a restore
        // starts a fresh chain where this track begins at 0).
        time: activeEmbed ? embedCur : trackTijd().cur || 0,
        playing: !!audio.src && !audio.paused,
        savedAt: Date.now(),
      });
      sessionStorage.setItem(PLAYER_STATE_KEY, state);
      localStorage.setItem(PLAYER_STATE_KEY, state);
    } catch (e) {}
  }
  window.addEventListener('pagehide', savePlayerState);
  window.addEventListener('beforeunload', savePlayerState);
  audio.addEventListener('play',  savePlayerState);
  audio.addEventListener('pause', savePlayerState);
  audio.addEventListener('ended', savePlayerState);
  setInterval(() => { if (livePlaying()) savePlayerState(); }, 5000);
  // Apply the restored position once track metadata is available, and record
  // discovered track duration for Blob playback (iOS Safari has no MSE).
  audio.addEventListener('loadedmetadata', () => {
    if (queue[currentIndex] && !(Number(queue[currentIndex].duration) > 0) && isFinite(audio.duration) && audio.duration > 0) {
      queue[currentIndex].duration = audio.duration;
    }
    if (pendingSeek > 0 && isFinite(audio.duration) && audio.duration > 0) {
      try { audio.currentTime = Math.min(pendingSeek, audio.duration - 0.25); } catch (e) {}
      pendingSeek = 0;
    }
    emitUpdate();
  });
  function savedPlayerState() {
    const read = (store) => { try { return JSON.parse(store.getItem(PLAYER_STATE_KEY) || 'null'); } catch (e) { return null; } };
    const mine = read(sessionStorage);
    const last = read(localStorage);
    const s = mine && !((last?.savedAt || 0) > (mine.savedAt || 0)) ? mine : last;
    if (!s || !Array.isArray(s.queue) || !s.queue.length) return null;
    if (s !== mine && Date.now() - (s.savedAt || 0) > RESUME_FOR) return null;
    return { ...s, playing: !!s.playing && s === mine, hosting: s === mine ? s.hosting : '' };
  }
  function restorePlayerState() {
    const s = savedPlayerState();
    if (!s) return false;
    queue = s.queue;
    albumName = s.albumName || '';
    tapeMode = !!s.tapeMode;
    queueId = s.queueId || newQueueId();
    later = Array.isArray(s.later) ? s.later : [];
    zetKnopStanden();
    pendingSeek = s.time || 0;
    const idx = Math.max(0, Math.min(s.currentIndex || 0, queue.length - 1));
    // Embeds hervatten bij een harde paginalaad in meta-only stand (bij HTMX-navigatie blijft de stage zelf leven).
    const resume = !!s.playing && !(queue[idx] && queue[idx].embed);
    if (!link) { loadTrack(idx, resume, !resume); return true; }
    // Eerst vragen of er al een ander venster speelt: een gekopieerd tabblad
    // draagt deze sessie ook.
    loadTrack(idx, false, true);
    if (!ownWindow && (resume || s.hosting)) link.ask().then((there) => {
      // Dit venster was de kamer en laadde opnieuw: dat blijft zo, tenzij er
      // intussen ergens anders een is.
      if (s.hosting && !(there && there.own)) { roomId = s.hosting; hosting = 'first'; pickLine(); link.claim(); }
      if (resume && queue.length && !livePlaying()) play();
    });
    return true;
  }

  // ============================================================
  // 10b. Eén speler over alle vensters (player-windows.js)
  // ============================================================
  const others = {
    report() {
      // Speelt het in je kamer in een andere browser, dan zijn wij hier de
      // doorgever: de andere vensters van deze browser horen het van ons.
      if (far && far.line === roomLine) {
        const { line, at, ...state } = far;
        if (!state.own) return null;   // alleen voor het spelervenster zelf, zie hearRoom
        return { ...state, cur: farCur(far.cur, far.dur), bandCur: farCur(far.bandCur, far.bandDur) };
      }
      const empty = { qid: '', queue: [], index: 0, playing: false, own: true, cur: 0, dur: 0, room: hosting ? roomId : '' };
      if (idle && idle.line === roomLine) return { ...empty, place: idle.place, room: idle.room };
      if (seeded || !queue.length) return hosting ? empty : null;
      const track = activeEmbed ? { cur: embedCur, dur: embedDur } : trackTijd();
      const band = tapeMode ? tapeTijden() : track;
      return {
        qid: queueId, queue, index: currentIndex, album: albumName, tape: tapeMode, later,
        playing: livePlaying(), tap: root.classList.contains('audio-needs-tap'), own: !!hosting, room: hosting ? roomId : '',
        cur: track.cur || 0, dur: track.dur || 0,
        bandCur: band.cur || 0, bandDur: band.dur || 0, ratio: tapeMode ? tapeRatio() : 0, wind: windDir(),
      };
    },
    show: (state) => showFar(state, link),
    silence() {
      clearTimeout(heirTimer);
      heirTimer = 0;
      const at = activeEmbed ? embedCur : trackTijd().cur;
      stopWind(true);
      unload();
      pendingSeek = at || 0;
      root.classList.remove('audio-loading');
      emitUpdate();
    },
    // Het venster met de luidspreker is dicht, en wij waren aan de beurt. Even
    // wachten: misschien laadt het alleen een andere pagina en speelt het zo
    // zelf verder. Een kamer sluit je om te stoppen, en een video begint niet
    // vanzelf in een venster waar je hem niet koos.
    inherit() {
      const there = far || idle;
      if (!there) return;
      if (there.place) {   // de kamer is er nog; nu praten wij er zelf mee
        there.line = roomLine;
        waitForRoom(8000);
        return;
      }
      idle = null;
      if (!far) return;
      const goOn = far.playing && !far.own && farAge() < FAR_SILENT && !trackEmbed(queue[currentIndex]);
      const at = trackTijd().cur;
      far = null;
      isPlaying = false;
      root.classList.remove('is-playing');
      pendingSeek = at;
      if (goOn) {
        root.classList.add('audio-loading');
        heirTimer = setTimeout(() => { heirTimer = 0; root.classList.remove('audio-loading'); play(); }, 1000);
      }
      emitUpdate();
    },
    obey(what, args) {
      const can = { play, pause, next, prev, close, jumpTo, seekBy, seekToRatio, startWind, stopWind, setQueue, enqueue, removeFromQueue };
      if (Object.hasOwn(can, what)) can[what](...args);
    },
    // Het venster met de luidspreker praat namens deze browser met de kamer.
    turn(speaking) {
      if (!room) return;
      if (speaking) { room.up(); return; }
      room.close();
      clearTimeout(goneTimer);
      hosting = '';
      syncLeave();
    },
    told(message) { if (hosting && room) room.send(message); },
  };

  /** Toon wat er ergens anders speelt. `line` is waar de knoppen heen gaan. */
  function showFar(state, line) {
    if (!state || !state.queue.length) {
      idle = state && state.own ? { line, place: state.place, room: state.room } : null;
      // Daar is de speler gesloten. Toonden we hem, dan hier ook.
      if (far) { far = null; clearPlayer(); }
      syncLeave();
      return;
    }
    if (!far && (audio.src || activeEmbed)) others.silence();
    const other = !far || far.qid !== state.qid || far.index !== state.index || far.place !== state.place;
    const alone = !far;
    idle = null;
    far = { ...state, line };
    if (other) {
      queue = state.queue;
      queueId = state.qid;
      currentIndex = state.index;
      albumName = state.album;
      tapeMode = state.tape;
      later = state.later || [];
      pendingSeek = 0;
      zetKnopStanden();
      if (queue[currentIndex]) updateTrackChrome(queue[currentIndex], { far: true });
    }
    if (alone) root.classList.remove('audio-loading');
    syncLeave();
    isPlaying = far.playing;
    for (const el of [root, sheet]) el.classList.toggle('audio-needs-tap', !!far.tap);
    root.classList.toggle('is-playing', far.playing);
    emitUpdate();
  }

  // ── De kamer ──
  let goneTimer = 0;
  let lineLost = false;
  const ROOM_KEY = 'klonkt-room';      // na een herlaad is het spelervenster dezelfde kamer
  let heard = [];                      // wie wacht op antwoord van je Klonkt
  const roomSaid = () => heard.splice(0).forEach((done) => done());

  function hearRoom(m) {
    if (m.t === 'room') {
      clearTimeout(goneTimer);
      goneTimer = 0;
      const id = room === visitLine ? '' : m.id;
      if (m.you) {
        hosting = 'first';
        try { sessionStorage.setItem(ROOM_KEY, roomId); } catch (e) {}
        link.changed(true);
        roomSaid();
        syncLeave();
        return;
      }
      if (id) roomId = id;             // verhuist hij hierheen, dan blijft het dezelfde kamer
      if (hosting && (!m.id || hosting === 'move')) { room.send({ t: 'host', id: roomId, move: hosting === 'move' }); return; }
      if (m.id) {
        hosting = '';
        if (!far && (audio.src || activeEmbed)) others.silence();   // de kamer wint
        if (!far && !idle) { idle = { line: roomLine, place: m.name, room: id }; link.changed(true); }
      } else if (far || idle) waitForRoom(lineLost ? 8000 : 2000);   // je Klonkt startte opnieuw, of de kamer is dicht
      lineLost = false;
      room.send({ t: 'hello' });
      if (!m.id) setTimeout(roomSaid, 300);   // misschien speelt er een andere browser
      syncLeave();
    } else if (m.t === 'hello') {
      if (far || idle) return;
      const s = others.report();
      if (hosting) link.changed(true);
      else if (s && s.playing) room.send({ t: 'state', s });
    } else if (m.t === 'do') {
      if (hosting) others.obey(m.what, Array.isArray(m.args) ? m.args : []);
    } else if (m.t === 'from') {
      if (hosting) playFrom(m);
    } else if (m.t === 'state' || m.t === 'place') {
      // Een andere browser speelt maar is geen kamer: dat is alleen iets voor een
      // spelervenster dat nog moet beginnen, dat kan het overnemen.
      if (hosting || !m.s || (!m.s.own && !ownWindow)) return;
      if (m.t === 'place' && (!far || far.qid !== m.s.qid)) { room.send({ t: 'hello' }); return; }
      const known = m.t === 'place' ? far : {};
      showFar({ ...known, ...m.s, place: m.name, at: Date.now() }, roomLine);
      roomSaid();
    }
  }
  /** De kamer antwoordt niet. Komt hij niet terug, dan is dit weer een gewone speler. */
  function waitForRoom(ms) {
    if (goneTimer) return;
    goneTimer = setTimeout(() => {
      goneTimer = 0;
      idle = null;
      if (far && far.line === roomLine) {
        pendingSeek = trackTijd().cur;
        far = null;
        isPlaying = false;
        root.classList.remove('is-playing', 'audio-needs-tap');
        sheet.classList.remove('audio-needs-tap');
        const t = queue[currentIndex];
        if (t && (t.url || t.embed)) updateTrackChrome(t, { far: true });
        else clearPlayer();            // van een speler elders, dus hier niet te spelen
      }
      syncLeave();
      emitUpdate();
      link.changed(true);
    }, ms);
  }
  function leaveRoom() {
    if (!hosting) return;
    hosting = '';
    if (room) room.send({ t: 'leave' });
    syncLeave();
  }

  /** Op de Klonkt van de kamer: een andere site vroeg om iets van haar te spelen. */
  async function playFrom(m) {
    const { visit: who, via, add, first, ...wanted } = m;
    const r = await fetch((document.body.dataset.siteBase || '') + '/player/from', {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ...wanted, add }),
    }).catch(() => null);
    const got = r ? await r.json().catch(() => null) : null;
    if (!r?.ok || !got) { room?.send({ t: 'answer', visit: who, why: got?.why || 'nothing' }); return; }
    if (!hosting) return;
    const tracks = got.tracks.map((t) => ({ ...t, via }));   // alleen hiervan hoort die site de titel
    if (add) enqueue(tracks, { albumName: got.albumName, asTape: got.asTape, first });
    else setQueue(tracks, got.index, got);
  }

  /**
   * Op bezoek: een knop voor de speler thuis. Die kan niet bij wat hier op de pagina
   * staat, dus muziek gaat als het adres van de post; thuis wordt die opgehaald.
   */
  async function askHome(what, args) {
    if (what !== 'setQueue' && what !== 'enqueue') { room.send({ t: 'do', what, args }); return; }
    const add = what === 'enqueue';
    const tracks = args[0];
    const opts = (add ? args[1] : args[2]) || {};
    const index = add ? 0 : Math.max(0, Math.min(Number(args[1]) || 0, tracks.length - 1));
    const t = tracks[index];
    const line = room;
    visit.asked(tracks, index, opts, add);
    const page = t.postUrl && t.postUrl !== '/' ? new URL(t.postUrl, location.href).href : '';
    const uris = [page, await trackPost(t, tracks[index ? 0 : tracks.length - 1])].filter((u, i, all) => u && all.indexOf(u) === i);
    const title = (x) => clipText(x.title || '', 80);
    if (!uris.length || !line.send({ t: 'from', uris, title: title(t), titles: tracks.slice(0, 100).map(title), index, at: Number(opts.at) || 0, add, first: !!opts.first })) visit.refuse('nothing');
  }

  /** Welke lijn? Naar huis als je op bezoek bent, anders die van wie hier is ingelogd. */
  function pickLine() {
    const next = visitLine && visit.home() && !hosting ? visitLine : ownLine;
    if (next === room && !(next && next === visitLine && visit.fresh())) return;
    if (room) room.close();
    room = next;
    if ((far || idle)?.line === roomLine) waitForRoom(next ? 8000 : 0);
    if (room && link.speaking()) room.up();
    syncLeave();
  }

  const down = () => { lineLost = true; if ((far || idle)?.line === roomLine) waitForRoom(8000); };
  if (window.pcmsPlayerRoom && document.body.hasAttribute('data-user')) ownLine = window.pcmsPlayerRoom.line({ hear: hearRoom, down });
  if (visit) {
    visitLine = visit.line({ hear: hearRoom, down, gone: pickLine });
    visit.watch(() => { if (link) pickLine(); });
    visit.lend(() => !!link && !!ownLine && room === ownLine && !!(hosting || (far && far.own) || idle));
  }
  room = visit && visit.home() ? visitLine : ownLine;
  link = window.pcmsPlayerWindows ? window.pcmsPlayerWindows.join(others) : null;
  if (!link) room = null;

  /**
   * 'Hier luisteren': dit venster wordt de kamer. Speelt het nu ergens anders,
   * dan verhuist het hierheen, op dezelfde seconde.
   */
  async function listenHere(given, playing) {
    // De klik telt alleen nu. Safari onthoudt hem per audio-element.
    if (!audio.getAttribute('src')) audio.load();
    if (visiting()) {
      await leaveHome(given);
      given = null;
      if (!ownWindow) return;
    }
    const goOn = !!given || (far ? far.playing : !!playing || livePlaying());
    const away = !!(far || idle)?.place;
    roomId = (far || idle)?.room || roomId || newQueueId();
    hosting = 'move';
    if (link) link.claim();
    const answered = room ? new Promise((done) => { heard.push(done); setTimeout(done, 2000); room.up(); }) : null;
    if (room) room.send({ t: 'host', id: roomId, move: true });
    // In een andere browser moet het eerst stil zijn, anders klinkt het dubbel.
    if (away) await answered;
    if (far) { pendingSeek = trackTijd().cur; far = null; }
    idle = null;
    if (given) setQueue(given.tracks, given.index, given);
    else if (goOn && queue.length) play();
    else emitUpdate();
    if (queue[currentIndex]) updateTrackChrome(queue[currentIndex], { far: true });
    if (link) link.changed(true);
    syncLeave();
  }

  /** Op bezoek en toch hier luisteren: de speler thuis stopt, en deze staat weer op zichzelf. */
  async function leaveHome(given) {
    const t = queue[currentIndex];
    const at = far ? trackTijd().cur : 0;
    const was = far;
    if (was) was.line.send('pause');
    for (let i = 0; i < 30 && far && far.playing; i++) await new Promise((done) => { setTimeout(done, 50); });
    visit.forget();
    far = null;
    idle = null;
    pickLine();
    if (given) setQueue(given.tracks, given.index, given);
    else if (was && t && t.url) setQueue([t], 0, { at });
    else clearPlayer();
    syncLeave();
  }

  // ============================================================
  // 10c. Weg van deze pagina: een eigen venster, of je eigen Klonkt
  // ============================================================
  const LEAVE_TEXT = {
    nl: { out: 'Open in een eigen venster', home: 'Verder op {server}', ask: 'Verder op je eigen server', hint: 'jouwnaam@jouw.server',
      here: 'Hier luisteren', place: 'klinkt in {place}', site: 'klinkt op {place}', window: 'klinkt in een ander venster', start: 'Klik één keer, dan mag deze speler geluid maken. Daarna start je de muziek vanuit elk venster waar je bent ingelogd.', remove: 'Uit de wachtrij' },
    de: { out: 'In eigenem Fenster öffnen', home: 'Weiter auf {server}', ask: 'Weiter auf dem eigenen Server', hint: 'deinname@dein.server',
      here: 'Hier hören', place: 'läuft in {place}', site: 'läuft auf {place}', window: 'läuft in einem anderen Fenster', start: 'Klicke einmal, dann darf dieser Player Ton machen. Danach startest du Musik aus jedem Fenster, in dem du angemeldet bist.', remove: 'Aus der Warteschlange' },
    en: { out: 'Open in its own window', home: 'Continue on {server}', ask: 'Continue on your own server', hint: 'yourname@your.server',
      here: 'Listen here', place: 'playing in {place}', site: 'playing on {place}', window: 'playing in another window', start: 'Click once to let this player make sound. After that you can start music from any window where you are signed in.', remove: 'Remove from queue' },
  };
  const leaveText = LEAVE_TEXT[(document.documentElement.lang || 'en').toLowerCase().slice(0, 2)] || LEAVE_TEXT.en;
  const WINDOW_SHAPE = 'popup,width=400,height=720';
  const homeForm = $('audio-home-form');
  const homeServer = () => { try { return localStorage.getItem('pcmsFediServer') || ''; } catch (e) { return ''; } };

  /** De post waar een nummer in staat, als adres dat een andere server kan
   *  ophalen. Van een nummer dat op de voorpagina is gestart weet de server het. */
  async function trackPost(t, also) {
    const found = t.id
      ? await fetch('/audio/track/' + encodeURIComponent(t.id) + '/post' + (also && also.id && also !== t ? '?also=' + encodeURIComponent(also.id) : '')).then((x) => (x.ok ? x.json() : null)).catch(() => null)
      : null;
    const page = found?.url || t.postUrl;
    return page && page !== '/' ? new URL(page, location.href).href : '';
  }

  // /authorize_interaction is het adres waarop elke fediverse-server een post
  // van elders opent. Een Klonkt ziet play= en speelt verder; een andere
  // server toont gewoon de post.
  async function continueAt(server) {
    const t = queue[currentIndex];
    const at = Math.floor(trackTijd().cur || 0);
    // Het venster openen zolang de klik nog telt, het adres volgt.
    const touch = window.matchMedia('(pointer: coarse)').matches;
    const target = ownWindow ? window : window.open('', touch ? '_blank' : 'klonkt-player', touch ? '' : WINDOW_SHAPE);
    const uri = target && await trackPost(t);
    if (!uri) { if (target && !ownWindow) target.close(); return; }
    pause();
    const q = new URLSearchParams({ uri, play: currentIndex, title: t.title || '', at });
    target.location.href = `https://${server}/authorize_interaction?${q}`;
  }

  let ready = false;                   // een spelervenster weet waar het aan toe is
  const sheetPlace = $('audio-sheet-place');
  function syncLeave() {
    const there = far || idle;
    const t = queue[currentIndex];
    const onDesktop = window.matchMedia('(hover: hover) and (pointer: fine)').matches;
    const server = homeServer();
    const guest = !!there && visiting();
    // Beheer je deze Klonkt, dan ben je al thuis.
    const mayGoHome = !!(t && (t.id || t.postUrl)) && !document.body.hasAttribute('data-manages');
    const homeText = server ? leaveText.home.replace('{server}', server) : leaveText.ask;
    for (const where of [root, sheet]) {
      const out = where.querySelector('[data-player-out]');
      out.hidden = !link || !onDesktop || ownWindow || !!hosting || !!(there && there.own && !there.place) || guest;
      label(out, leaveText.out);
      const home = where.querySelector('[data-player-home]');
      home.hidden = !mayGoHome || (where === root && !server) || guest;
      label(home, homeText);
      // Klinkt het niet hier, dan kan het hierheen. Een spelervenster biedt dat
      // ook aan als het nog nooit is aangeklikt.
      const here = where.querySelector('[data-player-here]');
      here.hidden = !(there && there.place) && !(ownWindow && !hosting && ready);
      label(here, leaveText.here);
    }
    const where = there && there.place ? leaveText[guest ? 'site' : 'place'].replace('{place}', there.place) : (ownWindow && there ? leaveText.window : '');
    sheetPlace.textContent = where || (ownWindow && !hosting && ready ? leaveText.start : '');
    sheetPlace.hidden = !sheetPlace.textContent;
    // Een spelervenster dat nog niet mag klinken: alleen de knop.
    sheet.classList.toggle('is-waiting', ownWindow && !hosting && !(there && there.own));
    if (t) artistEl.textContent = [clipText(tapeMode ? (t.title || '') : (t.artist || ''), 64), where].filter(Boolean).join(' · ');
  }
  function label(button, text) {
    const span = button.querySelector('span');
    if (span) span.textContent = text;
    else { button.title = text; button.setAttribute('aria-label', text); }
  }
  for (const where of [root, sheet]) {
    where.querySelector('[data-player-out]').addEventListener('click', () => {
      window.open((document.body.dataset.siteBase || '') + '/player', 'klonkt-player', WINDOW_SHAPE);
    });
    where.querySelector('[data-player-here]').addEventListener('click', () => {
      const given = waiting;
      waiting = null;
      listenHere(given && given.queue, given && given.playing);
    });
    where.querySelector('[data-player-home]').addEventListener('click', () => {
      const server = homeServer();
      if (server && where === root) { continueAt(server); return; }
      homeForm.hidden = !homeForm.hidden;
      const field = $('audio-home-server');
      field.placeholder = leaveText.hint;
      field.value = server;
      if (!homeForm.hidden) field.focus();
    });
  }
  homeForm.addEventListener('submit', (e) => {
    e.preventDefault();
    const server = $('audio-home-server').value.trim().replace(/^@?[^@\s]*@/, '').replace(/^https?:\/\//i, '').replace(/\/.*$/, '').trim();
    if (!/^[^\s/?#@]+$/.test(server)) return;
    try { localStorage.setItem('pcmsFediServer', server); } catch (e2) {}
    homeForm.hidden = true;
    continueAt(server);
  });

  /** Mag hier geluid klinken zonder klik? De browser zegt het alleen door het te
   *  proberen: een twintigste seconde stilte. */
  async function maySound() {
    const bytes = new Uint8Array(44 + 800);
    const view = new DataView(bytes.buffer);
    [...'RIFF'].forEach((c, i) => { bytes[i] = c.charCodeAt(0); });
    view.setUint32(4, 836, true);
    [...'WAVEfmt '].forEach((c, i) => { bytes[8 + i] = c.charCodeAt(0); });
    view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
    view.setUint32(24, 8000, true); view.setUint32(28, 16000, true); view.setUint16(32, 2, true); view.setUint16(34, 16, true);
    [...'data'].forEach((c, i) => { bytes[36 + i] = c.charCodeAt(0); });
    view.setUint32(40, 800, true);
    const url = URL.createObjectURL(new Blob([bytes], { type: 'audio/wav' }));
    try { await new Audio(url).play(); return true; } catch (e) { return false; } finally { setTimeout(() => URL.revokeObjectURL(url), 1000); }
  }

  let waiting = null;                  // wat er begint zodra je op 'Hier luisteren' klikt

  /**
   * Het spelervenster gaat open. Is er al een kamer, in dit of een ander
   * venster, dan is dit een afstandsbediening: wie het eerst opende wint. Zo
   * niet, dan wordt dit de kamer en neemt het over wat er speelt, of wat een
   * andere Klonkt of de Hub meegaf (#player-handover, zie routes/posts.js).
   */
  async function startOwnWindow() {
    openSheet();
    const given = JSON.parse(document.getElementById('player-handover')?.textContent || 'null');
    // Eenmalig: na een herlaad gaat het verder waar je was, niet opnieuw.
    if (given) try { history.replaceState(null, '', location.pathname); } catch (e) {}
    try { roomId = sessionStorage.getItem(ROOM_KEY) || ''; } catch (e) {}
    const saved = savedPlayerState();
    if (!given) restorePlayerState();
    if (link) {
      const there = await link.ask();
      if (!there || !(there.own || there.playing)) {
        // In deze browser speelt niets, dus dit venster gaat zelf aan de lijn.
        if (far) { pendingSeek = trackTijd().cur; far = null; }
        const answered = room ? new Promise((done) => { heard.push(done); setTimeout(done, 1500); }) : null;
        link.claim();
        await answered;
      }
    }
    if ((far && far.own) || idle) {
      if (given) (far || idle).line.send('setQueue', given.tracks, given.index, given);
    } else {
      const playing = !far && !!(saved && saved.playing);
      if (await maySound()) { ready = true; await listenHere(given, playing); return; }
      waiting = { queue: given, playing };
    }
    ready = true;
    syncLeave();
  }

  // ============================================================
  // 11. Site-level pre-seed (window.PCMS_SITE_TRACKS)
  // ============================================================
  // An active session (restore) wins over the page seed, so music that is
  // already playing continues instead of being replaced by the new page's tracks.
  if (ownWindow) startOwnWindow();
  else if (!restorePlayerState()) {
    if (Array.isArray(window.PCMS_SITE_TRACKS) && window.PCMS_SITE_TRACKS.length) {
      queue = window.PCMS_SITE_TRACKS.map(t => ({
        id:     t.id || null,
        url:    t.media_url || t.url,
        title:  t.title  || 'Untitled',
        artist: t.artist || '',
        cover:  t.cover_url || t.cover || '',
      }));
      queueId = newQueueId();
      seeded = true;
      // Only prime the queue — the player bar appears only on the first audio click
      // (.post-audio-track or the mini-player play button calls setQueue/loadTrack,
      // which shows the bar). No more pre-seed bar on page load.
      currentIndex = 0;
    }
  }
})();
