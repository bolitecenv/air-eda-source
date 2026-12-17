<div align="center">

<img src="logo/air-eda-mark.svg" alt="AIR-eda ロゴ" width="68" height="68" />

# AIR-eda

**AI とつくる回路と基板 — Rust 製のオープンソース・ローカル EDA**

[紹介ページ](https://bolitecenv.github.io/air-eda-source/) · [ドキュメント](https://bolitecenv.github.io/air-eda-source/docs/overview/) · [リリース](https://github.com/bolitecenv/air-eda-source/releases) · [English](README.md)

[![Status: Stable](https://img.shields.io/badge/status-stable-1b4d3e?style=flat-square)](https://github.com/bolitecenv/air-eda-source/releases)
[![Built in Rust](https://img.shields.io/badge/built%20in-Rust%20%2B%20WASM-343e39?style=flat-square)](backend/Cargo.toml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-247452?style=flat-square)](LICENSE)

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-bolitecenv-air-eda-source-af73ff87/badge.svg)](https://www.tensorblock.co/mcp/servers/github-bolitecenv-air-eda-source-af73ff87)

**[QRB2210 SMARC Board のデモを見る](https://bolitecenv.github.io/air-eda-source/#hero-showcase)**

<a href="https://bolitecenv.github.io/air-eda-source/#hero-showcase"><img src="site/public/images/qrb-board.webp" alt="AIR-eda で 8 層の QRB2210 SMARC Board を設計する動画" width="820" /></a>

</div>

AIR-eda は、回路図の作成から多層基板の配線、3D 表示、製造データの出力までをひとつのアプリで行えるローカル EDA です。SPICE 回路シミュレーション、DC・熱・3D FDTD 電磁界解析はオフラインで実行でき、設計データと編集履歴は手元の PC に残ります。

> **安定版（`v0.2.0`）** — 機能や保存形式は変わることがあります。macOS 版は Developer ID 署名・公証済みですが、Windows 版インストーラーは未署名です。

## QRB2210 SMARC Board の設計例

18 枚の回路図シートと 8 層の基板を使った操作例です。各動画には英語ナレーションと英語字幕が入っています。

| 動画 | 時間 | 見どころ |
| --- | ---: | --- |
| [ボード紹介](https://bolitecenv.github.io/air-eda-source/videos/qrb-overview.mp4) | 0:40 | 階層回路図から銅箔層の切り替え、3D 表示まで |
| [回路図・ERC・履歴](https://bolitecenv.github.io/air-eda-source/videos/qrb-schematic.mp4) | 1:32 | リセット回路へのコンデンサの仮配置、配線、電気的ルールの確認、復元 |
| [PCB 編集・製造出力](https://bolitecenv.github.io/air-eda-source/videos/qrb-board.mp4) | 1:59 | 配線設定、DRC、DFM、PCBA、Gerber・ドリル・BOM・部品配置表の出力 |

### 履歴から配線を戻す

[履歴と復元の実演（1:01〜）](https://bolitecenv.github.io/air-eda-source/videos/qrb-schematic.mp4#t=61.5)では、撮影用コピーに配置したコンデンサを残し、後から追加した 2 本の配線を戻します。

1. 画面下の **履歴** でアイコンを選び、**内訳** から 2 件の接続変更を確認します。
2. **この変更の前へ** を選び、対象範囲を確認します。選択した時点より後の手動編集や API による変更も対象です。
3. **この状態へ戻す** を選びます。復元操作も履歴に残るので、その直前に戻すと 2 本の配線が復活します。

## 設計と検証

- **[階層回路図](https://bolitecenv.github.io/air-eda-source/docs/editors/)** — シート一覧を左側に固定し、部品番号で検索できます。回路図の整理案を反映する前に現在の配置と比較できます。v0.2.0 では編集時に階層バスのビット選択と PCB のネット割り当てを保持します。
- **[PCB とシルク画像](https://bolitecenv.github.io/air-eda-source/docs/editors/)** — 配線の曲げ半径を調整し、基板の表裏に画像を配置できます。[シルク画像の手順](docs/pcb-silkscreen-artwork.md)も参照してください。カラー印刷は 2 層・4 層の対応基板で EasyEDA Pro に転送でき、6 層以上はプレビューのみです。
- **[製造・実装チェック](https://bolitecenv.github.io/air-eda-source/docs/drc-jlcdfm/)** — DRC では設計ルール、DFM では JLCPCB の基準を近似した条件、PCBA では部品の向きやペースト開口を確認します。製造 ZIP と、BOM・部品配置表の CSV は別々に出力します。
- **[AI 連携と履歴](https://bolitecenv.github.io/air-eda-source/docs/workspace/)** — **追従** で AI が編集した箇所に移動できます。[複数の MCP 接続](docs/parallel-design.md)で基板やネットを分担し、変更内容と競合を確認してから統合できます。

## アーキテクチャ

<img src="site/public/diagrams/architecture-ja.svg" alt="AIR-eda 純 Rust アーキテクチャ図" width="960" />

## 画面イメージ

| 3D ビュー（純 Rust STEP + KiCad 3D） | 内蔵 SPICE 回路シミュレーション |
| :---: | :---: |
| <img src="site/public/images/hero-pcb-3d.webp" alt="AIR-eda 3D ビュー" width="460" /> | <img src="site/public/images/circuit-sim-waveform.webp" alt="内蔵 SPICE の AC 掃引波形" width="460" /> |
| **PCB エディタ** | **作業履歴** |
| <img src="site/public/images/hero-pcb-2d.webp" alt="PCB レイアウト" width="460" /> | <img src="site/public/images/qrb-history.webp" alt="リセット回路の配線変更履歴" width="460" /> |
| **JLCPCB DFM Check** | **他 CAD 協調（SolidCraft × AIR-eda）** |
| <img src="site/public/images/jlcdfm-check.webp" alt="JLCPCB DFM Check" width="460" /> | <img src="site/public/images/solidcraft-collab.webp" alt="SolidCraft と AIR-eda の協調設計" width="460" /> |

## AI 駆動・他 CAD 協調フロー（MCP）

<img src="site/public/diagrams/workflow-ja.svg" alt="AI 駆動の ECAD・MCAD 協調設計ループ" width="960" />

1. デスクトップ版のメニューから **MCP → Codex 用の設定をコピー（TOML）**（他クライアントは **接続設定をコピー（JSON）**）を選択。
2. `~/.codex/config.toml`（Windows は `%USERPROFILE%\.codex\config.toml`）に貼り付けて再起動。
3. エージェントに「`air-eda-local` の `list_projects` を呼んで」と指示。([MCP 接続ガイド →](https://bolitecenv.github.io/air-eda-source/docs/ai-mcp/))

[GUI と MCP の機能比較・PCB 文字の操作例](docs/gui-mcp-parity.md) · [公開ツール一覧](docs/gui-mcp-inventory.md)

[複数の MCP 接続による並列基板設計](docs/parallel-design.md) · [Agent Skill](mcp-server/skills/air-eda-parallel-design/SKILL.md)

## ダウンロード

解析ソルバーと MCP ランタイム同梱のデスクトップ版を **[GitHub Releases](https://github.com/bolitecenv/air-eda-source/releases)** から入手できます。

| OS | インストーラー | 起動方法 |
| --- | --- | --- |
| **macOS** | `air-eda-desktop-macos-arm64.pkg` / `x64.pkg` | PKG 実行 → アプリケーションから起動 |
| **Windows** | `air-eda-desktop-windows-x64.exe` | 実行後、スタートメニューから起動 |
| **Linux** | `air-eda-desktop-linux-x64.deb` | `sudo apt install ./air-eda-desktop-linux-x64.deb` |

<details>
<summary>CLI / ブラウザ版（Rust・Node.js 不要）</summary>

起動すると既定ブラウザで `http://127.0.0.1:18080/` が開きます。デスクトップ版に切り替える前に `Ctrl+C` で終了してください。

```sh
# macOS (Apple Silicon)
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-arm64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

```sh
# Linux x64
bash -o pipefail -c 'mkdir -p "$HOME/.local/opt/air-eda" && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-linux-x64.tar.gz" | tar -xzf - -C "$HOME/.local/opt/air-eda" --strip-components=1'
"$HOME/.local/opt/air-eda/air-eda"
```

```powershell
# Windows x64 (PowerShell)
$zip = [IO.Path]::GetTempFileName(); try { Invoke-WebRequest -UseBasicParsing "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-windows-x64.zip" -OutFile $zip -ErrorAction Stop; tar.exe -xf $zip -C $env:LOCALAPPDATA; if ($LASTEXITCODE) { throw "tar failed ($LASTEXITCODE)" } } finally { Remove-Item -LiteralPath $zip -ErrorAction SilentlyContinue }
& "$env:LOCALAPPDATA\air-eda-windows-x64\air-eda.exe"
```

</details>

<details>
<summary>ソースからビルドして起動（Rust + Node.js）</summary>

```sh
# Terminal 1: API (127.0.0.1:18080)
cd backend && cargo run --locked -p api-rs

# Terminal 2: WASM + Web UI (127.0.0.1:5174)
rustup target add wasm32-unknown-unknown
cd frontend/web && npm ci && npm run dev

# 統合テスト
bash scripts/test-projects.sh
```

</details>

## ドキュメント・サンプル

| カテゴリ | リンク |
| --- | --- |
| **はじめに** | [概要](https://bolitecenv.github.io/air-eda-source/docs/overview/) · [インストール](https://bolitecenv.github.io/air-eda-source/docs/installation/) · [クイックスタート](https://bolitecenv.github.io/air-eda-source/docs/quickstart/) |
| **設計・部品** | [回路図 / PCB / 3D](https://bolitecenv.github.io/air-eda-source/docs/editors/) · [KiCad ライブラリー](https://bolitecenv.github.io/air-eda-source/docs/libraries/) · [ローカル・Git 同期](https://bolitecenv.github.io/air-eda-source/docs/workspace/) |
| **解析・検証** | [SPICE](https://bolitecenv.github.io/air-eda-source/docs/circuit-simulation/) · [DC・熱・3D FDTD](https://bolitecenv.github.io/air-eda-source/docs/board-analysis/) · [DRC / DFM / PCBA](https://bolitecenv.github.io/air-eda-source/docs/drc-jlcdfm/) |
| **製造** | [製造プロファイル・積層設定・提出判定・回帰試験](docs/fabrication-profiles.md) |
| **CAD・サンプル** | [SolidCraft 協調設計](https://bolitecenv.github.io/air-eda-source/docs/cad-collaboration/) · [サンプル ZIP](https://bolitecenv.github.io/air-eda-source/docs/samples/) · [RF 電界ビューア](https://bolitecenv.github.io/air-eda-source/#analysis) |

## 利用条件

**個人・企業ともに商用利用できます。** このリポジトリの自作コード、ドキュメント、MCP、Skills は [MIT](LICENSE-MIT) または [Apache-2.0](LICENSE-APACHE) のいずれかを選んで利用・改変・再配布できます。再配布時には選択したライセンスに従ってください。設計した基板や製造データに AIR-eda の表示は不要です。

[適用範囲](LICENSE)はこの変更を含むソースとその条件で提供する配布物です。公開済みの [v0.2.0](https://github.com/bolitecenv/air-eda-source/blob/v0.2.0/LICENSE) と [v0.1.50 LTS](https://github.com/bolitecenv/air-eda-source/blob/v0.1.50/LICENSE) には各版の同梱条件が適用されます。

- **製品名・ロゴ・アプリアイコン**は [LICENSE-BRAND](LICENSE-BRAND) の対象です。派生製品は独自の名称とロゴで配布してください。
- **第三者の素材・依存ライブラリー**の条件は [ATTRIBUTION.md](ATTRIBUTION.md) と [第三者ライセンス一覧](THIRD-PARTY-LICENSES.txt) を参照してください。
- **KiCad 由来部品・3D モデル**：**CC BY-SA 4.0（KiCad の設計例外付き）**（[NOTICE](backend/api-rs/src/local/kicad/NOTICE.txt) · [LICENSE-KiCad](backend/api-rs/src/local/kicad/LICENSE-KiCad.md)）。
- **同梱フォント**：[backend/stroke-text-rs/data/NOTICE.md](backend/stroke-text-rs/data/NOTICE.md)。
