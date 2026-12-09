---
title: 他 CAD との協調設計 (SolidCraft)
description: 3D STEP 書き出し、.mech.json、MCP を使った SolidCraft 等との連携方法。
---

AIR-eda は純 Rust の 3D STEP 出力、機械制約データ（`.mech.json`）、MCP 連携により、**SolidCraft** などの 3D メカ CAD と基板・筐体を往復しながら設計できます。

![SolidCraft（左）と AIR-eda（右）の協調設計画面](/air-eda-source/images/solidcraft-collab.webp)

## 連携の要素

- **3D STEP 出力（`export_board_3d`）** — 外部 CAD カーネルを使わず、基板外形・穴・部品（公式 KiCad STEP ＋外形モデル）を 3D アセンブリ STEP として出力します。SolidCraft、FreeCAD、Fusion 等へそのまま読み込めます。
- **機械制約データ（`.mech.json`）** — 基板外形、コーナー R、取り付け穴座標、コネクタ位置と向き、部品高さを構造化データで共有します（`preview_mechanical_constraints` で事前確認可能）。
- **MCP 連携** — AIR-eda と SolidCraft 双方の MCP サーバーをエージェントに接続すると、基板 STEP 書き出し → 筐体モデリング → 干渉箇所の部品移動 → 再出力のループをそのまま回せます。

上の画面は、MagSafe ポケットデバッガ基板（4層・76部品）を AIR-eda で設計し、SolidCraft 側で半透明カバー・ボトムケース・MagSafe リング溝・USB-C / ピンヘッダ開口部を合わせた例です。
