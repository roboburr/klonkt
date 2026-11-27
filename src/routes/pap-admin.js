import { randomUUID } from 'node:crypto';
import bcrypt from 'bcryptjs';
import express from 'express';
import db from '../config/database.js';
import { requireAuth } from '../middleware/auth.js';
import { renderPage } from '../middleware/render.js';

const router = express.Router();

router.use(requireAuth, (req, res, next) => {
  const account = db.prepare('SELECT role FROM users WHERE id = ?').get(req.session.user.id);
  if (account?.role !== 'god') return res.sendStatus(403);
  next();
});

function showDashboard(req, res, error = null) {
  const accounts = db.prepare(`
    SELECT users.username, users.role, sites.slug
    FROM users LEFT JOIN sites ON sites.owner_id = users.id
    ORDER BY users.username COLLATE NOCASE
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

// Een account en zijn actor ontstaan samen, zodat OAuth altijd een actor vindt.
const createAccount = db.transaction(({ username, email, passwordHash }) => {
  const userId = randomUUID();
  const siteId = randomUUID();
  db.prepare('INSERT INTO users (id, username, email, password_hash) VALUES (?, ?, ?, ?)')
    .run(userId, username, email, passwordHash);
  db.prepare('INSERT INTO sites (id, slug, title, owner_id, enable_audio_player) VALUES (?, ?, ?, ?, 0)')
    .run(siteId, username, username, userId);
  db.prepare("INSERT INTO site_members (site_id, user_id, role) VALUES (?, ?, 'admin')")
    .run(siteId, userId);
});

router.post('/accounts', (req, res, next) => {
  const username = String(req.body.username || '').trim().toLowerCase();
  const email = String(req.body.email || '').trim().toLowerCase();
  const password = req.body.password;
  if (!/^[a-z0-9_-]{3,32}$/.test(username) || email.length > 254 || !/^[^\s@]+@[^\s@]+$/.test(email)
    || typeof password !== 'string' || password.length < 8 || Buffer.byteLength(password) > 72) {
    return showDashboard(req, res.status(400), 'Enter a valid username, email, and password.');
  }
  try {
    createAccount({ username, email, passwordHash: bcrypt.hashSync(password, 10) });
  } catch (error) {
    if (error.code !== 'SQLITE_CONSTRAINT_UNIQUE') return next(error);
    return showDashboard(req, res.status(409), 'That username or email is already in use.');
  }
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
