---
title: DC・熱・3D 電磁界解析 (FDTD)
description: ローカルで実行する DC 電圧降下・定常熱・2ポート S パラメータ・遠方界解析の仕様。
---

デスクトップ版には純 Rust 製のソルバー（`emc-fdtd-rs` 等）が同梱されています。サイドバーの **解析** から条件を入れて **解析する** を押すと、この PC で自動起動して計算します。計算中はアプリを開いたままにしてください。保存済みの結果は **解析結果** から再表示できます。

## DC 電流・電圧降下

対象ネット、電源・負荷パッド、銅厚・ビアめっき厚を指定して IR ドロップと電流集中を計算します。メッシュ細分化による差分チェックも行い、収束状態（`estimated` / `unverified` 等）を表示します。

![DC 電流・電圧降下解析の設定画面](/air-eda-source/images/analysis-dc-config.webp)

## 定常熱解析・DC 銅損

部品の発熱と配線損失から基板表面の温度分布を計算し、PCB 上に重ねて表示します。周囲温度と表裏の熱伝達率を設定できます。

![金属探知機基板の熱解析オーバーレイ](/air-eda-source/samples/metal-detector/thermal-overlay.webp)

## 3D 電磁界解析（10 MHz 以上）

### 2ポート S パラメータと垂直電界 `|Ez|`

50 Ω ポートを置いて複数周波数の S11・S21 と誘電体内の垂直電界 `|Ez|` を計算します。

| 500 MHz（S21 −0.16 dB） | 2 GHz（S21 −11.54 dB） |
| --- | --- |
| ![500 MHz の垂直電界分布](/air-eda-source/samples/rf-low-pass/filter-500.webp) | ![2 GHz の垂直電界分布](/air-eda-source/samples/rf-low-pass/filter-2000.webp) |

### 放射・遠方界

指定周波数・指定距離（例：2.45 GHz・3 m）の放射方向と電界強度（V/m RMS）を PCB 上に重ねて表示します。

![2.45 GHz パッチアンテナの遠方界放射パターン](/air-eda-source/samples/metal-detector/reference-patch-far-field.webp)

:::caution[参考値としての扱い]
メッシュ幅・境界余白・終了条件・導体仮定（完全導体など）により数値には差が残ります。比較検討の指標として使い、最終確認は実機測定で行ってください。
:::
