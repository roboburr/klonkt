// Het pad van een pagina onder een gemounte router (shaer-coq7).
//
// renderPage gaf req.path door, en onder app.use('/auth', ...) is dat het pad
// zonder mountpunt. De canonical van /auth/login wees zo naar /login (een
// 404), /search kreeg geen noindex en het tabje 'home' stond er aan. De
// Rust-port gaf al het hele pad; Node nu ook.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';

process.env.DATABASE_PATH = ':memory:';
process.env.PUBLIC_BASE_URL = 'https://klonkt.test';

const dbMod = await import('../src/config/database.js');
const db = dbMod.default;
{ const stil = console.log; console.log = () => {}; try { dbMod.initializeDatabase(); } finally { console.log = stil; } }
const { renderPage } = await import('../src/middleware/render.js');

db.prepare('INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)').run('u1', 'ik', 'u1@t', 'x', 'god');
db.prepare('INSERT INTO sites (id, slug, title, owner_id, is_primary, is_public) VALUES (?,?,?,?,1,1)').run('s1', 'ik', 'Ik', 'u1');

const express = (await import('express')).default;
const app = express();
app.use((req, res, next) => {
  res.locals.site = db.prepare("SELECT * FROM sites WHERE id = 's1'").get();
  res.locals.siteUrlBase = '';
  next();
});
// Een router zoals /auth en /search: de pagina weet niets van zijn mountpunt.
const pagina = (bodyClass) => (req, res) => renderPage(req, res, 'pages/auth-login', {
  bodyClass, adminLogin: true, username: '', community: null, error: null, showPassword: true, isPapLogin: false,
});
const auth = express.Router();
auth.get('/login', pagina('on-special on-auth'));
auth.get('/admin', pagina('on-special on-auth'));
const zoek = express.Router();
zoek.get('/', pagina('on-special'));
app.use('/auth', auth);
app.use('/search', zoek);
app.get('/', pagina(''));

const server = app.listen(0);
await new Promise((r) => server.once('listening', r));
server.unref();
after(() => server.close());
const html = async (pad) => (await fetch(`http://127.0.0.1:${server.address().port}${pad}`)).text();
const robots = (h) => /<meta name="robots" content="([^"]+)"/.exec(h)?.[1];
const canonical = (h) => /<link rel="canonical" href="([^"]+)"/.exec(h)?.[1];

test('de canonical van /auth/login is /auth/login, niet /login', async () => {
  const h = await html('/auth/login?next=%2F');
  assert.equal(canonical(h), 'https://klonkt.test/auth/login');
});

test('/search krijgt noindex, en het tabje home staat er niet aan', async () => {
  const h = await html('/search');
  assert.equal(robots(h), 'noindex,nofollow');
  assert.equal(canonical(h), 'https://klonkt.test/search');
  assert.doesNotMatch(h, /aria-label="Home" aria-current="page"/);
});

test('de inlog van de beheerder blijft uit de zoekmachine', async () => {
  assert.equal(robots(await html('/auth/admin')), 'noindex,nofollow');
});

test('een pagina zonder mountpunt houdt zijn pad', async () => {
  const h = await html('/');
  assert.equal(canonical(h), 'https://klonkt.test/');
  assert.equal(robots(h), 'index,follow');
});
