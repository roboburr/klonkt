import express from 'express';
import multer from 'multer';
import db from '../config/database.js';
import { requireAuth } from '../middleware/auth.js';
import { renderPage } from '../middleware/render.js';
import { createPendingAccount, papManagementRoleFor, reviewPapAccount, setPapAccountSuspended, setPapModerator } from '../services/PapAccounts.js';
import { papDirectory, readPapActivity } from '../services/PapActivity.js';
import { auditActionLabels, readPapAudit } from '../services/PapAudit.js';
import { moderateReportedPost, moderationPreview, reportTargets, setPapReportReviewed } from '../services/PapModeration.js';
import { clearPapThumbnails, papStorageUsage } from '../services/PapStorage.js';
import { getPapCommunity, savePapCommunity } from '../services/PapCommunity.js';

const router = express.Router();
const toolsMenu = { storage: 'Storage management', community: 'Community', stats: 'Stats', updates: 'Updates', manual: 'Manual' };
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
  const isAdmin = res.locals.managementRole === 'administrator';
  const accounts = isAdmin ? papDirectory() : [];
  const selected = accounts.find(row => row.id === res.locals.selectedAccount?.id);
  const viewUrl = (view, account = selected?.id, extra = {}) => {
    const params = new URLSearchParams();
    if (account) params.set('account', account);
    if (view === 'reports' && data.reportStatus) params.set('status', data.reportStatus);
    if (view === 'audit' && data.auditCategory) params.set('category', data.auditCategory);
    for (const [key, value] of Object.entries(extra)) params.set(key, value);
    return '/admin/' + view + (params.size ? '?' + params : '');
  };
  return renderPage(req, res, 'pages/pap-admin', {
    pageTitle: toolsMenu[tab] || ({ reports: 'Flagged posts', audit: 'Audit log', activity: 'Activity' })[tab],
    bodyClass: 'on-special on-pap-management', noStore: true, liveTopic: isAdmin ? 'pap-admin' : 'pap-mod', tab, isAdmin, toolsMenu, accounts,
    selected, viewUrl, currentPath: req.originalUrl, returnView: viewUrl(tab, selected?.id, req.query.before ? { before: req.query.before } : {}), openAccounts: false, error: null, ...data,
  });
}

// Een accountfilter hoort bij het beheer. Lees voor moderators geen accountgegevens in.
router.use((req, res, next) => {
  const { account } = req.query;
  if (account === undefined || account === '') return next();
  if (res.locals.managementRole !== 'administrator') return res.sendStatus(403);
  if (typeof account !== 'string') return res.sendStatus(400);
  res.locals.selectedAccount = db.prepare('SELECT id, username FROM users WHERE id = ?').get(account);
  return res.locals.selectedAccount ? next() : res.sendStatus(404);
});

router.get('/', (req, res) => res.redirect(res.locals.managementRole === 'administrator' ? '/admin/activity' : '/admin/reports'));
router.get(['/accounts', '/users'], administrator, (req, res) => showActivity(req, res, { openAccounts: true }));

function afterAction(req, res, fallback, anchor = '') {
  const from = req.body.from;
  const pages = ['activity', 'reports', 'audit', ...Object.keys(toolsMenu)];
  const ownView = typeof from === 'string' && pages.some(page =>
    from === '/admin/' + page || from.startsWith('/admin/' + page + '?'));
  return res.redirect(303, (ownView ? from : fallback) + anchor);
}

router.post('/accounts', administrator, (req, res) => {
  const result = createPendingAccount(req.body, req.session.user.id);
  if (result.error) return showActivity(req, res.status(result.status), { openAccounts: true, error: result.error });
  return afterAction(req, res, '/admin/accounts');
});

router.post('/accounts/:id/review', administrator, (req, res) => {
  const { status } = req.body;
  if (!['approved', 'rejected'].includes(status)) return res.sendStatus(400);
  if (!reviewPapAccount.immediate(req.params.id, status, req.session.user.id)) return res.sendStatus(404);
  return afterAction(req, res, '/admin/accounts');
});

router.post('/users/:id/moderator', administrator, (req, res) => {
  const { moderator } = req.body;
  if (moderator !== '0' && moderator !== '1') return res.sendStatus(400);
  if (!setPapModerator.immediate(req.params.id, moderator === '1', req.session.user.id)) return res.sendStatus(404);
  return afterAction(req, res, '/admin/users');
});

router.post('/users/:id/suspension', administrator, (req, res) => {
  const { action } = req.body;
  if (action !== 'suspend' && action !== 'restore') return res.sendStatus(400);
  const status = setPapAccountSuspended.immediate(req.params.id, action === 'suspend', req.session.user.id);
  return status === 303 ? afterAction(req, res, '/admin/users') : res.sendStatus(status);
});

function baseUrl(req) {
  return (process.env.PUBLIC_BASE_URL || `${req.protocol}://${req.get('host')}`).replace(/\/+$/, '');
}

function reportView(report, base) {
  return { ...report, targets: reportTargets(report, base).map(({ post, site, ...target }) => ({
    ...target, post, preview: post && moderationPreview(post, base),
  })) };
}

function showActivity(req, res, options = {}) {
  const page = readPapActivity(res.locals.selectedAccount?.id ?? null, req.query.before);
  if (!page) return res.sendStatus(400);
  const base = baseUrl(req);
  const entries = page.entries.map(row => row.kind === 0 ? reportView(row, base) : row);
  return show(req, res, 'activity', { entries, next: page.next, older: !!req.query.before, auditActionLabels, ...options });
}

router.get('/activity', administrator, (req, res) => showActivity(req, res));

function showReports(req, res, options = {}) {
  const base = baseUrl(req);
  const reports = [];
  const moderator = res.locals.managementRole === 'moderator';
  const status = req.query.status ?? '';
  if (!['', 'pending', 'reviewed'].includes(status)) return res.sendStatus(400);
  const candidates = db.prepare(`SELECT * FROM ap_reports
    WHERE (@account IS NULL OR slug IN (SELECT slug FROM sites WHERE owner_id = @account))
    AND (@seen IS NULL OR coalesce(seen, 0) = @seen) ORDER BY created_at DESC, id DESC`)
    .iterate({ account: res.locals.selectedAccount?.id ?? null, seen: status ? Number(status === 'reviewed') : null });
  for (const report of candidates) {
    const visible = reportView(report, base);
    if (moderator && !visible.targets.length) continue;
    reports.push(visible);
    if (reports.length === 100) break;
  }
  return show(req, res, 'reports', { reports, reportStatus: status, ...options });
}

router.get('/reports', (req, res) => showReports(req, res));

router.post('/reports/:id/review', (req, res) => {
  const { seen } = req.body;
  if (seen !== '0' && seen !== '1') return res.sendStatus(400);
  const report = db.prepare('SELECT * FROM ap_reports WHERE id = ?').get(req.params.id);
  if (!report || (res.locals.managementRole === 'moderator' && !reportTargets(report, baseUrl(req)).length)) return res.sendStatus(404);
  setPapReportReviewed.immediate(report.id, seen === '1', req.session.user.id);
  return afterAction(req, res, '/admin/reports');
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
  return afterAction(req, res, '/admin/reports', '#report-' + report.id);
});

router.get('/audit', administrator, (req, res) => {
  const page = readPapAudit(req.query, res.locals.selectedAccount?.id);
  if (!page) return res.sendStatus(400);
  return show(req, res, 'audit', { ...page, auditActionLabels });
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
    (SELECT COUNT(*) FROM users WHERE pap_status = 'approved' AND pap_suspended_at IS NULL AND pap_closing_at IS NULL) AS approved,
    (SELECT COUNT(*) FROM users WHERE pap_status = 'pending' AND pap_suspended_at IS NULL AND pap_closing_at IS NULL) AS pending,
    (SELECT COUNT(*) FROM users WHERE pap_suspended_at IS NOT NULL) AS suspended,
    (SELECT COUNT(*) FROM users WHERE pap_closing_at IS NOT NULL) AS closing,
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
