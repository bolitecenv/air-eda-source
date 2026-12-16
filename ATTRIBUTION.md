# AIR-eda rights and attribution

The paths below are relative to the source repository. A format conversion,
generated file or copy in a bundle does not replace its original terms.

## Original work

[MIT](LICENSE-MIT) **or** [Apache-2.0](LICENSE-APACHE), at the recipient's
choice, covers AIR-eda's own Rust crates, web and desktop code, MCP server,
Skills, scripts, documentation, site code, diagrams and original sample
content. This includes generic UI icons and the installer rendering script.
Third-party portions and the marks below are outside that grant.

## Brand material

[LICENSE-BRAND](LICENSE-BRAND) covers the AIR-eda name as a mark and these
assets, including equivalent reproductions in installer screens and images.

- logo/air-eda-mark.svg and logo/air-eda-mark-1024.png
- desktop/icon.png and desktop/artwork/{installer.ico,disk-image.png,package-background.png}
- frontend/web/src/local/desktop-mark.svg
- site/public/favicon.svg and site/src/assets/logo.svg

For a fork, replace the master marks and rebuild installer assets with
desktop/artwork/render.mjs. Screenshots and videos in docs and site/public
may show AIR-eda or third-party marks. They do not grant rights to use those
marks as branding. Apple, Windows, GitHub, SolidCraft and other third-party
names and marks remain with their owners.

## Third-party materials

- KiCad Library team and contributors, KiCad 9.0.0. Converted records in
  backend/api-rs/src/local/kicad, local/registry and src/official_3d, including
  lookups and any copied library data in sample projects, retain CC BY-SA 4.0
  with the KiCad design exception. See the [source revisions and changes](backend/api-rs/src/local/kicad/NOTICE.txt),
  [registry notice](backend/api-rs/src/local/registry/NOTICE.txt),
  [exception](backend/api-rs/src/local/kicad/LICENSE-KiCad.md) and
  [license](backend/api-rs/src/local/kicad/LICENSE-CC-BY-SA-4.0.txt).
  Official STEP files are downloaded separately. Samples in docs/samples
  and site/public/samples retain their embedded notices.
- Hershey and KST32B font data retain their [original notices](backend/stroke-text-rs/data/NOTICE.md).
  The JIS mapping in backend/stroke-text-rs/src/jis_unicode.rs is derived
  via encoding_rs from the WHATWG Encoding Standard. Its data is covered by
  [BSD-3-Clause](backend/stroke-text-rs/data/LICENSE-WHATWG).
- Dependencies, including native libraries and WebAssembly modules, retain
  their own licenses. See [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
  The website requests Inter, JetBrains Mono and Noto Sans JP via Google
  Fonts. Those fonts are not relicensed by this repository.

[Migration audit and dependency counts](docs/license-audit.md)
