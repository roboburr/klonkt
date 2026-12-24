/**
 * De kamer: je speler in een andere browser, en deze als afstandsbediening
 * (shaer-z8fl.1). Alleen voor wie is ingelogd, en via je eigen Klonkt: twee
 * browsers kunnen elkaar zelf niet vinden.
 *
 * Een browser stuurt één venster: dat met de luidspreker (player-windows.js).
 * De andere vensters horen het van hem. Dit bestand is alleen de lijn; wat de
 * berichten betekenen staat in audio-player.js en services/PlayerRooms.js.
 */
(function () {
  if (window.pcmsPlayerRoom) return;

  /** Hoe dit venster heet voor je andere browsers: "Firefox (Mac)". */
  function whereAmI(ua, touch) {
    const browser = /Edg\//.test(ua) ? 'Edge' : /OPR\//.test(ua) ? 'Opera' : /Firefox|FxiOS/.test(ua) ? 'Firefox'
      : /Chrome|CriOS/.test(ua) ? 'Chrome' : /Safari/.test(ua) ? 'Safari' : 'Browser';
    const device = /iPhone/.test(ua) ? 'iPhone' : /iPad/.test(ua) || (/Macintosh/.test(ua) && touch > 1) ? 'iPad'
      : /Android/.test(ua) ? 'Android' : /Mac/.test(ua) ? 'Mac' : /Windows/.test(ua) ? 'Windows' : /Linux|X11/.test(ua) ? 'Linux' : '';
    return device ? `${browser} (${device})` : browser;
  }

  /**
   * hear(bericht)  een bericht van je Klonkt
   * down()         de lijn is weg; hij probeert het zelf opnieuw
   */
  function line({ hear, down }) {
    let ws = null;
    let wanted = false;
    let tries = 0;
    let timer = 0;

    function connect() {
      clearTimeout(timer);
      if (!wanted || ws) return;
      const name = whereAmI(navigator.userAgent, navigator.maxTouchPoints);
      const mine = ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/player?name=${encodeURIComponent(name)}`);
      mine.onmessage = (e) => {
        if (mine !== ws) return;
        tries = 0;
        let m = null;
        try { m = JSON.parse(e.data); } catch { return; }
        hear(m);
      };
      mine.onclose = (e) => {
        if (mine !== ws) return;
        ws = null;
        down();
        // 1008: uitgelogd. Dan heeft opnieuw proberen geen zin.
        if (wanted && e.code !== 1008) timer = setTimeout(connect, Math.min(30, 2 ** tries++) * 1000);
      };
    }
    const now = () => { if (wanted && !ws && !document.hidden) { tries = 0; connect(); } };
    window.addEventListener('online', now);
    document.addEventListener('visibilitychange', now);

    return {
      up() { wanted = true; connect(); },
      close() {
        wanted = false;
        clearTimeout(timer);
        const old = ws;
        ws = null;
        if (old) old.close(1000);
      },
      /** Geeft terug of het bericht op weg is. */
      send(message) {
        if (!ws || ws.readyState !== 1) return false;
        ws.send(JSON.stringify(message));
        return true;
      },
    };
  }

  window.pcmsPlayerRoom = { line, whereAmI };
})();
