/**
 * Eén speler over alle vensters van deze Klonkt (shaer-fz0t).
 *
 * Precies één venster heeft de luidspreker: het venster dat het slot
 * 'klonkt-speaker' vasthoudt. De browser bewaakt dat slot, dus er is geen
 * hub, service worker of server bij nodig, en een venster dat dichtgaat of
 * vastloopt raakt het vanzelf kwijt.
 *
 *  - Wie iets start pakt het slot af (claim). Het vorige venster zwijgt.
 *  - De luidspreker vertelt de andere vensters wat er speelt; die tonen
 *    dezelfde speler en sturen hun knoppen naar hem toe.
 *  - Gaat de luidspreker dicht, dan krijgt het venster dat het langst wacht
 *    het slot, en speelt daar verder.
 *
 * Alleen binnen één website: opslag, sloten en kanalen zijn per adres
 * gescheiden. Van de ene Klonkt naar de andere gaat het met een link, zie
 * /authorize_interaction?play= in routes/posts.js.
 *
 * Dit bestand kent alleen de afspraken tussen vensters. Wat een speler doet
 * staat in audio-player.js, die zich hier aanmeldt met:
 *   report()          wat er speelt, of null als er niets te melden is
 *   show(staat|null)  toon wat een ander venster speelt
 *   silence()         een ander venster heeft de luidspreker: stil
 *   inherit()         jij hebt de luidspreker, er is geen ander venster (meer)
 *   obey(wat, args)   een knop uit een ander venster
 *   turn(ja|nee)      dit venster heeft de luidspreker, of is hem kwijt
 *   told(bericht)     dit is zojuist aan de andere vensters verteld
 */
(function () {
  if (window.pcmsPlayerWindows) return;
  const LOCK = 'klonkt-speaker';
  const BUS = 'klonkt-player';

  function join(player) {
    // Zonder https zijn er geen sloten. Dan is elk venster een eigen speler,
    // zoals het altijd was.
    if (!navigator.locks || typeof BroadcastChannel !== 'function') return null;

    let bus = null;
    let speaking = null;        // het slot dat dit venster vasthoudt
    let claiming = false;       // en dit wordt net afgepakt
    let queueing = null;        // AbortController: in de rij voor het slot
    let far = null;             // wat het venster met de luidspreker speelt
    let asking = [];
    let sentKey = '';
    let sentAt = 0;
    let sentCur = 0;

    const say = (message) => { if (bus) bus.postMessage(message); };
    const tell = (message) => { say(message); player.told(message); };

    function lost(held) {
      if (speaking !== held) return;
      speaking = null;
      player.turn(false);
      player.silence();
      standInLine();
      say({ t: 'hello' });
    }

    /** Het slot is van ons, tot we het loslaten of iemand het afpakt. */
    function hold(held) {
      speaking = held;
      claiming = false;
      player.turn(true);
      return new Promise((done) => { held.release = done; });
    }
    const answer = () => asking.splice(0).forEach((done) => done(far));

    function standInLine() {
      if (queueing || !bus) return;
      queueing = new AbortController();
      const held = {};
      navigator.locks.request(LOCK, { signal: queueing.signal }, () => {
        queueing = null;
        if (claiming) return new Promise(() => {});   // we pakken het zelf al af
        const open = hold(held);
        far = null;
        player.inherit();
        changed(true);
        answer();
        return open;
      }).catch(() => lost(held));
    }

    function claim() {
      if (speaking || claiming || !bus) return;
      claiming = true;
      far = null;
      const held = {};
      navigator.locks.request(LOCK, { steal: true }, () => {
        const open = hold(held);
        changed(true);
        return open;
      }).catch(() => lost(held));
    }

    /** Vertel de anderen wat er speelt: meteen bij een verandering, anders
     *  hooguit een keer per seconde waar we zijn. */
    function changed(always) {
      if (!speaking) return;
      const s = player.report();
      const now = Date.now();
      const key = s ? [s.qid, s.index, s.playing, s.tap, s.wind, s.own, s.place].join('|') : '';
      const jumped = !!s && Math.abs(s.cur - sentCur - (s.playing ? (now - sentAt) / 1000 : 0)) > 1.5;
      if (always || key !== sentKey) {
        tell({ t: 'state', s });
      } else if (s && (jumped || (s.playing && now - sentAt > 900))) {
        const { queue, later, ...place } = s;
        tell({ t: 'place', s: place });
      } else return;
      sentKey = key;
      sentAt = now;
      sentCur = s ? s.cur : 0;
    }

    function hear({ data: m }) {
      if (!m) return;
      if (m.t === 'hello') { changed(true); return; }
      if (m.t === 'do') { if (speaking) player.obey(m.what, m.args || []); return; }
      if (speaking || claiming) return;       // een laatste woord van wie net het slot kwijt is
      if (m.t === 'place') {
        if (!far || far.qid !== m.s.qid) { say({ t: 'hello' }); return; }
        far = { ...far, ...m.s, at: Date.now() };
      } else if (m.t === 'state') {
        far = m.s ? { ...m.s, at: Date.now() } : null;
      } else return;
      player.show(far);
      answer();
    }

    /** Speelt er al een ander venster? Geeft diens staat, of null. */
    function ask() {
      if (speaking || !bus) return Promise.resolve(null);
      return new Promise((done) => {
        asking.push(done);
        say({ t: 'hello' });
        setTimeout(() => done(far), 250);
      });
    }

    function enter() {
      if (bus) return;
      bus = new BroadcastChannel(BUS);
      bus.onmessage = hear;
      standInLine();
      say({ t: 'hello' });
    }
    // Weg: loslaten, ook omdat de browser een venster met een slot niet
    // bewaart voor de terugknop. Een laatste bericht heeft geen zin, dat kan
    // na het slot aankomen; de ander weet tot op de seconde waar we waren.
    function leave() {
      if (!bus) return;
      if (queueing) { queueing.abort(); queueing = null; }
      if (speaking) { speaking.release(); player.turn(false); }
      speaking = null;
      claiming = false;
      bus.close();
      bus = null;
      far = null;
    }
    window.addEventListener('pagehide', leave);
    window.addEventListener('pageshow', (e) => { if (e.persisted) enter(); });

    enter();
    return {
      claim, ask,
      changed: (always) => changed(!!always),
      send: (what, ...args) => say({ t: 'do', what, args }),
      speaking: () => !!speaking || claiming,
    };
  }

  window.pcmsPlayerWindows = { join };
})();
