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
- `air-eda-qrb2210` — QRB2210 SMARC EVT の検証例。寸法や目標値は対象基板の仕様から決めます
- `air-eda-manufacturing-profile` — 製造条件の選定と既存基板への適用
- `air-eda-hdi-design` — BGA の引き出し、積層ビア、差動ペアの参照面
- `air-eda-length-matching` — DDR・チップ間の等長化と端点の検証
- `air-eda-power-integrity` — 電源経路、銅箔のくびれ、電圧降下
- `air-eda-routing-recovery` — 配線が進まない領域の切り分けと再配線

## 並列設計

エージェントごとに別のローカル MCP 接続を使い、`bind_agent_project` で担当を指定します。同じ基板を分担するときはネットの範囲を分け、独立した作業コピーを使用します。差分と競合を確認して統合し、基板全体を再検査します。[並列設計の手順](https://github.com/bolitecenv/air-eda-source/blob/main/docs/parallel-design.md)を参照してください。

## アプリ更新時の設計スキル

デスクトップ版にはその版に対応する設計スキルが含まれます。アプリ更新後は AI クライアントで `air-eda-local` を再接続してください。再接続の操作がない場合はクライアントを再起動します。自動で読み込まれる範囲はクライアントにより異なります。

Skills over MCP に対応したクライアントは `skills/list` と `skills/get` でスキルを見つけ、`resources/read` で本文を読み取れます。ツールのみ使える場合は、次のように依頼できます。

> AIR-EDA の list_skills で版を確認して、read_skill で air-eda-qrb2210 を読んでください。get_design_stage が示す工程に関係するスキルを読み、今の基板で先に確認すべき項目を教えてください。

`get_design_stage` の `guidance.skills` は工程別の推奨スキルです。`guidance.revision` はスキル本文と付属ファイルのハッシュです。基板の保存版を示す `revision` とは別に管理します。`reconnect_required` が true の場合は再接続し、古いスキルのキャッシュを更新してください。
