// Een video uploaden in stukken (shaer-3y5a.1; de serverkant is routes/video-upload.js).
//
// Hapert de verbinding, dan vraagt hij hoever de server is en gaat daar verder.
// Ook later: kies hetzelfde bestand opnieuw en hij pakt de draad op. Welk
// bestand bij welke upload hoort onthoudt deze browser.

const BASE = '/posts/video-upload';
const RETRIES = 12;   // met oplopende pauzes samen een minuut of vier
const pause = (ms) => new Promise((done) => {
  const go = () => { clearTimeout(timer); window.removeEventListener('online', go); done(); };
  const timer = setTimeout(go, ms);
  window.addEventListener('online', go);
});
const keyOf = (f) => 'klonkt-video:' + [f.name, f.size, f.lastModified].join(':');
const remember = (f, id) => { try { if (id) localStorage.setItem(keyOf(f), id); else localStorage.removeItem(keyOf(f)); } catch { /* dan niet */ } };
const recall = (f) => { try { return localStorage.getItem(keyOf(f)); } catch { return null; } };

/** Een fout waar opnieuw proberen niets aan verandert. */
class Refused extends Error { constructor(code, data) { super(code); this.code = code; this.limit = data && data.limit; } }

async function ask(path, opts) {
  const res = await fetch(BASE + path, { credentials: 'same-origin', headers: { 'Content-Type': 'application/json' }, ...opts });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Refused(data.error || 'HTTP ' + res.status, data);
  return data;
}

// XMLHttpRequest en geen fetch: alleen die vertelt hoeveel er al verstuurd is.
function send(id, offset, blob, signal, onBytes) {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    const stop = () => xhr.abort();
    signal.addEventListener('abort', stop);
    xhr.open('PATCH', BASE + '/' + id);
    xhr.setRequestHeader('Content-Type', 'application/offset+octet-stream');
    xhr.setRequestHeader('Upload-Offset', String(offset));
    xhr.responseType = 'json';
    xhr.upload.onprogress = (e) => onBytes(offset + e.loaded);
    xhr.onloadend = () => {
      signal.removeEventListener('abort', stop);
      if (xhr.status === 200) return resolve(xhr.response);
      // Vol of te groot blijft zo; al het andere kan een haperende lijn zijn.
      if ([401, 403, 404, 413, 507].includes(xhr.status)) return reject(new Refused((xhr.response && xhr.response.error) || 'HTTP ' + xhr.status, xhr.response));
      reject(new Error('interrupted'));
    };
    xhr.send(blob);
  });
}

/**
 * @param onProgress (0..1) terwijl hij uploadt, onPause als hij op de verbinding wacht
 * @returns {Promise<object>} wat de server ervan weet: id, url, poster, status
 */
export async function uploadVideo(file, { signal, onProgress, onPause }) {
  let up = null;
  const known = recall(file);
  if (known) up = await ask('/' + known).catch(() => null);
  if (!up || up.status === 'failed' || up.size !== file.size) up = await ask('', { method: 'POST', body: JSON.stringify({ name: file.name, size: file.size }) });
  remember(file, up.id);
  let failures = 0;
  while (up.status === 'uploading') {
    if (signal.aborted) {
      remember(file, null);
      await ask('/' + up.id, { method: 'DELETE' }).catch(() => {});
      throw new Refused('cancelled');
    }
    try {
      onProgress(up.offset / file.size);
      up = await send(up.id, up.offset, file.slice(up.offset, up.offset + up.chunk), signal, (n) => onProgress(Math.min(1, n / file.size)));
      failures = 0;
    } catch (e) {
      if (signal.aborted) continue;
      if (e instanceof Refused) { if (e.code === 'not_found') remember(file, null); throw e; }
      if (++failures > RETRIES) throw e;
      onPause();
      await pause(Math.min(30000, 1000 * 2 ** (failures - 1)));
      up = await ask('/' + up.id).catch(() => up);
    }
  }
  return up;
}

/** Volgt het omzetten tot hij klaar of mislukt is, zolang `watching()` waar is. */
export async function followConversion(up, watching, onState) {
  while (watching()) {
    onState(up);
    if (up.status === 'ready' || up.status === 'failed') return;
    await new Promise((r) => setTimeout(r, 2000));
    up = await ask('/' + up.id).catch((e) => (e.code === 'not_found' ? { ...up, status: 'failed' } : up));
  }
}
