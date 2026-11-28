import express from 'express';
import multer from 'multer';
import db from '../config/database.js';
import { requireAuth } from '../middleware/auth.js';
import { renderPage } from '../middleware/render.js';
import { createPendingAccount, papManagementRoleFor, reviewPapAccount, setPapAccountSuspended, setPapModerator } from '../services/PapAccounts.js';
import { auditActionLabels, readPapAudit } from '../services/PapAudit.js';
import { moderateReportedPost, moderationPreview, reportTargets, setPapReportReviewed } from '../services/PapModeration.js';
import { clearPapThumbnails, papStorageUsage } from '../services/PapStorage.js';
import { getPapCommunity, savePapCommunity } from '../services/PapCommunity.js';

const router = express.Router();
const tabs = [
  ['accounts', 'Account review queue'], ['reports', 'Flagged posts'], ['users', 'User list'],
  ['audit', 'Audit log'],
  ['storage', 'Storage management'], ['community', 'Community'], ['stats', 'Stats'], ['updates', 'Updates'], ['manual', 'Manual'],
];
const uploadGraphic = multer({ limits: { fileSize: 5 * 1024 * 1024, fieldSize: 24 * 1024, parts: 8 } }).single('graphic');

router.use(requireAuth, (req, res, next) => {
  res.locals.managementRole = papManagementRoleFor(req.session.user.id);
  if (!res.locals.managementRole) return res.sendStatus(403);
  next();
});

function administrator(req, res, next) {
  if (res.locals.managementRole !== 'administrator') return res.sendStatus(403);
  next();
}

function show(req, res, tab, data = {}) {
  const visibleTabs = res.locals.managementRole === 'administrator' ? tabs : tabs.filter(([key]) => key === 'reports');
  return renderPage(req, res, 'pages/pap-admin', {
    pageTitle: tabs.find(([key]) => key === tab)[1], noStore: true, tabs: visibleTabs, tab, error: null, ...data,
  });
}

router.get('/', (req, res) => res.redirect(res.locals.managementRole === 'administrator' ? '/admin/accounts' : '/admin/reports'));

router.get('/accounts', administrator, (req, res) => show(req, res, 'accounts', {
  accounts: db.prepare("SELECT id, username, email, created_at FROM users WHERE pap_status = 'pending' AND pap_suspended_at IS NULL ORDER BY created_at, id").all(),
}));

function showUsers(req, res, error = null) {
  return show(req, res, 'users', {
    error,
    accounts: db.prepare(`SELECT id, username, email, role, readonly, pap_moderator, pap_status, pap_suspended_at,
      (SELECT slug FROM sites WHERE owner_id = users.id ORDER BY is_primary DESC, created_at LIMIT 1) AS slug
      FROM users ORDER BY username COLLATE NOCASE`).all(),
  });
}

router.get('/users', administrator, (req, res) => showUsers(req, res));

router.post('/accounts', administrator, (req, res) => {
  const result = createPendingAccount(req.body, req.session.user.id);
  if (result.error) return showUsers(req, res.status(result.status), result.error);
  res.redirect(303, '/admin/accounts');
});

router.post('/accounts/:id/review', administrator, (req, res) => {
  const { status } = req.body;
  if (!['approved', 'rejected'].includes(status)) return res.sendStatus(400);
  if (!reviewPapAccount.immediate(req.params.id, status, req.session.user.id)) return res.sendStatus(404);
  res.redirect(303, '/admin/accounts');
});

router.post('/users/:id/moderator', administrator, (req, res) => {
  const { moderator } = req.body;
  if (moderator !== '0' && moderator !== '1') return res.sendStatus(400);
  if (!setPapModerator.immediate(req.params.id, moderator === '1', req.session.user.id)) return res.sendStatus(404);
  res.redirect(303, '/admin/users');
});

router.post('/users/:id/suspension', administrator, (req, res) => {
  const { action } = req.body;
  if (action !== 'suspend' && action !== 'restore') return res.sendStatus(400);
  const status = setPapAccountSuspended.immediate(req.params.id, action === 'suspend', req.session.user.id);
  return status === 303 ? res.redirect(303, '/admin/users') : res.sendStatus(status);
});

function baseUrl(req) {
  return (process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, '');
}

router.get('/reports', (req, res) => {
  const base = baseUrl(req);
  const reports = [];
  const moderator = res.locals.managementRole === 'moderator';
  const candidates = db.prepare('SELECT * FROM ap_reports ORDER BY seen, created_at DESC, id DESC').iterate();
  for (const report of candidates) {
    const targets = reportTargets(report, base);
    if (moderator && !targets.length) continue;
    reports.push({ ...report, targets: targets.map(({ post, site, ...target }) => ({
      ...target, post, preview: post && moderationPreview(post, base),
    })) });
    if (reports.length === 100) break;
  }
  return show(req, res, 'reports', { reports });
});

router.post('/reports/:id/review', (req, res) => {
  const { seen } = req.body;
  if (seen !== '0' && seen !== '1') return res.sendStatus(400);
  const report = db.prepare('SELECT * FROM ap_reports WHERE id = ?').get(req.params.id);
  if (!report || (res.locals.managementRole === 'moderator' && !reportTargets(report, baseUrl(req)).length)) return res.sendStatus(404);
  setPapReportReviewed.immediate(report.id, seen === '1', req.session.user.id);
  res.redirect(303, '/admin/reports');
});

router.post('/reports/:id/posts/:postId', (req, res) => {
  const { action } = req.body;
  if (!['warning', 'hide', 'delete'].includes(action)) return res.sendStatus(400);
  const warning = typeof req.body.warning === 'string' ? req.body.warning.trim().slice(0, 500) : '';
  if (action === 'warning' && !warning) return res.sendStatus(400);
  if (action === 'delete' && req.body.confirm !== '1') return res.sendStatus(400);
  const report = db.prepare('SELECT * FROM ap_reports WHERE id = ?').get(req.params.id);
  const target = report && reportTargets(report, baseUrl(req)).find(({ id, post }) => id === req.params.postId && post);
  if (!target) return res.sendStatus(404);
  if (target.post.status !== 'published' && action !== 'delete') return res.sendStatus(409);
  moderateReportedPost(target, report, req.session.user.id, action, warning);
  res.redirect(303, `/admin/reports#report-${report.id}`);
});

router.get('/audit', administrator, (req, res) => {
  const page = readPapAudit(req.query);
  if (!page) return res.sendStatus(400);
  const latest = new URLSearchParams(page.auditCategory ? { category: page.auditCategory } : {});
  const older = new URLSearchParams(latest);
  if (page.auditBefore) older.set('before', page.auditBefore);
  return show(req, res, 'audit', {
    ...page, auditActionLabels,
    auditLatestUrl: page.auditPaginated ? '/admin/audit' + (latest.size ? '?' + latest : '') : null,
    auditOlderUrl: page.auditBefore ? '/admin/audit?' + older : null,
  });
});

router.get('/storage', administrator, async (req, res, next) => {
  try { return await show(req, res, 'storage', { storage: await papStorageUsage(), cleared: req.query.cleared === '1' }); }
  catch (error) { return next(error); }
});

router.post('/storage/thumbnails/clear', administrator, async (req, res, next) => {
  try { await clearPapThumbnails(); } catch (error) { return next(error); }
  res.redirect(303, '/admin/storage?cleared=1');
});

router.get('/community', administrator, (req, res) => show(req, res, 'community', {
  community: getPapCommunity(), saved: req.query.saved === '1',
}));

router.post('/community', administrator, (req, res, next) => {
  uploadGraphic(req, res, async (uploadError) => {
    try {
      const error = uploadError ? 'Choose one image up to 5 MB.' : await savePapCommunity(req.body, req.file);
      if (error) return show(req, res.status(400), 'community', { community: getPapCommunity(), error, saved: false });
      res.redirect(303, '/admin/community?saved=1');
    } catch (error) { next(error); }
  });
});

router.get('/stats', administrator, (req, res) => {
  const stats = db.prepare(`SELECT
    (SELECT COUNT(*) FROM users WHERE pap_status = 'approved' AND pap_suspended_at IS NULL) AS approved,
    (SELECT COUNT(*) FROM users WHERE pap_status = 'pending' AND pap_suspended_at IS NULL) AS pending,
    (SELECT COUNT(*) FROM users WHERE pap_suspended_at IS NOT NULL) AS suspended,
    (SELECT COUNT(*) FROM posts WHERE status = 'published') AS published,
    (SELECT COUNT(*) FROM posts WHERE status = 'moderated') AS hidden,
    (SELECT COUNT(*) FROM ap_reports WHERE NOT seen) AS reports,
    (SELECT COUNT(*) FROM ap_delivery) AS deliveries`).get();
  return show(req, res, 'stats', { stats });
});

for (const tab of ['updates', 'manual']) {
  router.get(`/${tab}`, administrator, (req, res) => show(req, res, tab));
}

export default router;
