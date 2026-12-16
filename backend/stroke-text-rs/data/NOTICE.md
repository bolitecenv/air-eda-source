# Font data

Original crate code is MIT OR Apache-2.0. See LICENSE-WHATWG for the generated JIS data. The font
data in this directory keeps its own terms. Its files are kept byte-identical
to the source distributions listed below.

## Hershey fonts (`hershey/`)

Used for ASCII (U+0020–U+007E).

- Files: `rowmans.jhf` (Roman Simplex), `hershey.txt` (the original Usenet distribution notice).
- Source: <https://github.com/kamalmostafa/hershey-fonts>, commit `1356bf2f83d380fcef68c887e88675eb9d445d86`, directory `hershey-fonts/`. Retrieved 2026-11-24.
- SHA-256:
  - `rowmans.jhf`: `8718fb129c0f6bce89c84fe41bc467e39534d215a6f7c3220cc5789a8a7d8618`
  - `hershey.txt`: `6ffb639e2d2799e987cec4f913473d4119e4270b65c13ceafe1cd502f904d855`
- Terms (from `hershey.txt`): the data may be used by anyone for any purpose, commercial or otherwise, provided that these acknowledgements are distributed with it:
  - The Hershey Fonts were originally created by Dr. A. V. Hershey while working at the U. S. National Bureau of Standards.
  - The format of the Font data in this distribution was originally created by James Hurt, Cognition, Inc., 900 Technology Park Drive, Billerica, MA 01821.

  The data may be converted into any format except the one distributed by the U.S. NTIS.

## KST32B (`kst32b/`)

Used for every other character it covers:
- half-width katakana;
- ISO 8859-15;
- JIS X 0208 symbols, kana, Greek and Cyrillic;
- JIS level 1 and level 2 kanji.

- Files: `KST32B.TXT` (the font), `KST32B.RDM` (Japanese manual), `KST32B.MAN` (English manual). All are Shift_JIS text.
- Source: KST32B version 3.000 by Saka.N, `KST32Bv3.zip`, distributed by the author through Vector: <https://www.vector.co.jp/soft/data/writing/se119277.html>. Retrieved 2026-11-24.
- SHA-256:
  - `KST32Bv3.zip`: `2f7e70696901d3dcaeffab5da871480b2ce92f64f4575f607d2b9521a63c198d`
  - `KST32B.TXT`: `075e5bd8d6f216ec90c3dd3665748c68f44f121ac3201fcd26c06a482e0566b8`
  - `KST32B.RDM`: `53845a8e776158624a6cfa11c649836b1083491d957b2f039504565f8dd57834`
  - `KST32B.MAN`: `b18e5553412983c609dd77501f8be513fa7b44739dad416303ccf44f169d935a`
- Terms (from `KST32B.RDM` and `KST32B.MAN`, copyright 2017 Saka.N):
  - KST32B is freeware: free to use, copy, modify and redistribute.
  - It comes with no warranty, and the author accepts no responsibility for any result of its use.
  - Commercial use is not mentioned explicitly. Confirm with the author if that matters for a release.

`src/jis_unicode.rs` maps the font's JIS X 0208 addresses to Unicode. It is generated from the WHATWG EUC-JP table by the ignored test `regenerate_the_jis_table`.
