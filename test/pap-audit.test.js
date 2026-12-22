import assert from 'node:assert/strict';
import { test } from 'node:test';

process.env.DATABASE_PATH = ':memory:';
process.env.KLONKT_MODE = 'pap';

const { default: db, initializeDatabase } = await import('../src/config/database.js');
const { readPapAudit, recordPapAudit } = await import('../src/services/PapAudit.js');
const { reviewPapAccount } = await import('../src/services/PapAccounts.js');
initializeDatabase();
db.prepare("INSERT INTO users (id, username, email, password_hash) VALUES ('m', 'mod', 'mod@example.test', 'unused')").run();

test('neemt bestaande postmoderatie precies één keer over met het oorspronkelijke tijdstip', () => {
  db.prepare(`INSERT INTO pap_moderation_actions (report_id, post_id, slug, moderator_id, action, created_at)
    VALUES (31, 'earlier-post', 'alice', 'm', 'hide', '2026-11-01 08:00:00')`).run();
  initializeDatabase();
  initializeDatabase();
  const entries = readPapAudit({ category: 'moderation' }).auditEntries;
  assert.equal(entries.length, 1);
  assert.deepEqual(entries.map(({ action, actor_name, target_id, target_name, report_id, created_at }) =>
    ({ action, actor_name, target_id, target_name, report_id, created_at })), [{
    action: 'moderation.post.hide', actor_name: 'mod', target_id: 'earlier-post', target_name: 'alice',
    report_id: 31, created_at: '2026-11-01T08:00:00Z',
  }]);
});

test('bladert binnen een filter door zonder herhaling als nieuwe handelingen binnenkomen', () => {
  for (let i = 0; i < 53; i++) recordPapAudit('m', 'account.suspended', `u-${i}`, `user-${i}`);
  const first = readPapAudit({ category: 'account' });
  assert.equal(first.auditEntries.length, 50);
  assert.equal(first.auditEntries[0].target_id, 'u-52');
  assert.ok(first.auditBefore);
  recordPapAudit('m', 'account.restored', 'u-52', 'user-52');
  const older = readPapAudit({ category: 'account', before: String(first.auditBefore) });
  assert.deepEqual(older.auditEntries.map((row) => row.target_id), ['u-2', 'u-1', 'u-0']);
  assert.equal(older.auditBefore, null);
  assert.equal(readPapAudit({ category: ['account'] }), null);
  assert.equal(readPapAudit({ before: '0' }), null);
  assert.equal(readPapAudit({ before: { toString: 'invalid' } }), null);
});

test('draait een statuswijziging terug als de auditregel niet kan worden opgeslagen', () => {
  db.prepare("INSERT INTO users (id, username, email, password_hash, pap_status) VALUES ('new', 'new', 'new@example.test', 'unused', 'pending')").run();
  db.exec(`CREATE TEMP TRIGGER test_no_audit_insert BEFORE INSERT ON pap_audit_events
    WHEN NEW.target_id = 'new' BEGIN SELECT RAISE(ABORT, 'audit write failed'); END`);
  try {
    assert.throws(() => reviewPapAccount.immediate('new', 'approved', 'm'), /audit write failed/);
    assert.equal(db.prepare("SELECT pap_status FROM users WHERE id = 'new'").get().pap_status, 'pending');
  } finally {
    db.exec('DROP TRIGGER test_no_audit_insert');
  }
});

test('filtert vóór paginering op uitvoerder, doelaccount en de actor van de gemelde post', () => {
  db.prepare("INSERT INTO users (id, username, email, password_hash) VALUES ('owner', 'owner', 'owner@example.test', 'unused')").run();
  db.prepare("INSERT INTO sites (id, slug, title, owner_id) VALUES ('s', 'atelier', 'Atelier', 'owner')").run();
  recordPapAudit('m', 'account.approved', 'owner', 'owner');
  recordPapAudit('m', 'moderation.post.hide', 'post', 'atelier', { reportId: 99 });
  recordPapAudit('owner', 'moderation.report.reviewed', '100', 'elders', { reportId: 100 });
  for (let i = 0; i < 51; i++) recordPapAudit('m', 'account.restored', 'other', 'other');
  const rows = readPapAudit({}, 'owner').auditEntries;
  assert.deepEqual(rows.map(row => row.action), ['moderation.report.reviewed', 'moderation.post.hide', 'account.approved']);
  const older = readPapAudit({ category: 'moderation', before: String(rows[0].id) }, 'owner');
  assert.deepEqual(older.auditEntries.map(row => row.target_id), ['post']);
});

test('mengt rapporten en auditregels chronologisch en sorteert accounts op dezelfde activiteit', async () => {
  const { papDirectory, readPapActivity } = await import('../src/services/PapActivity.js');
  const account = 'chron';
  db.prepare("INSERT INTO users (id, username, email, password_hash) VALUES (?, ?, 'chron@example.test', 'unused')").run(account, account);
  db.prepare("INSERT INTO sites (id, slug, title, owner_id) VALUES ('chron-site', 'chron', 'Chron', ?)").run(account);
  for (let i = 0; i < 50; i++) {
    db.prepare("INSERT INTO ap_reports (slug, created_at) VALUES ('chron', '2035-09-10 11:00:00')").run();
  }
  db.prepare("INSERT INTO pap_audit_events (actor_id, action, target_id, target_name, created_at) VALUES (?, 'account.approved', ?, ?, '2035-09-10T11:00:00Z')").run(account, account, account);
  const first = readPapActivity(account);
  const second = readPapActivity(account, first.next);
  assert.equal(first.entries.length, 50);
  assert.equal(first.entries[0].action, 'account.approved');
  assert.equal(second.entries.length, 1);
  assert.ok(!first.entries.some(row => row.kind === second.entries[0].kind && row.id === second.entries[0].id));
  assert.equal(second.next, null);
  assert.equal(readPapActivity(account, 'invalid'), null);
  assert.equal(papDirectory()[0].id, account);
});

test('laatste activiteit telt het laatste app-gebruik mee, ook na uitloggen', async () => {
  const { createHash } = await import('node:crypto');
  const { papDirectory } = await import('../src/services/PapActivity.js');
  const { verifyBearer } = await import('../src/services/OAuthService.js');
  const user = 'app-user';
  db.prepare("INSERT INTO users (id, username, email, password_hash, created_at) VALUES (?, ?, 'app@example.test', 'unused', '2025-01-01 00:00:00')").run(user, user);
  db.prepare("INSERT INTO sites (id, slug, title, owner_id) VALUES ('app-site', 'appuser', 'App', ?)").run(user);
  const last = () => papDirectory().find(account => account.id === user).last_action;
  assert.equal(last(), '2025-01-01T00:00:00Z');

  // Een token van voor account_app_use telt ook.
  db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope, last_used_at) VALUES ('oud', 'c', ?, 'appuser', 'read', '2026-01-02 03:04:05')").run(user);
  assert.equal(last(), '2026-01-02T03:04:05Z');

  const token = 'app-token-'.padEnd(40, 'x');
  db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?, 'c', ?, 'appuser', 'read write')")
    .run(createHash('sha256').update(token).digest('base64url'), user);
  const used = () => db.prepare('SELECT used_at FROM account_app_use WHERE user_id = ?').pluck().get(user);
  assert.ok(verifyBearer('Bearer ' + token, ['read']));
  const first = used();
  assert.match(first, /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);
  assert.ok(Math.abs(Date.parse(first) - Date.now()) < 5000);
  assert.equal(last(), first, 'het app-gebruik is nu het laatste');

  // Hoogstens een keer per minuut geschreven.
  const ago = s => new Date(Date.now() - s * 1000).toISOString().replace(/\.\d{3}Z$/, 'Z');
  db.prepare('UPDATE account_app_use SET used_at = ? WHERE user_id = ?').run(ago(30), user);
  verifyBearer('Bearer ' + token, ['read']);
  assert.equal(used(), ago(30));
  db.prepare('UPDATE account_app_use SET used_at = ? WHERE user_id = ?').run(ago(120), user);
  verifyBearer('Bearer ' + token, ['read']);
  assert.ok(Date.parse(used()) > Date.parse(ago(10)));

  // Uitloggen gooit de tokens weg; de laatste activiteit blijft staan.
  const stamp = used();
  db.prepare('DELETE FROM oauth_tokens WHERE user_id = ?').run(user);
  assert.equal(last(), stamp);

  // Een geweigerd verzoek (geschorst) telt niet.
  db.prepare("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?, 'c', ?, 'appuser', 'read write')")
    .run(createHash('sha256').update(token).digest('base64url'), user);
  db.prepare("UPDATE users SET pap_suspended_at = '2030-01-01' WHERE id = ?").run(user);
  db.prepare('UPDATE account_app_use SET used_at = ? WHERE user_id = ?').run(ago(300), user);
  assert.equal(verifyBearer('Bearer ' + token, ['read']), null);
  assert.equal(used(), ago(300));

  // Beheer telt nog steeds mee als het later is.
  db.prepare("INSERT INTO pap_audit_events (actor_id, action, target_id, target_name, created_at) VALUES ('m', 'account.suspended', ?, ?, '2099-01-01T00:00:00Z')").run(user, user);
  assert.equal(last(), '2099-01-01T00:00:00Z');
});
