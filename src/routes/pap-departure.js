/**
 * Je account opheffen en je gegevens meenemen (shaer-5k8g).
 *
 *   GET  /account/delete          de pagina; ook waar een app heen wijst
 *   POST /account/delete          drie verklaringen en het wachtwoord: dicht
 *   POST /account/delete/ask      een kind vraagt het aan zijn guardians
 *   POST /account/delete/cancel   bedacht
 *   POST /account/delete/move     alsnog verhuizen
 *   POST /account/delete/now      niet wachten
 *   GET  /account/download/posts  berichten en media
 *   GET  /account/download/data   de rest
 */
import express from 'express';
import bcrypt from 'bcryptjs';
import db from '../config/database.js';
import { mailerConfigured } from '../config/mailer.js';
import { requireAuth } from '../middleware/auth.js';
import { accountDeletionLimiter } from '../middleware/rate-limit.js';
import { renderPage } from '../middleware/render.js';
import AP from '../services/ActivityPubService.js';
import * as Guardianship from '../services/guardianship/index.js';
import { resolveLang, t } from '../services/i18n.js';
import { getSetting } from '../services/SettingsService.js';
import { sendMemberDownload } from '../services/MemberDownload.js';
import {
  CLOSING_DAYS, DELETE_GATE, cancelDeletion, closingOf, deleteAccount, deletionBlocked, mailClosing, requestDeletion, wardsOf,
} from '../services/PapDeparture.js';
import { moveMessage } from './pap-actor.js';

const router = express.Router();

const baseUrl = () => (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
const langOf = (req) => resolveLang(req, {
  userLang: db.prepare('SELECT lang FROM users WHERE id = ?').get(req.session.user?.id)?.lang, defaultLang: getSetting('default_lang'),
});
// In de taal van de pagina: dit is de datum waarop iemands spullen weg gaan.
const longDate = (iso, lang) => new Date(iso).toLocaleDateString(lang === 'en' ? 'en-GB' : lang,
  { dateStyle: 'long', timeZone: getSetting('timezone') || undefined });

router.use(['/delete', '/download'], requireAuth, (req, res, next) => {
  const site = db.prepare('SELECT * FROM sites WHERE owner_id = ? ORDER BY created_at LIMIT 1').get(req.session.user.id);
  if (!site) return res.sendStatus(404);
  res.locals.ownSite = site;
  next();
});

function show(req, res, { error = null, notice = null } = {}) {
  const { id } = req.session.user;
  const site = res.locals.ownSite;
  const closing = closingOf(id);
  return renderPage(req, res, 'pages/pap-delete', {
    pageTitleKey: 'del.title', bodyClass: 'on-special', privatePage: true, error, notice,
    closing: closing && { ...closing, date: longDate(closing.deleteAt, langOf(req)) },
    handle: `@${site.slug}@${new URL(baseUrl()).host}`,
    host: new URL(baseUrl()).host,
    days: CLOSING_DAYS,
    blocked: closing ? null : deletionBlocked(id),
    asked: req.query.asked === '1',
    wards: wardsOf(id),
    mayMove: db.prepare('SELECT pap_status FROM users WHERE id = ?').get(id)?.pap_status === 'approved',
    movedTo: site.moved_to || null,
    email: mailerConfigured() ? db.prepare('SELECT email FROM users WHERE id = ?').get(id)?.email : null,
  });
}

router.get('/delete', (req, res) => {
  // Een app stuurt mee om welk account het gaat. In de browser kan een ander
  // ingelogd zijn, en dan zou die hier per ongeluk zijn eigen account opheffen.
  const { account } = req.query;
  if (typeof account === 'string' && account !== AP.actorId(baseUrl(), res.locals.ownSite.slug)) {
    return res.redirect('/auth/login?switch=1&next=' + encodeURIComponent(req.originalUrl));
  }
  return show(req, res);
});

const limiter = accountDeletionLimiter((req, res) => show(req, res.status(429), { error: t(langOf(req), 'del.err_too_many') }));

router.post('/delete', limiter, (req, res) => {
  const { id } = req.session.user;
  const lang = langOf(req);
  const fail = (status, key) => show(req, res.status(status), { error: t(lang, key) });
  if (!['saved', 'moved', 'final'].every((name) => req.body[name] === '1')) return fail(400, 'del.err_declare');
  const hash = db.prepare('SELECT password_hash FROM users WHERE id = ?').get(id)?.password_hash;
  if (!hash || !bcrypt.compareSync(String(req.body.password || ''), hash)) return fail(403, 'del.err_password');
  const result = requestDeletion.immediate(id, { keepSid: req.sessionID });
  if (result.error && result.error !== 'already') return fail(409, `del.blocked_${result.error}`);
  if (result.deleteAt) {
    mailClosing(id, {
      name: `@${res.locals.ownSite.slug}@${new URL(baseUrl()).host}`,
      date: longDate(result.deleteAt, lang), url: `${baseUrl()}/account/delete`,
    });
  }
  return res.redirect(303, '/account/delete');
});

router.post('/delete/ask', async (req, res, next) => {
  const site = res.locals.ownSite;
  if (deletionBlocked(req.session.user.id) !== 'guardians') return res.redirect(303, '/account/delete');
  try {
    // Hetzelfde verzoek als vanuit de app (shaer-8ru): alleen de naam van de
    // poort, geen vrije tekst, en dus ook als berichten dicht staan.
    const sent = await AP.deliverDirectNote(site, {
      recipients: Guardianship.listGuardians(site.slug).map((g) => g.other_uri),
      text: t(langOf(req), 'del.ask_text'), gateRequest: DELETE_GATE,
    });
    if (!sent) return show(req, res.status(502), { error: t(langOf(req), 'del.err_ask') });
    return res.redirect(303, '/account/delete?asked=1');
  } catch (error) { return next(error); }
});

// Wat hieronder staat kan alleen als het account al dicht is.
function whileClosing(req, res, next) {
  return closingOf(req.session.user.id) ? next() : res.redirect(303, '/account/delete');
}

router.post('/delete/cancel', whileClosing, (req, res) => {
  if (!cancelDeletion.immediate(req.session.user.id)) return show(req, res.status(409), { error: t(langOf(req), 'del.err_too_late') });
  // Wie intussen het kale profiel ophaalde, krijgt het echte terug.
  AP.deliverActorUpdate(res.locals.ownSite).catch(() => {});
  return res.redirect(303, '/account?success=' + encodeURIComponent(t(langOf(req), 'del.cancelled')));
});

router.post('/delete/move', whileClosing, async (req, res, next) => {
  if (req.body.confirm !== '1') return res.redirect(303, '/account/delete');
  try {
    const result = await AP.moveAccount(res.locals.ownSite, String(req.body.target || ''));
    const message = moveMessage(result, langOf(req));
    res.locals.ownSite = db.prepare('SELECT * FROM sites WHERE id = ?').get(res.locals.ownSite.id);
    return show(req, res.status(result?.ok ? 200 : 400), result?.ok ? { notice: message } : { error: message });
  } catch (error) { return next(error); }
});

router.post('/delete/now', whileClosing, async (req, res, next) => {
  if (req.body.final !== '1') return show(req, res.status(400), { error: t(langOf(req), 'del.err_declare_now') });
  const lang = langOf(req);
  const handle = `@${res.locals.ownSite.slug}@${new URL(baseUrl()).host}`;
  try {
    if (!await deleteAccount(req.session.user.id)) return show(req, res.status(409), { error: t(lang, 'del.err_busy') });
    return req.session.regenerate((error) => {
      if (error) return next(error);
      req.session.lang = lang;
      return renderPage(req, res, 'pages/pap-deleted', { pageTitleKey: 'del.done_title', bodyClass: 'on-special', privatePage: true, handle });
    });
  } catch (error) { return next(error); }
});

router.get('/download/:what(posts|data)', async (req, res, next) => {
  try {
    if (await sendMemberDownload(res, res.locals.ownSite.slug, req.params.what) === 'busy') {
      return show(req, res.status(429), { error: t(langOf(req), 'del.err_download_busy') });
    }
    return undefined;
  } catch (error) { return next(error); }
});

export default router;
