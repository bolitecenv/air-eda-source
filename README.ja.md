<div align="center">

<img src="logo/air-eda-mark.svg" alt="AIR-eda ロゴ" width="68" height="68" />

# AIR-eda

**AI nativeなEDA — OSS（ソース公開版）の Rust 製ローカル EDA**

[紹介ページ](https://bolitecenv.github.io/air-eda-source/) · [ドキュメント](https://bolitecenv.github.io/air-eda-source/docs/overview/) · [リリース](https://github.com/bolitecenv/air-eda-source/releases) · [English](README.md)

[![Status: Public Beta](https://img.shields.io/badge/status-public%20beta-1b4d3e?style=flat-square)](https://github.com/bolitecenv/air-eda-source/releases)
[![Built in Rust](https://img.shields.io/badge/built%20in-Rust%20%2B%20WASM-343e39?style=flat-square)](backend/Cargo.toml)
[![License: Source-Available](https://img.shields.io/badge/license-source--available-b4622a?style=flat-square)](LICENSE)

<br />

<img src="site/public/images/hero-pcb-2d.webp" alt="AIR-eda の4層 PCB レイアウト画面" width="960" />

</div>

---

**AIR-eda** は、階層回路図、多層 PCB、3D ビュー、SPICE 回路シミュレーション、DC・熱・3D 電磁界解析、DRC・JLCDFM チェック、3D STEP 出力をひとつのアプリに収めたローカル EDA です。外部ソルバーは不要で、オフラインで動き、設計データと保存履歴は手元の PC に残ります。

> **パブリックベータ（`v0.1.x`）**: 開発中のため、機能や保存形式は更新に伴って変わることがあります。プレビュー版のインストーラーは Windows 発行元署名と macOS Developer ID 公証を行っていません。

## 主な機能

- **AI 駆動回路設計（MCP）** — `air-eda-local` MCP サーバーとランタイムを同梱。Codex・Claude Code・Antigravity 等から回路編集、部品配置、自動配線、DRC/JLCDFM、3D STEP 出力まで直接実行できます。
- **内蔵 SPICE シミュレータ** — 回路図エディタからそのまま DC 動作点・DC スイープ・AC・過渡解析を実行（`circuit-sim-rs`）。
- **DC・熱・3D 電磁界解析** — IR ドロップ、定常温度分布、2ポート S パラメータ、遠方界放射をローカル計算（`emc-fdtd-rs`）し、PCB 上に重ね表示します。
- **DRC と JLCPCB DFM チェック** — リアルタイム DRC、JLCPCB 基準の近似 DFM チェック、Gerber と同一ジオメトリの製造プレビュー、Gerber / Drill / BOM / CPL 一括出力に対応。
- **他 CAD との協調動作（SolidCraft 等）** — 純 Rust のパラメトリック STEP 出力、機械制約データ（`.mech.json`）、MCP により 3D メカ CAD と基板・筐体を協調設計できます。
- **Rust 完結・ローカル保存** — 9つの Rust クレート＋WASM。外部ツール依存なしで動作し、SQLite 履歴と Git 向けフォルダ同期に対応。

| 3D ビュー（純 Rust STEP + KiCad 3D） | 内蔵 SPICE 回路シミュレーション |
| :---: | :---: |
| <img src="site/public/images/hero-pcb-3d.webp" alt="AIR-eda 3D ビュー" width="460" /> | <img src="site/public/images/circuit-sim-waveform.webp" alt="内蔵 SPICE の AC 掃引波形" width="460" /> |
| **JLCPCB DFM Check** | **他 CAD 協調（SolidCraft × AIR-eda）** |
| <img src="site/public/images/jlcdfm-check.webp" alt="JLCPCB DFM Check パネル" width="460" /> | <img src="site/public/images/solidcraft-collab.webp" alt="SolidCraft と AIR-eda の協調設計画面" width="460" /> |

## ダウンロード

### デスクトップ版（推奨）

[GitHub Releases](https://github.com/bolitecenv/air-eda-source/releases) から OS に合うインストーラーを取得してください。解析ソルバーと MCP ランタイムを同梱しており、オフライン動作とアプリ内アップデート（SHA-256 検証付き）に対応します。

| OS | インストーラー | 導入と起動 |
| --- | --- | --- |
| **macOS (Apple Silicon)** | `air-eda-desktop-macos-arm64.pkg` | PKG を実行し、アプリケーションから **AIR-eda** を起動 |
| **macOS (Intel)** | `air-eda-desktop-macos-x64.pkg` | PKG を実行し、アプリケーションから **AIR-eda** を起動 |
| **Windows x64** | `air-eda-desktop-windows-x64.exe` | 実行後、スタートメニューから **AIR-eda** を起動 |
| **Ubuntu 22.04 x64** | `air-eda-desktop-linux-x64.deb` | `sudo apt install ./air-eda-desktop-linux-x64.deb` |

<details>
<summary><strong>CLI / ブラウザ版</strong>（Rust・Node.js 不要）</summary>

起動すると既定ブラウザで `http://127.0.0.1:18080/` が開きます。デスクトップ版に切り替える際は `Ctrl+C` で終了してください。

**macOS (Apple Silicon)**
```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-arm64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

**macOS (Intel)**
```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-x64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

**Linux x64**
```sh
bash -o pipefail -c 'mkdir -p "$HOME/.local/opt/air-eda" && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-linux-x64.tar.gz" | tar -xzf - -C "$HOME/.local/opt/air-eda" --strip-components=1'
"$HOME/.local/opt/air-eda/air-eda"
```

**Windows x64 (PowerShell)**
```powershell
$zip = [IO.Path]::GetTempFileName(); try { Invoke-WebRequest -UseBasicParsing "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-windows-x64.zip" -OutFile $zip -ErrorAction Stop; tar.exe -xf $zip -C $env:LOCALAPPDATA; if ($LASTEXITCODE) { throw "tar failed ($LASTEXITCODE)" } } finally { Remove-Item -LiteralPath $zip -ErrorAction SilentlyContinue }
& "$env:LOCALAPPDATA\air-eda-windows-x64\air-eda.exe"
```

</details>

<details>
<summary><strong>ソースからビルドして起動</strong>（Rust + Node.js）</summary>

```sh
# Terminal 1: Rust API サーバー (http://127.0.0.1:18080)
cd backend
cargo run --locked -p api-rs
```

```sh
# Terminal 2: WASM + Web エディタ (http://127.0.0.1:5174)
rustup target add wasm32-unknown-unknown
cd frontend/web
npm ci
npm run dev
```

統合テスト：
```sh
cd frontend/web && npm ci && npx playwright install chromium
cd ../.. && bash scripts/test-projects.sh
```

</details>

データ保存先や環境変数（`AIR_EDA_DATA_DIR` / `AIR_EDA_API_PORT`）は [インストールと起動](https://bolitecenv.github.io/air-eda-source/docs/installation/) を参照してください。

## AI エージェントとの接続（MCP）

1. デスクトップ版 AIR-eda のメニューから **MCP → Codex 用の設定をコピー（TOML）**（他クライアントは **接続設定をコピー（JSON）**）を選びます。
2. `~/.codex/config.toml`（Windows は `%USERPROFILE%\.codex\config.toml`）に貼り付けて再起動します。
3. エージェントに「`air-eda-local` の `list_projects` を呼んで」と伝えるとローカルプロジェクトを操作できます。

詳細：[MCP 接続とエージェント設計](https://bolitecenv.github.io/air-eda-source/docs/ai-mcp/)

## Rust クレート構成

設計・配線・SPICE・FDTD・STEP 生成は [`backend/`](backend/Cargo.toml) の 9 クレートで構成されています。

| クレート | 役割 |
| --- | --- |
| `core-rs` | 回路図・PCB モデル、階層展開、ネットクラス、スタックアップ、ERC / DRC |
| `board-engine-rs` | PCB ジオメトリ、A* 自動配線、ベタ銅箔、Gerber / Drill 出力、STEP 生成 |
| `board-compute-rs` | WebAssembly（`wasm32-unknown-unknown`）ボード計算モジュール |
| `circuit-sim-rs` / `sim-netlist-rs` | 内蔵 SPICE シミュレータ（DC / AC / 過渡解析）とネットリスト抽出 |
| `emc-fdtd-rs` | 3D FDTD 電磁界、2ポート S パラメータ、遠方界、DC 電圧降下・熱解析 |
| `api-rs` | Axum / Tokio ローカル API、SQLite 履歴、Git 向けフォルダ同期 |
| `route-preview-rs` / `stroke-text-rs` | 45° 配線プレビューと Gerber / 3D 共通ストロークフォント描画 |

## サンプルと部品ライブラリー

- **サンプルプロジェクト**：[2段 RC ローパスフィルタ](https://bolitecenv.github.io/air-eda-source/samples/rc-low-pass.air-eda.zip)、[金属探知機](docs/samples/metal-detector/README.md)、[1 GHz マイクロストリップ・フィルタ](docs/samples/rf-low-pass/README.md)（[ブラウザ上で触れる 3D FDTD ビューア](https://bolitecenv.github.io/air-eda-source/#analysis)）。
- **KiCad 部品・3D STEP**：基本部品はオフライン同梱。全系列は [air-eda-libraries](https://github.com/bolitecenv/air-eda-libraries/releases) から一括取得でき、公式 STEP モデルは [kicad-packages3D](https://gitlab.com/kicad/libraries/kicad-packages3D) から SHA-256 検証付きでオンデマンド取得します。詳細：[部品ライブラリーと KiCad 連携](https://bolitecenv.github.io/air-eda-source/docs/libraries/)

## ドキュメント

詳しいガイドは **[bolitecenv.github.io/air-eda-source/docs/overview/](https://bolitecenv.github.io/air-eda-source/docs/overview/)** にまとめています。

- [クイックスタート](https://bolitecenv.github.io/air-eda-source/docs/quickstart/) · [回路図・PCB・3D ビュー](https://bolitecenv.github.io/air-eda-source/docs/editors/) · [ローカル保存・Git・クラウド同期](https://bolitecenv.github.io/air-eda-source/docs/workspace/)
- [回路シミュレーション (SPICE)](https://bolitecenv.github.io/air-eda-source/docs/circuit-simulation/) · [DC・熱・3D 電磁界解析 (FDTD)](https://bolitecenv.github.io/air-eda-source/docs/board-analysis/)
- [DRC・JLCDFM・製造データ出力](https://bolitecenv.github.io/air-eda-source/docs/drc-jlcdfm/) · [他 CAD との協調設計 (SolidCraft)](https://bolitecenv.github.io/air-eda-source/docs/cad-collaboration/)

## 利用条件

- **AIR-eda 本体コード**：[AIR-eda ソース公開版 利用許諾条件 1.0](LICENSE)。個人は自身のために商用を含めて無償で利用・改変・再配布できます。企業の商用利用には別途許諾が必要です。派生版の配布やサービス提供時は元が AIR-eda である旨を表示してください。
- **KiCad 由来部品・3D モデル**：**CC BY-SA 4.0（KiCad の設計例外付き）**（[NOTICE.txt](backend/api-rs/src/local/kicad/NOTICE.txt) · [LICENSE-KiCad.md](backend/api-rs/src/local/kicad/LICENSE-KiCad.md)）。
- **同梱フォント**：[backend/stroke-text-rs/data/NOTICE.md](backend/stroke-text-rs/data/NOTICE.md) を参照してください。
