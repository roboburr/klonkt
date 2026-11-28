import express from 'express';
import multer from 'multer';
import db from '../config/database.js';
import { requireAuth } from '../middleware/auth.js';
import { canFederate } from '../services/PapAccounts.js';
import { followingCsv } from '../services/ArchiveExportService.js';
import { importFollowing } from '../services/ArchiveImportService.js';
import AP from '../services/ActivityPubService.js';
import { parseApAliases } from './admin-sites.js';

const router = express.Router();
const csvUpload = multer({ storage: multer.memoryStorage(), limits: { fileSize: 512 * 1024, files: 1 } }).single('csvfile');

export function actorSettings(userId) {
  const site = db.prepare('SELECT * FROM sites WHERE owner_id = ? ORDER BY created_at LIMIT 1').get(userId);
  if (!site) return null;
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  const actor = AP.buildActor(base, site);
  return { ...site, actor, handle: `@${site.slug}@${new URL(base).host}` };
}

function done(res, message, error = false) {
  return res.redirect(303, '/account?' + new URLSearchParams({ [error ? 'error' : 'success']: message }) + '#actor');
}

router.use(requireAuth, (req, res, next) => {
  const user = db.prepare('SELECT pap_status, pap_suspended_at FROM users WHERE id = ?').get(req.session.user.id);
  const site = db.prepare('SELECT * FROM sites WHERE owner_id = ? ORDER BY created_at LIMIT 1').get(req.session.user.id);
  if (!site) return res.sendStatus(404);
  if (req.method !== 'GET' && req.method !== 'HEAD' && !canFederate(user)) {
    return done(res, 'ActivityPub changes are available after account approval.', true);
  }
  res.locals.actorSite = site;
  next();
});

router.post('/settings', async (req, res) => {
  const site = res.locals.actorSite;
  const base = (process.env.PUBLIC_BASE_URL || '').replace(/\/+$/, '');
  let aliases;
  try { aliases = await parseApAliases(req.body.aliases, AP.actorId(base, site.slug)); }
  catch { return done(res, 'Use up to five former Actor URLs or fediverse handles.', true); }
  db.prepare('UPDATE sites SET ap_aliases = ?, approve_followers = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?')
    .run(JSON.stringify(aliases), req.body.approve_followers === '1' ? 1 : 0, site.id);
  AP.deliverActorUpdate(db.prepare('SELECT * FROM sites WHERE id = ?').get(site.id)).catch(() => {});
  return done(res, 'Actor settings saved.');
});

router.post('/move', async (req, res, next) => {
  if (req.body.confirm !== '1') return done(res, 'Confirm the account move first.', true);
  try {
    const result = await AP.moveAccount(res.locals.actorSite, String(req.body.target || ''));
    if (result?.ok) return done(res, 'Account move announced.');
    const errors = {
      no_backreference: 'Add this Actor as an alias on the destination account first.',
      guarded_account: 'This account has guardians. Its guardianship must move with it.',
      already_moved: 'This account has already moved.',
      self: 'Choose a different destination account.',
      not_found: 'Destination account was not found.',
      unreachable: 'The destination Actor could not be reached.',
    };
    return done(res, errors[result?.error] || 'Unable to move the account.', true);
  } catch (error) { return next(error); }
});

router.get('/following.csv', (req, res) => {
  const site = res.locals.actorSite;
  const csv = followingCsv(site.slug);
  if (!csv) return done(res, 'Your following list is empty.', true);
  res.attachment(`following-${site.slug}.csv`).type('text/csv').set('Cache-Control', 'private, no-store').send(csv);
});

router.post('/following', csvUpload, async (req, res, next) => {
  try {
    const csv = req.file?.buffer.toString('utf8').replace(/^\uFEFF/, '');
    if (!csv?.trim()) return done(res, 'Choose a following CSV file.', true);
    const result = await importFollowing(res.locals.actorSite, csv, {
      followFn: async (site, address, autoBoost) => {
        const followed = await AP.followActor(site, address, !!autoBoost);
        if (followed?.error) throw new Error(followed.error);
        return true;
      },
    });
    return done(res, `${result.gevolgd} followed, ${result.overgeslagen} skipped, ${result.mislukt.length} failed.`);
  } catch (error) { return next(error); }
});

export default router;
