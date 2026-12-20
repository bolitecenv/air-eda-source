---
title: AIR-eda について
description: Rust 製ローカル EDA「AIR-eda」の概要と主な機能。
---

AIR-eda は、回路図・PCB レイアウト・3D 表示・回路シミュレーション・基板の物理解析・製造検証を単体で動かすローカル EDA です。プロジェクトと保存履歴は自分の PC に残ります。

:::note[安定版とソースの利用条件]
現在の安定版は `v0.2.1`、長期サポート版は `v0.1.50 LTS` です。現行ソースは MIT または Apache-2.0 で企業も商用利用できます。v0.2.0 と v0.1.50 LTS には各版の同梱条件が適用されます。詳細は [LTS とライセンス](/air-eda-source/docs/license/) を参照してください。
:::

![AIR-eda の PCB レイアウト画面](/air-eda-source/images/hero-pcb-2d.webp)

## v0.2.0 の機能を見る

[QRB2210 SMARC Board の操作動画](/air-eda-source/#hero-showcase)では、回路図から基板製造までを紹介しています。[回路図と配線](../editors/)、[履歴と復元](../workspace/)、[MCP での並列設計](../ai-mcp/)、[実装チェックと製造出力](../drc-jlcdfm/)の手順も参照できます。エディタの表示言語は日本語、英語、簡体字中国語、繁体字中国語に対応しています。

## できること

| 機能 | 内容 |
| --- | --- |
| **MCP / AI 連携** | 同梱の MCP サーバー（`air-eda-local`）経由で、Codex や Claude Code 等から回路・配線・DRC・3D 書き出しを操作できます。 |
| **回路シミュレーション** | 内蔵の `circuit-sim-rs` で DC 動作点・DC スイープ・AC・過渡解析を回路図画面から直接実行します。 |
| **DC・熱・3D 電磁界解析** | `emc-fdtd-rs` で電圧降下・温度分布・2ポート S パラメータ・遠方界をローカル計算し、PCB 上に重ねて表示します。 |
| **DRC / JLCDFM** | リアルタイム DRC と JLCPCB 基準の近似 DFM チェック、Gerber・Drill・BOM・CPL の一括出力に対応します。 |
| **他 CAD 連携** | 純 Rust の STEP 出力、`.mech.json`、MCP を通じて SolidCraft などの 3D CAD と基板・筐体を連携できます。 |
| **Rust 完結** | 9つの Rust クレート＋WASM で組んでおり、外部 SPICE や EM ソルバーの事前導入は不要です。 |

## 関連ページ

- [インストールと起動](/air-eda-source/docs/installation/)
- [クイックスタート](/air-eda-source/docs/quickstart/)
- [MCP 接続とエージェント設計](/air-eda-source/docs/ai-mcp/)
