---
title: インストールと起動
description: デスクトップ版、CLI/ブラウザ版、ソースビルドの導入手順。
---

デスクトップ版、CLI/ブラウザ版、ソースビルドの 3 通りがあります。いずれも同じローカルデータベースと保存履歴を使います。

## デスクトップ版（推奨）

解析ソルバーと MCP ランタイムが同梱されており、インストール後はオフラインで動作します。[GitHub Releases](https://github.com/bolitecenv/air-eda-source/releases) から OS に合うファイルを取得してください。

| OS | インストーラー | 導入と起動 |
| --- | --- | --- |
| macOS (Apple Silicon) | `air-eda-desktop-macos-arm64.pkg` | PKG を実行し、アプリケーションから **AIR-eda** を起動 |
| macOS (Intel) | `air-eda-desktop-macos-x64.pkg` | PKG を実行し、アプリケーションから **AIR-eda** を起動 |
| Windows x64 | `air-eda-desktop-windows-x64.exe` | 実行後、スタートメニューから **AIR-eda** を起動 |
| Ubuntu 22.04 x64 | `air-eda-desktop-linux-x64.deb` | `sudo apt install ./air-eda-desktop-linux-x64.deb` |

:::caution[Windows プレビュー版の署名について]
macOS 版は Developer ID 署名および公証済みです。Windows プレビュー版は発行元署名を行っていないため、初回起動時に OS の警告が出た場合は手動で許可してください。
:::

### アプリ内アップデート

ホームの **AIR-eda について** またはメニューの **AIR-eda 更新** から安定版・プレビュー版を選んで更新できます。ダウンロード後に **終了して更新する** を押すと、SHA-256 を検証したうえで OS インストーラーが開きます。プロジェクトと MCP 設定は引き継がれます。

---

## CLI / ブラウザ版

Rust・Node.js・管理者権限は不要です。起動すると既定ブラウザで `http://127.0.0.1:18080/` が開きます。デスクトップ版と切り替える場合は、先に `Ctrl+C` でサーバーを止めてください。

### macOS (Apple Silicon)

```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-arm64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

### macOS (Intel)

```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-x64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

### Linux x64

```sh
bash -o pipefail -c 'mkdir -p "$HOME/.local/opt/air-eda" && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-linux-x64.tar.gz" | tar -xzf - -C "$HOME/.local/opt/air-eda" --strip-components=1'
"$HOME/.local/opt/air-eda/air-eda"
```

### Windows x64 (PowerShell)

```powershell
$zip = [IO.Path]::GetTempFileName(); try { Invoke-WebRequest -UseBasicParsing "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-windows-x64.zip" -OutFile $zip -ErrorAction Stop; tar.exe -xf $zip -C $env:LOCALAPPDATA; if ($LASTEXITCODE) { throw "tar failed ($LASTEXITCODE)" } } finally { Remove-Item -LiteralPath $zip -ErrorAction SilentlyContinue }
& "$env:LOCALAPPDATA\air-eda-windows-x64\air-eda.exe"
```

---

## ソースから起動

Rust（Cargo / rustup）と Node.js（npm）を用意し、API と Web エディタを別ターミナルで起動します。

```sh
git clone https://github.com/bolitecenv/air-eda-source.git
cd air-eda-source
```

```sh
# Terminal 1: API (127.0.0.1:18080)
cd backend
cargo run --locked -p api-rs
```

```sh
# Terminal 2: Web UI (127.0.0.1:5174)
rustup target add wasm32-unknown-unknown
cd frontend/web
npm ci
npm run dev
```

---

## データ保存先とオプション

| OS | 既定の保存先 |
| --- | --- |
| macOS | `~/Library/Application Support/AIR-eda` |
| Windows | `%LOCALAPPDATA%\AIR-eda` |
| Linux | `$XDG_DATA_HOME/AIR-eda`（通常 `~/.local/share/AIR-eda`） |

- `AIR_EDA_DATA_DIR` — データ保存先を変更します。
- `AIR_EDA_API_PORT` — API のポート（既定 `18080`）を変更します。
- `--no-browser` — CLI 起動時のブラウザ自動起動を止めます。
