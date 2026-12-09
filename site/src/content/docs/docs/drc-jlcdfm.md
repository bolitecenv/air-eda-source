---
title: DRC・JLCDFM・製造データ出力
description: DRC、JLCPCB DFM Check、製造プレビュー、Gerber / BOM / CPL 出力の仕様。
---

## DRC（製造判定）

PCB エディタ上部の **DRC** から、フットプリント重複（`BOARD_PART_OVERLAP`）、ショート、未接続ネット、クリアランス違反、最小セグメント長違反・スタブ（`DFM_SHORT_SEGMENT` / `DFM_POUR_ONLY_STUB`）を検出します。項目をクリックすると該当位置へ移動します。

![Design Rule Check 画面](/air-eda-source/images/drc-check.webp)

## JLCPCB DFM Check

上部の **DFM**（または MCP の `compare_jlcdfm`）で、JLCPCB 標準プロファイルを近似したチェックを実行します。結果は **Danger / Warning / Good** に分類されます。

![JLCPCB DFM Check パネル](/air-eda-source/images/jlcdfm-check.webp)

- **配線・ランド** — 配線間隔（4/6 mil）、配線幅（4/5 mil）、パッド間隔、めっき穴対配線、環状幅、THT 対 SMD、ビア対パッド、基板端距離
- **ドリル・穴** — めっき長穴幅、部品 PTH 穴間隔、ビア対部品 PTH
- **ソルダーマスク** — レジストブリッジ（4/6 mil）、開口対隣接配線

:::note
JLCPCB DFM Check は読み取り専用の近似検査です。最終的な製造可否は工場側の公式チェックとあわせて確認してください。
:::

## 製造プレビューと出力

- **製造プレビュー** — Gerber 生成と同一のジオメトリを Rust バックエンドで直接描画します。
- **製造出力** — Gerber（全銅箔層・レジスト・シルク・ペースト・外形）、Excellon ドリル、JLCPCB 向け BOM / CPL をまとめて出力します。
