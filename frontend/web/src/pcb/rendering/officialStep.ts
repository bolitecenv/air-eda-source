// Cache belongs to the user's browser/profile. Project uploads contain only OfficialStep references.
export type OfficialStep = {
  repository: string; commit: string; path: string; sha256: string; size: number;
  offset: [number, number, number]; scale: [number, number, number]; rotate: [number, number, number];
  source_rotation: number; source_back: boolean;
};
declare global {
  interface Window {
    airKicadModels?: { read(file: string, digest: string, size: number): Promise<Uint8Array | null> };
  }
}
export const repository = 'https://gitlab.com/kicad/libraries/kicad-packages3D';
export function validStep(model?: OfficialStep): model is OfficialStep {
  return !!model && model.repository === repository && /^[a-f0-9]{40}$/.test(model.commit) &&
    /^[a-f0-9]{64}$/.test(model.sha256) && Number.isSafeInteger(model.size) && model.size > 0 &&
    model.size <= 128 * 1024 * 1024 && typeof model.path === 'string' && model.path.length <= 512 &&
    !/[\\:\x00-\x1f]/.test(model.path) && /^[^/]+\.3dshapes\/[^/]+\.(step|stp)$/i.test(model.path) &&
    [model.offset, model.scale, model.rotate].every(v => Array.isArray(v) && v.length === 3 && v.every(Number.isFinite)) &&
    Number.isFinite(model.source_rotation) && typeof model.source_back === 'boolean';
}
async function verified(bytes: ArrayBuffer, model: OfficialStep) {
  if (bytes.byteLength !== model.size) return false;
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  return Array.from(digest, b => b.toString(16).padStart(2,'0')).join('') === model.sha256;
}
export async function officialBytes(model: OfficialStep, allowDownload: boolean): Promise<ArrayBuffer | null> {
  if (!validStep(model)) throw new Error('公式モデルの参照情報が無効です');
  const key = location.origin + '/.air-eda-cache/kicad/' + model.sha256;
  const cache = await caches.open('air-eda-official-step-v1');
  const saved = await cache.match(key);
  if (saved) {
    const bytes = await saved.arrayBuffer();
    if (await verified(bytes, model)) return bytes;
    await cache.delete(key);
  }
  const local = await window.airKicadModels?.read(model.path, model.sha256, model.size);
  if (local) {
    const bytes = Uint8Array.from(local).buffer;
    if (await verified(bytes, model)) return bytes;
  }
  if (!allowDownload) return null;
  const url = 'https://gitlab.com/api/v4/projects/21604637/repository/files/' +
    encodeURIComponent(model.path) + '/raw?ref=' + model.commit;
  const response = await fetch(url, { credentials: 'omit', referrerPolicy: 'no-referrer', redirect: 'error',
    signal: AbortSignal.timeout(90000) });
  if (!response.ok || !response.body) throw new Error('公式モデル取得エラー HTTP ' + response.status);
  const chunks: Uint8Array<ArrayBuffer>[] = [];
  const reader = response.body.getReader();
  let total = 0;
  for (;;) {
    const {done, value} = await reader.read();
    if (done) break;
    total += value.length;
    if (total > model.size) { await reader.cancel(); throw new Error('モデル容量が一致しません'); }
    chunks.push(Uint8Array.from(value));
  }
  const bytes = await new Blob(chunks).arrayBuffer();
  if (!(await verified(bytes, model))) throw new Error('モデルのSHA-256または容量が一致しません');
  await cache.put(key, new Response(bytes));
  return bytes;
}
