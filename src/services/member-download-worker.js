// Het werk achter services/MemberDownload.js, in een eigen draad: bij veel media
// zijn het gigabytes om te lezen, en dan stond de server al die tijd stil voor
// iedereen. Terug gaat alleen de lijst; de bestanden blijven op schijf staan.
import { parentPort, workerData } from 'node:worker_threads';
import { buildArchive, buildPersonalData } from './ArchiveExportService.js';

const build = workerData.what === 'posts' ? buildArchive : buildPersonalData;
const { files } = build(workerData.slug, { lui: true, version: workerData.version });
parentPort.postMessage([...files]);
