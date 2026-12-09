---
title: サンプル一覧と開き方
description: 2段 RC フィルタ、金属探知機、1 GHz RF フィルタの ZIP と確認手順。
---

各 ZIP はホーム画面の **ZIP を開く** からそのまま読み込めます。開くたびに独立したプロジェクトが作成されます。

## 1. 2段 RC ローパスフィルタ

抵抗 2 個・コンデンサ 2 個・入出力コネクタ 2 個の基本サンプルです。KiCad 由来シンボル・フットプリントを同梱しています。

- [rc-low-pass.air-eda.zip](/air-eda-source/samples/rc-low-pass.air-eda.zip)

## 2. 金属探知機

4層基板の表裏に 10 ターンずつの円形コイルを重ね、150 kHz の受信電圧 `V(SENSE)` と位相を比べるサンプルです。

- [空中基準（air.air-eda.zip）](/air-eda-source/samples/metal-detector/air.air-eda.zip)
- [銅リング 5 mm 条件（ring-5mm.air-eda.zip）](/air-eda-source/samples/metal-detector/ring-5mm.air-eda.zip)

両プロジェクトで回路図の **シミュレーション → 実行** を行うと、5 mm 条件で空中基準から **−2.970 mV、−1.822°** 変化することを確認できます。DC 電圧降下・定常熱解析のプリセットも入っています。詳細：[samples/metal-detector/README.md](https://github.com/bolitecenv/air-eda-source/blob/main/docs/samples/metal-detector/README.md)

## 3. 1 GHz マイクロストリップ・ローパスフィルタ

銅箔幅を 3 段に変えたフィルタ基板と、比較用の 50 Ω 直線配線基板です。

- [フィルター基板（filter.air-eda.zip）](/air-eda-source/samples/rf-low-pass/filter.air-eda.zip)
- [50 Ω 直線配線（through.air-eda.zip）](/air-eda-source/samples/rf-low-pass/through.air-eda.zip)
- [S11・S21 数値データ（response.csv）](/air-eda-source/samples/rf-low-pass/response.csv)

500 MHz（S21 −0.16 dB）と 2 GHz（S21 −11.54 dB）の垂直電界 `|Ez|` の違いを [トップページのビューア](/air-eda-source/#analysis) でも確認できます。詳細：[samples/rf-low-pass/README.md](https://github.com/bolitecenv/air-eda-source/blob/main/docs/samples/rf-low-pass/README.md)
