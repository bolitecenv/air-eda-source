// Machine keys are stable. Keep legacy API strings at the boundary only.
export const locales = { ja: '日本語', en: 'English' } as const;
export type Language = keyof typeof locales;
type Translation = Record<Language, string>;

const messages = {
  zipCount: { ja: 'ZIPのファイル数が上限を超えています。', en: 'The ZIP archive contains too many files.' },
  placement: { ja: '適用候補を取得できませんでした', en: 'No applicable proposal was found.' },
  gerber: { ja: 'Gerber ファイルが生成されませんでした。', en: 'No Gerber files were generated.' },
  modelConvert: { ja: '3Dモデル変換に失敗しました。', en: 'Could not convert the 3D model.' },
  stepConvert: { ja: '公式STEPを変換できません', en: 'Could not convert the official STEP model.' },
  modelRef: { ja: '公式モデルの参照情報が無効です', en: 'Invalid official model reference.' },
  modelSize: { ja: 'モデル容量が一致しません', en: 'The model size does not match.' },
  modelHash: { ja: 'モデルのSHA-256または容量が一致しません', en: 'The model checksum or size does not match.' },
  desktop: { ja: 'デスクトップ版で開いてください。', en: 'Open in the desktop app.' },
  modelView: { ja: 'STEPの形状を表示できません。', en: 'Cannot display the STEP geometry.' },
  catalogReload: { ja: '一覧が変わったか、サーバーが分割取得に未対応です。再読み込みしてください。', en: 'The catalog changed or the server does not support pagination. Reload the list.' },
  themeSave: { ja: '配色を保存できませんでした。もう一度お試しください。', en: 'Could not save the color theme. Try again.' },
  themeLoad: { ja: '配色設定を読み込めませんでした。', en: 'Could not load the color theme.' },
  zipName: { ja: '不正な出力ファイル名です。', en: 'Invalid output file name.' },
  snapshot: { ja: 'サーバーがプロジェクトを返しませんでした', en: 'The server did not return a project.' },
  selectTeam: { ja: 'チームを選択してください。', en: 'Select a team.' },
  computeVersion: {
    ja: '計算機能が更新されています。画面を更新してから再試行してください。',
    en: 'The computation engine has changed. Reload the page and try again.',
  },
  computeContext: {
    ja: '計算データを取得できませんでした。接続を確認して再試行してください。解消しない場合は画面を更新してください。',
    en: 'Could not load computation data. Check your connection and retry. If the problem persists, reload the page.',
  },
  computeTimeout: {
    ja: 'ブラウザーの計算が制限時間を超えました。対象範囲を減らして再試行してください。解消しない場合は画面を更新してください。',
    en: 'Browser computation timed out. Reduce the area and try again. If the problem persists, reload the page.',
  },
  computeUnavailable: {
    ja: 'ブラウザーの計算機能を利用できません。操作をやり直して再試行してください。解消しない場合は画面を更新してください。',
    en: 'Browser computation is unavailable. Retry the operation. If the problem persists, reload the page.',
  },
  language: { ja: '表示言語', en: 'Display language' },
  auth: { ja: 'ログインしてください。', en: 'Sign in to continue.' },
  expired: {
    ja: 'ログインの有効期限が切れました。もう一度ログインしてください。',
    en: 'Your session has expired. Sign in again.',
  },
  forbidden: { ja: 'この操作を行う権限がありません。', en: 'You do not have permission to do this.' },
  missing: { ja: '指定したデータが見つかりません。', en: 'The requested data was not found.' },
  conflict: {
    ja: '他の変更があります。最新の内容を確認してからやり直してください。',
    en: 'The data has changed. Review the latest version and try again.',
  },
  tooLarge: { ja: '送信するデータが大きすぎます。', en: 'The upload is too large.' },
  busy: { ja: 'しばらく待ってから再試行してください。', en: 'Please wait a moment and try again.' },
  server: { ja: 'サーバーでエラーが発生しました。', en: 'The server encountered an error.' },
  failed: { ja: 'リクエストに失敗しました。', en: 'The request failed.' },
  network: {
    ja: 'サーバーに接続できません。接続を確認して再試行してください。',
    en: 'Cannot reach the server. Check your connection and try again.',
  },
  zipSize: {
    ja: '取り込みファイルは64 MiB以下にしてください。',
    en: 'Select a project archive of 64 MiB or less.',
  },
  expanded: { ja: '展開後の容量が64 MiBを超えています。', en: 'The extracted project exceeds 64 MiB.' },
  entries: { ja: 'ZIPのファイル数が上限を超えています。', en: 'The ZIP archive contains too many files.' },
  duplicate: { ja: 'ZIP内に同じ名前のファイルが複数あります。', en: 'The ZIP contains duplicate file names.' },
  format: {
    ja: 'このプロジェクトの形式またはバージョンには対応していません。',
    en: 'This project format or version is not supported.',
  },
  package: {
    ja: 'プロジェクトの内容またはライブラリの固定情報に不整合があります。元のプロジェクトからZIPを再出力してください。',
    en: 'The project package or library lock is inconsistent. Export a new ZIP from the original project.',
  },
  files: {
    ja: 'プロジェクトのファイル一覧とZIPの内容が一致しません。',
    en: 'The ZIP contents do not match the project file list.',
  },
  top: { ja: '最上位の回路図が見つかりません。', en: 'The top-level schematic is missing.' },
  folders: {
    ja: 'フォルダ名は前後に空白を含めず、重複しない1〜80文字で入力してください。',
    en: 'Use a unique folder name of 1–80 characters without leading or trailing spaces.',
  },
  sheets: {
    ja: '最上位以外の各シートを1回ずつ指定してください。',
    en: 'Include every non-root sheet exactly once.',
  },
  stale: {
    ja: 'シート一覧が変わりました。最新の一覧でやり直してください。',
    en: 'The sheet list changed. Try again with the latest list.',
  },
  preview: {
    ja: '配置案が古いか、安全に適用できません。もう一度プレビューしてください。',
    en: 'The layout preview is outdated or unsafe to apply. Preview again.',
  },
  importFailed: { ja: 'ZIPのインポートに失敗しました。', en: 'Could not import the ZIP archive.' },
  folderFailed: { ja: 'フォルダを開けませんでした。', en: 'Could not open the folder.' },
} satisfies Record<string, Translation>;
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
