# Working on the shared editor and design API

Open pull requests against this repository for the shared circuit model
(`backend/core-rs`) and board algorithms (`backend/board-engine-rs`), the schematic and PCB editors
(`frontend/web/src`), and the project and design endpoints listed in
`backend/api-rs/src/shared_api.rs` and `design_routes.rs`.
Include a regression test with a redistributable fixture for changes in design
checks, connectivity or exports. Run the engine CI command locally:

```sh
cd backend
cargo test --locked -p core-rs -p board-engine-rs
```

Run `bash scripts/test-projects.sh` to exercise the editor and project APIs with
the sample boards (requires the wasm32 target and Playwright Chromium).
The desktop application and cloud service consume these same sources. The cloud
maintainers update their pinned Git commit in a separate change and compare
saved-board results before deployment. Customer projects and account or billing
code belong in the private repository.

Desktop and local-server releases use a version tag (`vMAJOR.MINOR.PATCH`) on
the main branch's history. Ordinary source commits run CI independently of
installer publication.

## Shared API build modes

See the [route-preview-rs 0.2 migration guide](docs/route-preview-0.2.md) for Rust clearance API changes.


The public API build script sets `air_eda_local` for the local server and the
desktop edition. The `local-web` feature controls embedding the Web UI. Keep
these settings independent so the CLI server can still manage local models.
The shared model catalog reader is available in both editions. Pack installation
and registry refresh are compiled for local builds and contract tests.
The compute capacity endpoint is specific to the local server.

Run the engine and editor checks after changing shared modules. In particular,
exercise reference designator placement, solder paste checks, and model-pack
validation. Keep unordered pad pair traversal in input order and compare every
pair exactly once. Preserve tests when relocating test modules.

## Licensing contributions

Submit original code, documentation and Skills under both the MIT and
Apache-2.0 licenses so recipients can choose either. Submit brand artwork
under [LICENSE-BRAND](LICENSE-BRAND). Only contribute material you are
authorized to license. Identify third-party work, preserve its notices and
update [ATTRIBUTION.md](ATTRIBUTION.md) when adding assets or changing their
origin. See [LICENSE](LICENSE) for the boundaries between these categories.
