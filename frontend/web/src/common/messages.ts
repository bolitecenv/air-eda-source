// Machine keys are stable. Keep legacy API strings at the boundary only.
import { localized } from './catalog';
import languages from '../locales/languages.json';
export const locales = languages;
export type Language = keyof typeof locales;
const messages = {
  zipCount: localized('messages.zipCount'),
  placement: localized('messages.placement'),
  gerber: localized('messages.gerber'),
  modelConvert: localized('messages.modelConvert'),
  stepConvert: localized('messages.stepConvert'),
  modelRef: localized('messages.modelRef'),
  modelSize: localized('messages.modelSize'),
  modelHash: localized('messages.modelHash'),
  desktop: localized('messages.desktop'),
  modelView: localized('messages.modelView'),
  catalogReload: localized('messages.catalogReload'),
  themeSave: localized('messages.themeSave'),
  themeLoad: localized('messages.themeLoad'),
  zipName: localized('messages.zipName'),
  snapshot: localized('messages.snapshot'),
  selectTeam: localized('messages.selectTeam'),
  computeVersion: localized('messages.computeVersion'),
  computeContext: localized('messages.computeContext'),
  computeTimeout: localized('messages.computeTimeout'),
  computeUnavailable: localized('messages.computeUnavailable'),
  language: localized('messages.language'),
  auth: localized('messages.auth'),
  expired: localized('messages.expired'),
  forbidden: localized('messages.forbidden'),
  missing: localized('messages.missing'),
  conflict: localized('messages.conflict'),
  tooLarge: localized('messages.tooLarge'),
  busy: localized('messages.busy'),
  server: localized('messages.server'),
  failed: localized('messages.failed'),
  network: localized('messages.network'),
  zipSize: localized('messages.zipSize'),
  expanded: localized('messages.expanded'),
  entries: localized('messages.entries'),
  duplicate: localized('messages.duplicate'),
  format: localized('messages.format'),
  archiveFields: localized('messages.archiveFields'),
  archiveLock: localized('messages.archiveLock'),
  archiveCanonical: localized('messages.archiveCanonical'),
  package: localized('messages.package'),
  files: localized('messages.files'),
  top: localized('messages.top'),
  folders: localized('messages.folders'),
  sheets: localized('messages.sheets'),
  stale: localized('messages.stale'),
  preview: localized('messages.preview'),
  importFailed: localized('messages.importFailed'),
  folderFailed: localized('messages.folderFailed'),
};
type Key = keyof typeof messages;
export function translate(language: Language, key: Key) {
  return messages[key][language];
}

const legacy = new Map<string, Key>([
  [messages.zipCount.ja, 'zipCount'],
  [messages.placement.ja, 'placement'],
  [messages.gerber.ja, 'gerber'],
  [messages.modelConvert.ja, 'modelConvert'],
  [messages.stepConvert.ja, 'stepConvert'],
  [messages.modelRef.ja, 'modelRef'],
  [messages.modelSize.ja, 'modelSize'],
  [messages.modelHash.ja, 'modelHash'],
  [messages.desktop.ja, 'desktop'],
  [messages.modelView.ja, 'modelView'],
  [messages.catalogReload.ja, 'catalogReload'],
  [messages.themeSave.ja, 'themeSave'],
  [messages.themeLoad.ja, 'themeLoad'],
  [messages.zipName.ja, 'zipName'],
  [messages.snapshot.ja, 'snapshot'],
  [messages.selectTeam.ja, 'selectTeam'],
  [messages.computeVersion.ja, 'computeVersion'],
  [messages.computeContext.ja, 'computeContext'],
  [messages.computeTimeout.ja, 'computeTimeout'],
  [messages.computeUnavailable.ja, 'computeUnavailable'],
  ['Failed to fetch', 'network'],
  ['NetworkError when attempting to fetch resource.', 'network'],
  ['Load failed', 'network'],
  ['ログインしてください。', 'auth'],
  ['クラウドへ公開するにはログインしてください。', 'auth'],
  ['クラウドから同期するにはログインしてください。', 'auth'],
  ['ログインの有効期限が切れました。もう一度ログインしてください。', 'expired'],
  ['archive exceeds 64 MiB', 'zipSize'],
  ['取り込みファイルは 64 MiB 以下にしてください。', 'zipSize'],
  ['取り込みファイルは64 MiB以下にしてください。', 'zipSize'],
  ['expanded archive exceeds 64 MiB', 'expanded'],
  ['too many archive entries', 'entries'],
  ['duplicate archive entry', 'duplicate'],
  ['Unsupported project fields. Update the receiving app or cloud server.', 'archiveFields'],
  ['Project library lock does not match the bundled definitions.', 'archiveLock'],
  ['Project package is not canonical.', 'archiveCanonical'],
  ['unsupported project format/version', 'format'],
  ['noncanonical or inconsistent project package (including library lock)', 'package'],
  ['unexpected or unlisted project files', 'files'],
  ['top module is missing', 'top'],
  ['Use unique, non-empty folder names of up to 80 characters', 'folders'],
  ['Unknown, repeated or top-level sheet ID', 'sheets'],
  ['Include each non-root sheet exactly once', 'sheets'],
  ['Sheet list changed. Reload before reorganizing.', 'stale'],
  ['Stale or unsafe schematic preview; inspect again', 'preview'],
  ['ZIP のインポートに失敗しました', 'importFailed'],
  ['フォルダを開けませんでした', 'folderFailed'],
]);
const statuses = new Map<number, Key>([
  [401, 'expired'],
  [403, 'forbidden'],
  [404, 'missing'],
  [409, 'conflict'],
  [413, 'tooLarge'],
  [429, 'busy'],
  [503, 'busy'],
]);
export function isAuthFailure(raw: string) {
  const key = legacy.get(raw);
  return key === 'auth' || key === 'expired' || raw === 'HTTP 401';
}
export function describeFailure(language: Language, error: unknown) {
  return errorText(language, error instanceof Error ? error.message : String(error));
}

export function errorText(language: Language, raw: string) {
  const message = raw.replace(/^Error invoking remote method '[^']+': Error: /, '');
  const key = legacy.get(message);
  if (key) return translate(language, key);
  const http = /^HTTP (\d{3})$/.exec(message);
  if (!http) return message;
  const status = Number(http[1]);
  return translate(language, statuses.get(status) ?? (status >= 500 ? 'server' : 'failed')) + ' (' + message + ')';
}
