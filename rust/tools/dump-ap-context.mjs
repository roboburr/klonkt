// De JSON-LD-context die Node op elk ActivityPub-object zet (AP_CONTEXT uit
// src/services/ap-core.js), als JSON voor de Rust-kant: rust/ap-model/src/ap/context.json.
//
// Draai opnieuw als ap-core.js of guardianship/context.js de context wijzigt:
//   node rust/tools/dump-ap-context.mjs > rust/ap-model/src/ap/context.json
process.env.DATABASE_PATH = ':memory:';
const log = console.log;
console.log = (...a) => console.error(...a);
const { AP_CONTEXT } = await import('../../src/services/ap-core.js');
log(JSON.stringify(AP_CONTEXT, null, 2));
