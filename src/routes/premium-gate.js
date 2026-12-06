/**
 * De deur van een premium-functie die nog dicht zit (shaer-b8xs).
 *
 * Vijf routes stuurden hier elk hun eigen kale tekst-403: geen kop, geen
 * menu, geen weg terug, en bij statistieken en betaalde posts in het
 * Nederlands ongeacht de taal. Eén pagina voor allemaal, in de taal van de
 * bezoeker, met de knop naar de instelling die hem opent. De 403 blijft:
 * het IS een geweigerde toegang, alleen nu een die uitlegt waarom.
 */
import { renderPage } from '../middleware/render.js';
import { t, resolveLang } from '../services/i18n.js';
import { getSetting } from '../services/SettingsService.js';

export function renderPremiumGate(req, res, featureKey) {
  let lang;
  try { lang = resolveLang(req, { defaultLang: getSetting('default_lang') }); } catch { lang = resolveLang(req); }
  const featureName = t(lang, featureKey);
  res.status(403);
  return renderPage(req, res, 'pages/premium-gate', { pageTitle: featureName, bodyClass: 'on-special', featureName });
}
