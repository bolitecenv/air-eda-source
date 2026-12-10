---
title: 回路図・PCB・3D ビュー
description: 階層回路図、多層 PCB 編集、自動配線、製造プレビュー、3D ビューの仕様。
---

## 回路図エディタ

`Top` の下に機能別のサブモジュール（例：`Control`、`Motor Drive`、`Power`）を切り出し、階層ポートで接続できます。

![階層回路図（Top / Control）](/air-eda-source/images/schematic-control.webp)

- モジュール抽出・再利用
- ERC（設計チェック）による未接続ピン・重複リファレンス・電源整合の検査
- ネットクラス・差動ペア制約の設定

## PCB エディタ

4層以上の多層基板に対応しています。基板パネルから `F.Cu` / `In1.Cu` / `In2.Cu` / `B.Cu` の作業層と表示を切り替えます。

![4層・107部品・1,108配線の PCB 画面](/air-eda-source/images/hero-pcb-2d.webp)

- 45° オフグリッド対応の手動配線と A* 自動配線（Steiner T 字分岐、90°/Vノッチ回避、クリーンアップ、ビア統合）
- 差動ペア配線、等長配線、ベタ銅箔（Pour）とビアステッチ
- バックエンド描画の **製造プレビュー**（Gerber 生成と同一のジオメトリ）

![製造プレビュー画面](/air-eda-source/images/mfg-preview.webp)

## 3D ビュー

上部の **3D** で基板外形・銅箔・シルク・実装部品を立体表示します。

![RA6T2 基板の 3D ビュー](/air-eda-source/images/hero-pcb-3d.webp)

- 不足している公式 KiCad 3D モデル（STEP）は必要な部品分だけオンデマンド取得し、SHA-256 検証付きでローカルにキャッシュします。
- デスクトップ版では、PC にインストール済みの KiCad フォルダからも一致する STEP を探索します。
- 3D アセンブリの STEP 書き出しは純 Rust で処理しており、外部 CAD カーネルは不要です。
