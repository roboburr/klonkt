import express from 'express';
import db from '../config/database.js';
import { requireAuth } from '../middleware/auth.js';
import { renderPage } from '../middleware/render.js';
import { createPendingAccount } from '../services/PapAccounts.js';

const router = express.Router();

router.use(requireAuth, (req, res, next) => {
  const account = db.prepare('SELECT role FROM users WHERE id = ?').get(req.session.user.id);
  if (account?.role !== 'god') return res.sendStatus(403);
  next();
});

function showDashboard(req, res, error = null) {
  const accounts = db.prepare(`
    SELECT users.id, users.username, users.role, users.email, users.pap_status, sites.slug
    FROM users LEFT JOIN sites ON sites.owner_id = users.id
    ORDER BY (users.pap_status = 'pending') DESC, users.username COLLATE NOCASE
  `).all();
  const reports = db.prepare(`
    SELECT id, slug, actor_uri, actor_handle, content, objects, seen, created_at
    FROM ap_reports ORDER BY seen, created_at DESC, id DESC LIMIT 100
  `).all();
  for (const report of reports) {
    try { report.objects = JSON.parse(report.objects); } catch { report.objects = null; }
    if (!Array.isArray(report.objects)) report.objects = [];
  }
  return renderPage(req, res, 'pages/pap-admin', {
    pageTitle: 'Instance management', accounts, reports, error,
  });
}

router.get('/', (req, res) => showDashboard(req, res));

router.post('/accounts', (req, res, next) => {
  try {
    const result = createPendingAccount(req.body);
    if (result.error) return showDashboard(req, res.status(result.status), result.error);
  } catch (error) { return next(error); }
  res.redirect(303, '/admin#accounts');
});

router.post('/accounts/:id/review', (req, res) => {
  const status = req.body.status;
  if (!['approved', 'rejected'].includes(status)) return res.sendStatus(400);
  const updated = db.prepare("UPDATE users SET pap_status = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND pap_status = 'pending'")
    .run(status, req.params.id);
  if (!updated.changes) return res.sendStatus(404);
  res.redirect(303, '/admin#accounts');
});

router.post('/reports/:id/review', (req, res) => {
  const seen = req.body.seen;
  if (seen !== '0' && seen !== '1') return res.sendStatus(400);
  const result = db.prepare('UPDATE ap_reports SET seen = ? WHERE id = ?').run(Number(seen), req.params.id);
  if (!result.changes) return res.sendStatus(404);
  res.redirect(303, '/admin#reports');
});

export default router;
