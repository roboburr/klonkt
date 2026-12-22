/**
 * Express 4 en async routes (shaer-oeru, uit de Rust-port: shaer-hu66).
 *
 * Gooit een async route, dan wordt zijn Promise verworpen -- en Express 4 kijkt
 * daar niet naar. Het verzoek bleef dan open tot de time-out van de bezoeker:
 * geen foutpagina, wel een bezette verbinding, en elk zo'n verzoek kost niets
 * om te sturen. Express 5 doet dit zelf; tot die overstap geeft dit omhulsel
 * een verworpen Promise door aan next(), zodat de gewone foutpagina komt.
 *
 * Het haakt in op Layer, de plek waar Express elke afhandelaar bewaart. Daarom
 * moet dit bestand geladen zijn VOOR de eerste route bestaat: server.js
 * importeert het direct na express.
 */
import Layer from 'express/lib/router/layer.js';

const HANDLE = Symbol('klonkt.handle');

if (!Object.getOwnPropertyDescriptor(Layer.prototype, 'handle')) {
  Object.defineProperty(Layer.prototype, 'handle', {
    configurable: true,
    enumerable: true,
    get() { return this[HANDLE]; },
    set(fn) {
      // Een foutafhandelaar (vier parameters) blijft wat hij is: Express kiest op
      // het aantal parameters, en een omhulsel met drie zou hem onzichtbaar maken.
      if (typeof fn !== 'function' || fn.length > 3) { this[HANDLE] = fn; return; }
      this[HANDLE] = function asyncSafe(req, res, next) {
        const out = fn.apply(this, arguments);
        if (out && typeof out.then === 'function') {
          out.then(undefined, (err) => next(err || new Error('async route verworpen zonder fout')));
        }
        return out;
      };
    },
  });
}
