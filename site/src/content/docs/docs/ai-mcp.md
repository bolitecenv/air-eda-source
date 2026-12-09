---
title: MCP 接続とエージェント設計
description: 同梱 MCP サーバー（air-eda-local）の設定手順と主なツール・スキル。
---

デスクトップ版には MCP サーバー（`air-eda-local`）と実行ランタイムが同梱されています。Node.js の導入やサーバーの個別起動は不要です。

## Codex への接続

1. AIR-eda を開き、メニューの **MCP → Codex 用の設定をコピー（TOML）** を選びます。
2. Codex の設定ファイルに貼り付けて再起動します。
   - macOS / Linux：`~/.codex/config.toml`
   - Windows：`%USERPROFILE%\.codex\config.toml`
3. AIR-eda を開いた状態で、Codex に「`air-eda-local` の `list_projects` を呼んで」と頼むと、エディタと同じローカルプロジェクトを取得できます。

その他の stdio 対応クライアント（Claude Code、Antigravity 等）では **MCP → 接続設定をコピー（JSON）** を使ってください。アプリの場所や API ポートを変えた場合は設定をコピーし直します。

## 主な MCP ツール

| 領域 | ツール例 |
| --- | --- |
| プロジェクト・履歴 | `list_projects`, `get_project`, `save_project_version`, `begin_project_activity` |
| 回路図・モジュール | `add_component`, `connect_nets`, `create_module`, `extract_module`, `arrange_schematic` |
| 部品・調達 | `search_library`, `search_sourcing_candidates`, `export_jlcpcb_bom` |
| 配置・配線 | `analyze_board_placement`, `place_part`, `auto_route`, `route_diff_pair`, `match_lengths`, `add_pour` |
| 解析・シミュレーション | `run_circuit_simulation`, `run_analysis`, `analyze_dc_distribution`, `show_analysis_result` |
| 検証・出力 | `run_board_design_check`, `compare_jlcdfm`, `export_gerber`, `export_jlcpcb_package`, `export_board_3d` |

## 同梱スキル

MCP パッケージに以下の設計スキルを含めています。

- `air-eda-schematic-capture` — 階層回路図と ERC
- `air-eda-pcb-placement` — 配置領域の診断と部品配置
- `air-eda-manual-routing` / `air-eda-diff-pair-routing` — 手動配線と差動ペア
- `air-eda-board-workflow` / `air-eda-cpu-module` — 多層基板の設計手順
- `air-eda-release-gate` — 出図前の DRC・JLCDFM・Gerber 確認
