import { randomUUID } from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { MEDIA_ROOT } from '../config/paths.js';
import { getSetting, setSetting } from './SettingsService.js';
import { stripImage } from './MediaPrivacy.js';

const directory = path.join(MEDIA_ROOT, 'community');
const imageName = /^[a-f0-9-]{36}\.(?:jpg|png|webp)$/;
const pngSignature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

export function getPapCommunity() {
  let settings;
  try { settings = JSON.parse(getSetting('pap_community', '{}')); } catch { settings = null; }
  const { graphic, graphicAlt = '', description = '', rules = '' } = settings || {};
  const filename = typeof graphic === 'string' && imageName.test(graphic) ? graphic : '';
  return { graphic: filename, graphicUrl: filename ? `/media/community/${filename}` : '', graphicAlt, description, rules };
}

function imageExtension(buffer) {
  if (buffer.subarray(0, 8).equals(pngSignature)) return 'png';
  if (buffer[0] === 255 && buffer[1] === 216 && buffer[2] === 255) return 'jpg';
  if (buffer.toString('latin1', 0, 4) === 'RIFF' && buffer.toString('latin1', 8, 12) === 'WEBP') return 'webp';
  return null;
}

async function removeGraphic(filename) {
  if (!filename) return;
  try { await fs.unlink(path.join(directory, filename)); } catch (error) {
    if (error.code !== 'ENOENT') console.warn('[PAP] Gemeenschapsafbeelding opruimen:', error.message);
  }
}

export async function savePapCommunity(fields, file) {
  const { graphicAlt = '', description = '', rules = '' } = fields;
  if ([[graphicAlt, 300], [description, 2000], [rules, 6000]].some(([text, limit]) => typeof text !== 'string' || text.length > limit)) {
    return 'Keep the image description, community description, and rules within their length limits.';
  }

  let uploaded = '';
  if (file) {
    const extension = imageExtension(file.buffer);
    if (!extension) return 'Choose a JPEG, PNG, or WebP image.';
    // Zonder de plek waar de foto gemaakt is (shaer-5la3); onleesbaar = niet bewaren.
    const clean = stripImage(file.buffer);
    if (!clean) return 'Choose a JPEG, PNG, or WebP image.';
    uploaded = `${randomUUID()}.${extension}`;
    await fs.mkdir(directory, { recursive: true });
    try { await fs.writeFile(path.join(directory, uploaded), clean, { flag: 'wx' }); } catch (error) {
      if (error.code !== 'EEXIST') await removeGraphic(uploaded);
      throw error;
    }
  }

  const previous = getPapCommunity().graphic;
  const graphic = uploaded || (fields.removeGraphic === '1' ? '' : previous);
  try {
    setSetting('pap_community', JSON.stringify({ graphic, graphicAlt: graphicAlt.trim(), description: description.trim(), rules: rules.trim() }));
  } catch (error) {
    await removeGraphic(uploaded);
    throw error;
  }
  if (previous !== graphic) await removeGraphic(previous);
  return null;
}
