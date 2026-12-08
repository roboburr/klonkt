// Laad PAP-configuratie vóór de gedeelde server zijn database en opslag opent.
process.env.DOTENV_CONFIG_PATH ||= '.env.pap';
await import('dotenv/config');

process.env.KLONKT_MODE = 'pap';
process.env.PORT ||= '3001';
process.env.HOST ||= '127.0.0.1';
process.env.DATABASE_PATH ||= './storage/pap/database.sqlite';
process.env.MEDIA_PATH ||= './storage/pap/media';
process.env.AUDIO_PATH ||= './storage/pap/audio';
process.env.PUBLIC_BASE_URL ||= `http://localhost:${process.env.PORT}`;

await import('./server.js');
