#!/usr/bin/env node
// Het SQLite-schema zoals de Node-server het aanmaakt, als één SQL-bestand.
//
// Zolang Node de eigenaar van het schema is (zie docs/rust-rewrite.md), mag de
// Rust-server niets over tabellen raden: hij moet tegen precies de database
// draaien die initializeDatabase() achterlaat. Dit script laat Node dat doen in
// een database in het geheugen en schrijft daarna elke CREATE uit sqlite_master
// op, in de volgorde waarin hij gemaakt is, plus de rijen die de initialisatie
// zelf al neerzet. De Rust-toetsen laden dat bestand
// (rust/tests/fixtures/schema.sql); een migratie aan de Node-kant die hier niet
// opnieuw wordt gedumpt, valt op zodra iemand dit script weer draait en de diff
// ziet.
//
// Gebruik, vanuit de wortel van de repo (node_modules moet er zijn):
//   node rust/tools/dump-schema.mjs > rust/tests/fixtures/schema.sql

process.env.DATABASE_PATH = ':memory:';

// initializeDatabase meldt elke toegevoegde kolom met console.log. Dat hoort in
// de terminal en niet midden in het SQL-bestand op stdout.
console.log = (...args) => console.error(...args);

const dbMod = await import('../../src/config/database.js');
dbMod.initializeDatabase();
const db = dbMod.default;

// rowid volgt de volgorde van aanmaken, en ALTER TABLE ADD COLUMN herschrijft de
// CREATE van een tabel op zijn eigen plek. Zo komt elke tabel voor de indexen en
// triggers die ernaar verwijzen.
const rows = db.prepare(`
  SELECT type, name, sql FROM sqlite_master
  WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%'
  ORDER BY rowid
`).all();

// Een virtuele tabel (posts_fts, FTS5) maakt zijn schaduwtabellen zelf aan bij
// zijn CREATE VIRTUAL TABLE. Die staan ook in sqlite_master, maar ze nog eens
// aanmaken faalt met "table already exists". Dus: weglaten.
const virtueel = rows.filter((r) => /^CREATE VIRTUAL TABLE/i.test(r.sql)).map((r) => r.name);
const isSchaduw = (r) => r.type === 'table' && virtueel.some((v) => r.name.startsWith(`${v}_`));

const out = [
  '-- Gegenereerd door rust/tools/dump-schema.mjs uit src/config/database.js.',
  '-- Niet met de hand bewerken: draai het script opnieuw na een Node-migratie.',
  '',
];
for (const r of rows) {
  if (isSchaduw(r)) continue;
  out.push(`${r.sql.trim()};`, '');
}

// Rijen die de initialisatie zelf neerzet (bijv. de ene teller in ap_feed_rev).
// Zonder die rij zou een trigger die hem ophoogt in de toetsen niets doen.
const quote = (v) => (v === null ? 'NULL' : typeof v === 'number' ? String(v) : `'${String(v).replace(/'/g, "''")}'`);
for (const r of rows) {
  if (r.type !== 'table' || isSchaduw(r) || virtueel.includes(r.name)) continue;
  for (const row of db.prepare(`SELECT * FROM "${r.name}"`).all()) {
    const cols = Object.keys(row);
    out.push(`INSERT INTO "${r.name}" (${cols.map((c) => `"${c}"`).join(', ')}) VALUES (${cols.map((c) => quote(row[c])).join(', ')});`);
  }
}
out.push('');
process.stdout.write(out.join('\n'));
