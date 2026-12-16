# AIR-EDA の表示言語

設定画面で日本語、英語、简体中文（zh-CN）、繁體中文（zh-TW）を選べます。ブラウザは `air-eda.language` に保存し、同じオリジンの別タブにも反映します。デスクトップ版はアプリのユーザーデータに `display-language` を保存するので、起動ポートが変わっても設定を引き継ぎます。初回のエディターは日本語、設定未保存でエディターの起動前に限りネイティブメニューはOSの言語を参照します。

## 実装と翻訳

- `frontend/web/src/locales/languages.json` に言語コードと自称を登録します。エディターの言語型と設定の選択肢はこの一覧から生成します。
- `frontend/web/src/locales/<言語コード>.json` に言語ごとの表示文を置きます。簡体字と繁体字は独立した辞書です。翻訳はビルドに含まれ、実行時に翻訳サービスを呼び出しません。中国語の初稿にはローカルのArgos英中モデルとOpenCCを使用し、設計用語、診断、主要操作などを調整しました。全訳の母語話者による校閲は未実施です。
- `common/catalog.ts` に辞書を登録します。Reactでは `const t = useText()` として `t('ui.routeAnchor', netName)` のように使います。文中の可変部分は `{0}`、`{1}` と記述し、訳文ごとに引数の順番を変更できます。固定ラベルには `useLabel()` も利用できます。
- 選択肢やツールチップには、値と表示キーを分けて持たせます。例えばピン種別の保存値は `power_in`、表示キーは `library.pinType.power_in` です。動的に組み立てるキーは `src/common/dynamicMessages.test.ts` で列挙値ごとに辞書との対応を確認します。
- 保持した通知を表示中に再翻訳する場合は `useLocalizedMessage()` と `localized()` を組み合わせます。エラーは元の情報を保持し、`common/messages.ts` のコードや既知のAPIメッセージに照合します。プロジェクト名、ネット名、部品名、ファイルパス、単位、機械用IDを翻訳対象に含めないでください。
- `desktop/menus.json` はElectronのメニューとダイアログの辞書です。エディターと同じ言語コードを使います。追加言語では `desktop/main.cjs` の初回OS言語判定と `common/catalog.ts` の辞書登録・通知生成も確認してください。OS側のボタンやネイティブのダイアログ部品はOSの言語設定に従います。

## 診断

ERC、DRC、DFM、PCBAは元のコード・数値・重要度を保持します。現在のAPIの英文に対する互換処理は `common/diagnosticCatalog.ts` と `common/diagnostics.ts` にあります。診断コードと英文の固定部分を照合し、可変部分を抽出して `diagnosis.*` のキーで訳文を選びます。診断には1始まりの `$1`、`$2` を使います。未知のコードや文型は原文を残します。製造判定やAPI出力の分類に翻訳文を使わないでください。

項目名は `label.*` と `check.*`、説明や対処方法は `description.*` と `hint.*`、製造比較は `dfm.*` と `dfmNote.*` を使います。レポート原文を変更する際は互換処理とテストも更新します。将来はサーバーから文型IDと構造化された引数を受け取ると英文への依存を減らせます。

## 検証

`frontend/web` から以下を実行します。最後の2つはローカル開発サーバーが必要です。プロジェクトID、ポート、画面保存先は検証環境に合わせて変更します。

```sh
npm run check:i18n
npm run audit:i18n
npx tsc -p tsconfig.oss.json
npx vitest run
node scripts/check-language.mjs http://127.0.0.1:5199/
node scripts/check-board-languages.mjs 'http://127.0.0.1:5199/?project=m9folders' /tmp/m9-locale-check
```

CIでは辞書のキー差分、空欄、文字種、差し込み変数、診断の値保持を検査します。静的検査だけでは訳の自然さや意味の正確さを保証できません。ブラウザテストでは別タブからの切り替え、再読み込み、ZIP取り込み失敗の再表示を検査します。実基板テストではモジュールがある回路図とPCBのコピーを対象に、ERC、DRC、JLCPCB DFM、PCBAを開いて各言語で確認し、回路図・基板・設計ルールのハッシュを比較します。スクリーンショット出力先は省略できます。配布版のメニュー検査は `scripts/check-desktop.mjs` に含まれます。
