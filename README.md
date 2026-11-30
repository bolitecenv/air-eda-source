# AIR-eda ソース公開版

回路図とPCBを編集するローカル版です。プロジェクトと保存履歴はこのPCのSQLiteに保存します。

[ソース公開版の紹介ページ](https://bolitecenv.github.io/air-eda-source/)

## 起動

Rust（Cargo、rustup）とNode.js（npm）が必要です。最初のターミナルでAPIを起動します。

```sh
cd backend
cargo run --locked -p api-rs
```

別のターミナルで、ソースのルートからWebエディタを起動します。

```sh
rustup target add wasm32-unknown-unknown
cd frontend/web
npm ci
npm run dev
```

[プロジェクト一覧](http://127.0.0.1:5174/)から名前を入力して「新規作成」を選びます。「保存版を開く」からコメント付きの履歴を残せます。APIの既定ポートは18080、保存先は `backend/data-local/` です。別の場所に保存する場合は `AIR_EDA_DATA_DIR` を指定してください。Webの配布用ビルドは `frontend/web` で `npm run build` を実行します。

## 2段RCローパスフィルタを開く

[掲載サンプルをダウンロード](https://bolitecenv.github.io/air-eda-source/samples/rc-low-pass.air-eda.zip)し、ローカル版のプロジェクト一覧で「プロジェクトZIPを開く」からそのまま選択します。リポジトリ内の `docs/samples/rc-low-pass.air-eda.zip` も同じファイルです。開くたびに独立したプロジェクトが作成されます。

抵抗2個、コンデンサ2個、入出力コネクタ2個を搭載し、撮影後に確定したVOUT配線を含みます。シンボルとフットプリントは [KiCad Libraries](https://www.kicad.org/libraries/license/) からAIR-eda形式に変換し、プロジェクトに同梱しています。

## 金属探知機を開く

[紹介ページの金属探知機サンプル](https://bolitecenv.github.io/air-eda-source/#metal-detector)から空中基準と銅リングを5 mmに置いた条件のZIPをダウンロードし、それぞれ「プロジェクトZIPを開く」で読み込みます。回路図のシミュレーションで、150 kHzの受信電圧と位相を比較できます。[解析条件と結果](docs/samples/metal-detector/README.md)

## 高周波ローパスフィルターを開く

[2ポート解析サンプル](docs/samples/rf-low-pass/README.md)には、50 Ωの直線配線、1 GHzを狙ったフィルター、入出力の解析条件が入っています。2枚のS21を比較し、周波数ごとの電界をPCBに重ねられます。

## 動作検証

`frontend/web` で `npm ci` と `npx playwright install chromium` を実行後、ルートで `bash scripts/test-projects.sh` を実行します。API・WASM・Webをビルドし、一時データベースで基板を編集・保存して、API再起動後に内容と履歴を照合します。

## 利用条件

個人は自身のために、商用を含む利用・改変・再配布ができます。企業の商用利用には別途許諾が必要です。派生版を配布したりサービスとして提供したりする場合は、README やアプリの情報画面などで AIR-eda が元であることを示してください。このソース公開版の自作コードの利用条件は [LICENSE](LICENSE)、同梱フォントの出典と個別条件は [フォントのNOTICE](backend/stroke-text-rs/data/NOTICE.md) に記載しています。
