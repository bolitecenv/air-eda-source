<div align="center">

<img src="logo/air-eda-mark.svg" alt="AIR-eda ロゴ" width="68" height="68" />

# AIR-eda

**AI nativeなEDA — Rust 製のオープンソース・ローカル EDA**

[紹介ページ](https://bolitecenv.github.io/air-eda-source/) · [ドキュメント](https://bolitecenv.github.io/air-eda-source/docs/overview/) · [リリース](https://github.com/bolitecenv/air-eda-source/releases) · [English](README.md)

[![Status: Stable](https://img.shields.io/badge/status-stable-1b4d3e?style=flat-square)](https://github.com/bolitecenv/air-eda-source/releases)
[![Built in Rust](https://img.shields.io/badge/built%20in-Rust%20%2B%20WASM-343e39?style=flat-square)](backend/Cargo.toml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-247452?style=flat-square)](LICENSE)

<br />

<img src="site/public/images/hero-pcb-2d.webp" alt="AIR-eda の4層 PCB レイアウト画面" width="960" />

</div>

---

回路図、多層 PCB、3D ビュー、SPICE 回路シミュレーション、DC・熱・3D FDTD 電磁界解析、DRC・JLCDFM、3D STEP 出力をひとつのアプリに収めたローカル EDA です。外部ソルバー不要、オフライン動作、データは手元の PC に残ります。

> **安定版（`v0.2.0`）** — 機能や保存形式は変わることがあります。macOS 版は Developer ID 署名・公証済みですが、Windows 版インストーラーは未署名です。

## アーキテクチャ

<img src="site/public/diagrams/architecture-ja.svg" alt="AIR-eda 純 Rust アーキテクチャ図" width="960" />

## 画面イメージ

| 3D ビュー（純 Rust STEP + KiCad 3D） | 内蔵 SPICE 回路シミュレーション |
| :---: | :---: |
| <img src="site/public/images/hero-pcb-3d.webp" alt="AIR-eda 3D ビュー" width="460" /> | <img src="site/public/images/circuit-sim-waveform.webp" alt="内蔵 SPICE の AC 掃引波形" width="460" /> |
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
| **解析・検証** | [SPICE](https://bolitecenv.github.io/air-eda-source/docs/circuit-simulation/) · [DC・熱・3D FDTD](https://bolitecenv.github.io/air-eda-source/docs/board-analysis/) · [DRC / JLCDFM](https://bolitecenv.github.io/air-eda-source/docs/drc-jlcdfm/) |
| **製造** | [製造プロファイル・積層設定・提出判定・回帰試験](docs/fabrication-profiles.md) |
| **CAD・サンプル** | [SolidCraft 協調設計](https://bolitecenv.github.io/air-eda-source/docs/cad-collaboration/) · [サンプル ZIP](https://bolitecenv.github.io/air-eda-source/docs/samples/) · [RF 電界ビューア](https://bolitecenv.github.io/air-eda-source/#analysis) |

## 利用条件

**個人・企業ともに商用利用できます。** このリポジトリの自作コード、ドキュメント、MCP、Skills は [MIT](LICENSE-MIT) または [Apache-2.0](LICENSE-APACHE) のいずれかを選んで利用・改変・再配布できます。再配布時には選択したライセンスに従ってください。設計した基板や製造データに AIR-eda の表示は不要です。

[適用範囲](LICENSE)はこの変更を含むソースとその条件で提供する配布物です。公開済みの [v0.2.0](https://github.com/bolitecenv/air-eda-source/blob/v0.2.0/LICENSE) と [v0.1.50 LTS](https://github.com/bolitecenv/air-eda-source/blob/v0.1.50/LICENSE) には各版の同梱条件が適用されます。

- **製品名・ロゴ・アプリアイコン**は [LICENSE-BRAND](LICENSE-BRAND) の対象です。派生製品は独自の名称とロゴで配布してください。
- **第三者の素材・依存ライブラリー**の条件は [ATTRIBUTION.md](ATTRIBUTION.md) と [第三者ライセンス一覧](THIRD-PARTY-LICENSES.txt) を参照してください。
- **KiCad 由来部品・3D モデル**：**CC BY-SA 4.0（KiCad の設計例外付き）**（[NOTICE](backend/api-rs/src/local/kicad/NOTICE.txt) · [LICENSE-KiCad](backend/api-rs/src/local/kicad/LICENSE-KiCad.md)）。
- **同梱フォント**：[backend/stroke-text-rs/data/NOTICE.md](backend/stroke-text-rs/data/NOTICE.md)。
