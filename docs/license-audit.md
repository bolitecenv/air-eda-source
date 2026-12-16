# AIR-eda ソースのライセンス移行記録

2026-12-17 に移行前の `f69d24d` とその履歴を対象に確認した。対象は
`air-eda-source`。非公開のクラウド実装、利用者の設計データ、他社の商標は対象外。

## 再許諾の範囲

- 199 コミットの著者は Toshinori Tamashiro、BOLITEC Engineering Team、
  AIR-eda releases の 3 名義。マージ済み PR #1〜#7 の提出元は bolitecenv。
  初回取り込み分を含め、第三者の著作物を除く自作部分について、プロジェクト側に
  再許諾権限があることを確認した。著者名だけで権利帰属を判定していない。
- 自作コード・文書・Skills は [MIT](../LICENSE-MIT) または
  [Apache-2.0](../LICENSE-APACHE) の選択制。名称やブランド素材は
  [LICENSE-BRAND](../LICENSE-BRAND)。全体の区分は [ATTRIBUTION.md](../ATTRIBUTION.md) に記載。
- 旧版のタグと配布物は変更しない。旧版の利用条件はその版の LICENSE を参照する。

## 依存関係と配布

`python3 scripts/license-inventory.py` で Cargo と npm の宣言を確認した。
移行時点で Rust 226 件、Web 159 件、デスクトップ 283 件、MCP 31 件、サイト 472 件。
合計 1,171 件にはビルド専用・他 OS 向け・重複を含む。サイトの zod-to-ts 1.2.0 は
ロックファイルに記載がないため、同梱の MIT 本文を確認した。

- Rust の 5 パッケージはクレートに許諾本文がないため、上流の MIT 本文を
  [third-party](../third-party) に補完した。出典は [第三者ライセンス一覧](../THIRD-PARTY-LICENSES.txt) に記載。
- KiCad 由来データ、Hershey、KST32B、WHATWG 由来の文字対応表は個別の条件を維持する。
  KST32B の説明書は複製・変更を認めるが、商用利用の明記はない。
- この記録はライセンス宣言と同梱物の調査。すべての依存コードの法的適合性を保証するものではない。
  バイナリ配布時には、特に occt-import-js と OCCT の LGPL に基づく対応ソースの提供、
  差し替え・再リンクの方法、resvg-js の MPL に基づくソース案内を実際の配布構成に合わせて確認する。
