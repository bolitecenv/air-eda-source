/** User-facing failures shared by both browser compute engines. */
export function computeError(reason: 'unavailable' | 'timeout' | 'context' | 'version' = 'unavailable'): Error {
  const message = {
    unavailable: 'ブラウザーの計算機能を利用できません。操作をやり直して再試行してください。解消しない場合は画面を更新してください。',
    timeout: 'ブラウザーの計算が制限時間を超えました。対象範囲を減らして再試行してください。解消しない場合は画面を更新してください。',
    context: '計算データを取得できませんでした。接続を確認して再試行してください。解消しない場合は画面を更新してください。',
    version: '計算機能が更新されています。画面を更新してから再試行してください。',
  }[reason];
  return new Error(message);
}
