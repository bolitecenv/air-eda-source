# AIR-eda ソース公開版

[English](README.md)

回路図とPCBを編集するローカル版です。プロジェクトと保存履歴はこのPCのSQLiteに保存します。

[ソース公開版の紹介ページ](https://bolitecenv.github.io/air-eda-source/)

## AIR-eda デスクトップ版

[GitHub Releases のデスクトッププレビュー版](https://github.com/bolitecenv/air-eda-source/releases) から、PC に合うインストーラーを選びます。起動すると専用ウィンドウで回路図と PCB を編集できます。インストール後はオフラインで利用できます。

| OS | インストーラー | インストールと起動 |
| --- | --- | --- |
| Windows x64 | `air-eda-desktop-windows-x64.exe` | インストーラーを実行し、スタートメニューから **AIR-eda** を開きます。 |
| macOS Apple Silicon | `air-eda-desktop-macos-arm64.pkg` | PKGを実行し、アプリケーションから AIR-eda を開きます。 |
| macOS Intel | `air-eda-desktop-macos-x64.pkg` | PKGを実行し、アプリケーションから AIR-eda を開きます。 |
| Ubuntu 22.04 x64 | `air-eda-desktop-linux-x64.deb` | ダウンロード先で `sudo apt install ./air-eda-desktop-linux-x64.deb` を実行し、アプリ一覧から **AIR-eda** を開きます。 |

ブラウザ版を使っている場合は、Ctrl+C で終了してからデスクトップ版を起動してください。両方で同じプロジェクトと保存履歴を使えます。最後のウィンドウを閉じるとローカルサーバーも終了します。プレビュー版は Windows の発行元署名と macOS の Developer ID による公証を行っていません。

### 基板を解析する

ローカルプロジェクトの **解析** で DC電流・電圧降下、熱・DC損失、電磁解析のいずれかを選び、条件を設定して **解析する** を押します。同梱の計算プログラムがこのPCで自動起動します。計算中はアプリを開いておいてください。保存された結果は **解析結果** から再表示できます。Web版から実行する場合は、先に計算を担当するPCを接続します。

### アプリ内で更新する

旧版からの初回移行はインストーラーを一度実行します。Mac の PKG は `/Applications/AIR-eda.app` を更新します。「AIR-eda について」で起動場所を確認できます。ユーザーのアプリケーションフォルダに旧版がある場合は、一覧を確認して退避し、元の場所から新版を開くようにできます。

起動時に GitHub Releases を確認します。ホームの「AIR-eda について」またはメニューの「AIR-eda 更新」で安定版・プレビュー版を選び、「アップデートを確認」を押します。新版をダウンロードしたら、設計を保存してホームに戻り、「終了して更新する」を選んでください。アプリは SHA-256 を検証して OS のインストーラーを開きます。インストール後も、同じプロジェクトと MCP 設定を使えます。

### デスクトップと Web で同じ設計を使う

**このPC** から前回の設計を開く、新規作成する、RC 回路のサンプルを試す、ZIP を開くことができます。オフラインでも使用できます。KiCad の部品管理は **部品ライブラリー** にあります。

デスクトップ版のプロジェクト画面左下にある **ログイン** を選び、ブラウザーでログインして **マイクラウドに保存** を押すと、自分専用の非公開プロジェクトができます。非公開保存には Web 側のプランと利用枠が適用されます。**Webで開く** から編集し、PC に戻って **更新を取り込む** と続けられます。PC での編集は **変更を送る** で送信します。受信側が前回から変更されている場合は更新を止めます。**マイクラウド → このPCにコピー** で別の設計として開き、内容を確認できます。

**公開する** では、確認後に現在の設計と使用部品を含む公開コピーを作成します。他の人は **公開プロジェクト → このPCにコピー** で取り込めます。公開元の作者とリンクは PC に記録されます。クラウド上の既存設計を更新するには、デスクトップ転送に対応する Web サービスが必要です。

### Codex からデスクトップ版に接続する

1. **MCP** メニューのあるデスクトッププレビュー版をインストールし、AIR-eda を開いて **MCP → Codex 用の設定をコピー（TOML）** を選びます。
2. Codex のユーザー設定（macOS・Linux は `~/.codex/config.toml`、Windows は `%USERPROFILE%\.codex\config.toml`）に貼り付け、Codex を再起動します。以前の `air-eda-local` の設定がある場合は置き換えてください。
3. AIR-eda を開いたまま、Codex に「`air-eda-local` の `list_projects` を呼んで」と頼むと、エディタと同じローカルプロジェクトを取得できます。

Codex がアプリ同梱のランタイムで MCP プロセスを起動し、標準入出力で通信します。利用者による Node.js のインストールやサーバーの別途起動は不要です。アプリの場所や API ポートを変更した場合は設定をコピーし直してください。他の stdio 対応クライアント用には **MCP → 接続設定をコピー（JSON）** を使えます。

## GitHub Releases からインストールして起動する

ブラウザ版を使う場合は、使用中の OS と CPU を選び、最初のコマンドで最新版をインストールします。次のコマンドで起動できます。Rust、Node.js、管理者権限は不要です。更新時は起動中のサーバーを Ctrl+C で終了してから、インストールコマンドをもう一度実行してください。

### Windows x64 (PowerShell)

インストール

```powershell
$zip = [IO.Path]::GetTempFileName(); try { Invoke-WebRequest -UseBasicParsing "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-windows-x64.zip" -OutFile $zip -ErrorAction Stop; tar.exe -xf $zip -C $env:LOCALAPPDATA; if ($LASTEXITCODE) { throw "tar failed ($LASTEXITCODE)" } } finally { Remove-Item -LiteralPath $zip -ErrorAction SilentlyContinue }
```

起動

```powershell
& "$env:LOCALAPPDATA\air-eda-windows-x64\air-eda.exe"
```

### Linux x64

インストール

```sh
bash -o pipefail -c 'mkdir -p "$HOME/.local/opt/air-eda" && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-linux-x64.tar.gz" | tar -xzf - -C "$HOME/.local/opt/air-eda" --strip-components=1'
```

起動

```sh
"$HOME/.local/opt/air-eda/air-eda"
```

### macOS (Apple Silicon)

インストール

```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-arm64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
```

起動

```sh
"$HOME/.local/opt/air-eda/air-eda"
```

### macOS (Intel)

インストール

```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-x64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
```

起動

```sh
"$HOME/.local/opt/air-eda/air-eda"
```

### エディタを開く

起動すると既定のブラウザでエディタが開きます。自動で開かない場合は、ターミナルに表示された URL（既定は `http://127.0.0.1:18080/`）を開いてください。編集中はターミナルを開いたままにします。Ctrl+C で終了できます。[配布ファイルと SHA-256](https://github.com/bolitecenv/air-eda-source/releases/latest)

データの保存先は Windows が `%LOCALAPPDATA%\AIR-eda`、macOS が `~/Library/Application Support/AIR-eda`、Linux が `$XDG_DATA_HOME/AIR-eda`（通常は `~/.local/share/AIR-eda`）です。実行ファイルを更新してもプロジェクトと保存履歴を引き継げます。既存のローカル版のデータを開く場合は、そのディレクトリを `AIR_EDA_DATA_DIR` で指定します。`--no-browser` でブラウザの自動起動を止められます。ポート（既定は 18080）は `AIR_EDA_API_PORT` で変更できます。

## 部品ライブラリー

新規プロジェクトでも、抵抗・コンデンサ・LED（0603／メートル法1608）と2ピンの垂直ピンヘッダー（2.54 mmピッチ）をオフラインで使えます。回路図の「部品を追加」から `Device:R`、`Device:C`、`Device:LED`、`Connector_Generic:Conn_01x02` で検索してください。それぞれに PCB フットプリントを割り当てています。

管理画面の **シンボル・フットプリント・3Dモデル** で種類を切り替えられます。3Dモデルはファイル名や対応フットプリントで探し、STEP形状を回転・拡大して確認できます。KiCad公式ファイルは必要なときに取得します。外部ファイルの参照のみが記録されている場合は、そのパスを表示します。

ホームの **部品ライブラリー** を開きます。**このPC** には取り込み済みのKiCad系列、基本部品、自作部品、単独のフットプリントも表示されます。系列を選ぶか、名前・部品IDで検索して、シンボルとフットプリントを確認できます。PCアプリの **AIR-edaサーバー** では接続先の閲覧権限で一覧を取得します。部品または系列を選ぶと依存するフットプリントも含めてこのPCとの差分を表示します。「差分あり」は変更項目を開いて確認し、明示的に更新できます。**プロジェクト内** からはZIPなどに固定された定義を選んでこのPCに追加できます。取り込み後も保存済みのプロジェクトは元の定義を使用します。

初回起動時に **air-eda-libraries** の基本部品とDevice系列をオフラインで自動取り込みします。ホームの **部品ライブラリー → このPC → AIR EDAから一括ダウンロード** で、未取得のシンボルとフットプリントの全系列を追加できます。中断した場合は同じボタンで続きから取得できます。個別に選ぶ場合は **ライブラリーを追加** を開きます。GitHub ReleasesのZIPをSHA-256で検証し、シンボルと対応フットプリントを取り込みます。既存の定義は保持します。**配布カタログを更新** で新しい互換版を確認できます。各ZIPには原本・出典・ライセンスを同梱しています。公式STEPは必要なときにKiCadから取得します。[配布リポジトリ](https://github.com/bolitecenv/air-eda-libraries/releases)

PCB エディタで **3D** を開くと、不足している KiCad モデルの種類数と取得容量が表示されます。**この基板のモデルを取得** を押すと、配置済みの部品に必要なモデルだけ取得します。**今回はスキップ** を選ぶと部品の外形で作業を続けられます。次の基板でも自動取得するには **今後は必要なモデルを自動取得** を有効にします。PC 版ではインストール済みの KiCad も検索します。[KiCad 公式リポジトリ](https://gitlab.com/kicad/libraries/kicad-packages3D) から直接取得したモデルは SHA-256 を検証し、同じブラウザーや PC アプリでオフラインでも再利用できます。プロジェクト ZIP にはリビジョン、パス、SHA-256、配置情報が入り、共有先でも同じ版を取得できます。

KiCad 由来の部品データとその変換版には、**CC BY-SA 4.0 と KiCad の設計例外**が適用されます。AIR-eda アプリ本体の利用条件は別に定めています。ライセンス本文はプロジェクト画面からオフラインでも取得できます。[帰属表示・原典](backend/api-rs/src/local/kicad/NOTICE.txt)・[KiCad のライセンスと設計例外](backend/api-rs/src/local/kicad/LICENSE-KiCad.md)

## ソースから起動する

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
