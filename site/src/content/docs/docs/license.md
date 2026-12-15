---
title: LTS とライセンス
description: LTS 版の注意事項および AIR-eda ソース公開版 利用許諾条件 1.0 の要点。
---

## 長期サポート版（`v0.1.49 LTS`）の注意点

重大な不具合、セキュリティ修正、プロジェクトの互換性を優先します。サポート終了日は未定です。

- 機能・UI・保存形式・MCP ツール仕様は更新に伴い変わることがあります。重要な設計は **保存版**、Git フォルダ、`.air-eda.zip` で控えを残してください。
- macOS 版は Developer ID 署名・公証済みですが、Windows 版のインストーラーは発行元署名を行っていません。
- DC・熱・電磁界解析の結果はメッシュや前提条件に依存する参考値です。実機測定と併用してください。
- 不具合報告・要望は [GitHub Issues](https://github.com/bolitecenv/air-eda-source/issues) で受け付けています。

---

## ライセンス（AIR-eda ソース公開版 利用許諾条件 1.0）

ソースコードはすべて [GitHub](https://github.com/bolitecenv/air-eda-source) で公開しています。利用条件は次の通りです。

| 対象 | 条件 |
| --- | --- |
| **個人** | 営利・非営利を問わず無償で使用・複製・改変・公衆送信・再配布できます（個人事業での設計、基板販売、改変版配布を含む）。 |
| **企業（非商用）** | 非商用目的であれば無償で利用できます。 |
| **企業（商用）** | 商用利用には AIR-eda の権利者からの別途許諾が必要です。 |
| **再配布・派生版** | 再配布時は本条件全文と著作権表示を添付してください。改変版を配布・サービス提供する場合は、元が AIR-eda である旨を確認できる場所に表示してください。 |
| **無保証** | 現状のまま提供され、権利者は損害の責任を負いません。 |

全文は [LICENSE](https://github.com/bolitecenv/air-eda-source/blob/main/LICENSE) を参照してください。

---

## 第三者の著作物

- **KiCad 部品データ・3D モデル** — **CC BY-SA 4.0（KiCad の設計例外付き）**。アプリ内のプロジェクト画面からオフラインで確認できます。
- **同梱フォント** — 出典と個別条件は [backend/stroke-text-rs/data/NOTICE.md](https://github.com/bolitecenv/air-eda-source/blob/main/backend/stroke-text-rs/data/NOTICE.md) に記載しています。
