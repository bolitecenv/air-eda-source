---
title: 部品ライブラリーと KiCad 連携
description: 同梱部品、air-eda-libraries の一括取得、公式 KiCad 3D STEP モデルの管理。
---

## 初回からオフラインで使える部品

初回起動時に `air-eda-libraries` の基本部品と `Device` 系列を自動取り込みします。新規プロジェクトでも次の部品をすぐ配置できます（フットプリント割り当て済み）。

- `Device:R` / `Device:C` / `Device:LED`（0603 / 1608M）
- `Connector_Generic:Conn_01x02`（2.54 mm ピッチ 2ピン垂直ヘッダ）

## ライブラリー管理

ホームの **部品ライブラリー** から **シンボル・フットプリント・3D モデル** を切り替えて管理します。

- **この PC** — 取り込み済みの系列・自作部品・単独フットプリントを検索。**AIR EDA から一括ダウンロード** で未取得の全系列を追加できます（中断しても同じボタンで再開）。
- **ライブラリーを追加** — 系列ごとに [bolitecenv/air-eda-libraries](https://github.com/bolitecenv/air-eda-libraries/releases) のバージョン固定 ZIP を SHA-256 検証付きで取り込みます。既存定義は上書きしません。
- **プロジェクト内** — 開いたプロジェクト ZIP に同梱された部品定義をローカルライブラリーへコピーできます。

## 公式 KiCad 3D モデル（STEP）

PCB の **3D** を開くと、不足しているモデルの件数と容量が表示されます。[kicad-packages3D](https://gitlab.com/kicad/libraries/kicad-packages3D) から必要な分だけ取得してキャッシュでき、**今後は必要なモデルを自動取得** も選べます。

プロジェクト ZIP には公式モデルのリビジョン・パス・SHA-256・配置情報が記録されるため、別の PC でも同じ版を再現できます。

## ライセンス

KiCad 由来の部品データとその変換版には **CC BY-SA 4.0（KiCad の設計例外付き）** が適用されます。原本・出典・ライセンスは各 ZIP に同梱しており、アプリ内からもオフラインで確認できます。
