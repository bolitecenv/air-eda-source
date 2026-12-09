---
title: Rust アーキテクチャ
description: 9つの Rust クレートと WASM で構成される内部アーキテクチャと検証方法。
---

AIR-eda はデータモデル、配線、DRC、回路シミュレータ、FDTD ソルバー、STEP 生成までを 9 つの Rust クレートと WebAssembly で組んでいます。ngspice・openEMS・OpenCASCADE などの外部バイナリは使いません。

## Rust クレート一覧（`backend/Cargo.toml`）

| クレート | 担当領域 |
| --- | --- |
| `core-rs` | 回路図・PCB モデル、階層展開、ネットクラス、スタックアップ、ERC / DRC |
| `board-engine-rs` | PCB ジオメトリ、A* 自動配線、ベタ銅箔、Gerber / Drill 出力、STEP 生成 |
| `board-compute-rs` | エディタ向けの `wasm32-unknown-unknown` ボード計算 |
| `circuit-sim-rs` | DC 動作点・DC スイープ・AC・過渡解析の SPICE 互換シミュレータ |
| `sim-netlist-rs` | 回路図からのネットリスト抽出・モデル解決・事前診断 |
| `emc-fdtd-rs` | 3D FDTD 電磁界、2ポート S パラメータ、遠方界、DC 電圧降下・定常熱解析 |
| `api-rs` | Axum + Tokio ローカル API、SQLite 履歴、Git フォルダ同期 |
| `route-preview-rs` | 45° 配線候補・パッド接続・障害物回避プレビュー |
| `stroke-text-rs` | Gerber と 3D 表示で一致するストロークフォント描画 |

## その他のディレクトリ

- `frontend/web` — TypeScript + Canvas / WebGL + `board-compute-rs`（WASM）の UI
- `desktop` — Electron ラッパー、同梱ローカル API・ソルバー・MCP、SHA-256 検証付きアップデータ
- `mcp-server` — stdio MCP サーバーと設計スキル群

## 統合テスト

```sh
cd frontend/web && npm ci && npx playwright install chromium
cd ../.. && bash scripts/test-projects.sh
```

API・WASM・Web をビルドし、一時 SQLite DB で基板編集・保存・API 再起動後の履歴復元まで検証します。
