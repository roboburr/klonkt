import { randomUUID } from 'node:crypto';
import bcrypt from 'bcryptjs';
import db from '../config/database.js';
import { papEnabled } from '../config/features.js';

export function enrollmentEnabled() {
  return papEnabled() && process.env.PAP_ENROLLMENT !== 'off'
    && !!db.prepare("SELECT 1 FROM users WHERE role = 'god' LIMIT 1").get();
}

export function canFederate(user) {
  return !papEnabled() || user?.pap_status === 'approved';
}

export function papManagementRole(account) {
  if (account?.role === 'god') return 'administrator';
  if (account?.pap_moderator && account.pap_status === 'approved' && account.role === 'member' && !account.readonly) {
    return 'moderator';
  }
  return null;
}

export function papManagementRoleFor(userId) {
  return papManagementRole(db.prepare('SELECT role, readonly, pap_moderator, pap_status FROM users WHERE id = ?').get(userId));
}

export function createPendingAccount(fields) {
  const username = String(fields.username || '').trim().toLowerCase();
  const email = String(fields.email || '').trim().toLowerCase();
  const password = fields.password;
  if (!/^[a-z0-9_-]{3,30}$/.test(username) || email.length > 254 || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email)
    || typeof password !== 'string' || password.length < 8 || Buffer.byteLength(password) > 72) {
    return { error: 'Enter a valid username, email address, and password.', status: 400 };
  }
  try {
    return createAccount.immediate(username, email, bcrypt.hashSync(password, 10));
  } catch (error) {
    if (error.code !== 'SQLITE_CONSTRAINT_UNIQUE') throw error;
    return { error: 'That username or email is already in use.', status: 409 };
  }
}

// Account en actor worden in dezelfde transactie aangemaakt.
const createAccount = db.transaction((username, email, passwordHash) => {
  if (db.prepare('SELECT 1 FROM users WHERE lower(username) = ? OR lower(email) = ?').get(username, email)) {
    return { error: 'That username or email is already in use.', status: 409 };
  }
  const id = randomUUID();
  const siteId = randomUUID();
  db.prepare("INSERT INTO users (id, username, email, password_hash, pap_status) VALUES (?, ?, ?, ?, 'pending')")
    .run(id, username, email, passwordHash);
  db.prepare('INSERT INTO sites (id, slug, title, owner_id, enable_audio_player) VALUES (?, ?, ?, ?, 0)')
    .run(siteId, username, username, id);
  db.prepare("INSERT INTO site_members (site_id, user_id, role) VALUES (?, ?, 'admin')").run(siteId, id);
  return { user: { id, username, email, role: 'member' } };
});
