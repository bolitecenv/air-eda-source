# Working on the design engine

Open pull requests against this repository for the shared circuit model
(`backend/core-rs`) and board algorithms (`backend/board-engine-rs`).
Include a regression test with a redistributable fixture for changes in design
checks, connectivity or exports. Run the engine CI command locally:

```sh
cd backend
cargo test --locked -p core-rs -p board-engine-rs
```

The desktop application and cloud service consume the same engine. The cloud
maintainers update their pinned Git commit in a separate change and compare
saved-board results before deployment. Customer projects and account or billing
code belong in the private repository.

Desktop and local-server releases use a version tag (`vMAJOR.MINOR.PATCH`) on
the main branch's history. Ordinary source commits run CI independently of
installer publication.
