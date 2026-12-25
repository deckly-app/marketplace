# Deckly Marketplace registry

The record of Marketplace listings and approved releases, and the tools that
check it and generate the catalog Deckly reads. Plugin packages stay in their
publishers' repositories; none are stored here.

There is no live registry yet. `fixtures/registry` holds made-up listings for
tests: the plugins, publishers and packages in it do not exist.

| Path | Purpose |
| --- | --- |
| `crates/deckly-catalog` | Catalog format v1: parsing, local search, release selection. No I/O. |
| `crates/deckly-registry` | `deckly-registry` checks the registry and submissions to it, approves them, generates a catalog and publishes it with its signed documents. `catalog-client` is a test client. |
| `crates/deckly-trust` | Accepts signed, current snapshots of the catalog and the revocations and remembers the last one. Test keys only. |
| `crates/deckly-signing` | `deckly-sign`: makes the keys, signs the offline documents and each publication, and reads a host as Deckly does. Deckly never links it. |
| `docs/owner-setup.md` | What the owner sets up before the first publication, in order. |
| `docs/catalog-v1.md` | The contract between the catalog and its readers. |
| `docs/registry.md` | The records maintainers review, and what is checked. |
| `docs/reporting.md` | Where bugs, complaints and security reports go, and what maintainers do about them. |
| `docs/runbook.md` | What to do in an emergency, step by step, and the drill for it. |
| `SECURITY.md` | How to report a security problem privately. |
| `docs/submission-report.md` | An example of the report about a submission. |
| `docs/signed-snapshots.md` | How a client knows that a catalog is authentic and current. |
| `docs/publishing.md` | Putting a catalog on a host so that readers always see a complete generation. |
| `docs/handoff-t02.md` | What T08, T11 and T14 can build on. |
| `docs/handoff-t08.md` | What T09, T10, T13, T17 to T20 and T29 can build on. |
| `docs/handoff-t11.md` | What T12, T13, T15 and T16 can build on. |
| `docs/handoff-t12.md` | What to set up on GitHub before approving, and what T13 and T16 can build on. |
| `docs/handoff-t13.md` | What the owner has to turn on for reports, and what T19 and T22 can build on. |
| `docs/signer-recovery.md` | What to do when the signer is lost, stolen or expired, and how to rehearse it. |

## Try it

Needs Rust 1.95 or newer and a C compiler.

```sh
cargo run -- validate fixtures/registry
cargo run -- generate fixtures/registry target/fixture-catalog

# Newest release for Wayland: 0.0.2
cargo run --bin catalog-client -- target/fixture-catalog search sky \
  --target x86_64-unknown-linux-gnu --session wayland --deckly 0.0.6 --protocol 1

# 0.0.2 dropped Intel Macs, so they are offered 0.0.1
cargo run --bin catalog-client -- target/fixture-catalog search sky \
  --target x86_64-apple-darwin --deckly 0.0.6 --protocol 1

# Loads and verifies the details and images
cargo run --bin catalog-client -- target/fixture-catalog show com.example.sky \
  --target x86_64-pc-windows-msvc --deckly 0.0.6 --protocol 1

# The next catalog, checked against the published one, is identical
cargo run -- generate fixtures/registry target/fixture-catalog-2 \
  --previous target/fixture-catalog/catalog.json
diff -r target/fixture-catalog target/fixture-catalog-2
```

`generate` never overwrites; delete the two folders to run this again.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
# The builds for production, which have no way to trust a test root
cargo clippy --workspace -- -D warnings
```
