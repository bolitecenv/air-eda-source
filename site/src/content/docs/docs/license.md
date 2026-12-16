---
title: LTS とライセンス
description: 現行ソースの商用利用、ブランド、旧配布版と第三者素材の条件。
---

## 長期サポート版（`v0.1.50 LTS`）の注意点

重大な不具合、セキュリティ修正、プロジェクトの互換性を優先します。サポート終了日は未定です。

- 機能・UI・保存形式・MCP ツール仕様は更新に伴い変わることがあります。重要な設計は **保存版**、Git フォルダ、`.air-eda.zip` で控えを残してください。
- macOS 版は Developer ID 署名・公証済みですが、Windows 版のインストーラーは発行元署名を行っていません。
- DC・熱・電磁界解析の結果はメッシュや前提条件に依存する参考値です。実機測定と併用してください。
- 不具合報告・要望は [GitHub Issues](https://github.com/bolitecenv/air-eda-source/issues) で受け付けています。

---

## 現行ソースの利用条件

個人・企業ともに、AIR-eda の自作コード、文書、MCP、Skills を [MIT](https://github.com/bolitecenv/air-eda-source/blob/main/LICENSE-MIT) または [Apache-2.0](https://github.com/bolitecenv/air-eda-source/blob/main/LICENSE-APACHE) のいずれかで利用できます。商用利用に個別契約は不要です。

| 利用場面 | 条件 |
| --- | --- |
| 社内設計・受託開発・基板販売 | AIR-eda を使ったことによる基板や Gerber への表示義務はありません。 |
| MIT で再配布 | ソフトウェアの複製や実質的な部分に著作権表示と許諾文を残します。 |
| Apache-2.0 で再配布 | ライセンス全文を添付し、変更ファイルに変更を明記します。該当する著作権表示や NOTICE の帰属表示を維持します。 |
| 派生製品の公開 | 独自の製品名とロゴを使います。AIR-eda の名称・ロゴ・アプリアイコンの使用条件は [LICENSE-BRAND](https://github.com/bolitecenv/air-eda-source/blob/main/LICENSE-BRAND) を参照してください。 |

[適用範囲](https://github.com/bolitecenv/air-eda-source/blob/main/LICENSE)と[素材別の権利表示](https://github.com/bolitecenv/air-eda-source/blob/main/ATTRIBUTION.md)もご確認ください。

## すでに公開された配布版

[v0.2.0](https://github.com/bolitecenv/air-eda-source/blob/v0.2.0/LICENSE) と [v0.1.50 LTS](https://github.com/bolitecenv/air-eda-source/blob/v0.1.50/LICENSE) には各版の同梱条件が適用されます。これらの版の企業による商用利用には別途許諾が必要です。新しい条件で使うには、変更を含むソースからビルドするか、新条件を同梱した配布版を使用してください。

---

## 第三者の著作物

- **KiCad 部品データ・3D モデル** — **CC BY-SA 4.0（KiCad の設計例外付き）**。アプリ内のプロジェクト画面からオフラインで確認できます。
- **同梱フォント** — 出典と個別条件は [backend/stroke-text-rs/data/NOTICE.md](https://github.com/bolitecenv/air-eda-source/blob/main/backend/stroke-text-rs/data/NOTICE.md) に記載しています。
