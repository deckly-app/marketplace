# Handoff from T08

T08 is deckly-app/Deckly#25. Contract: [signed-snapshots.md](signed-snapshots.md).

```rust
let store = Store::new(folder, TrustRoot::production()?);

// At startup and offline: to browse, with snapshot.issued() as its date.
let saved: Option<Snapshot> = store.cached()?;

// Fetch gets a relative path and a size limit. Ok(None) means that the host
// says the file does not exist; every other failure is an Err.
let fresh: Fresh = store.refresh(|path, max| fetch(path, max))?;
let authorization = fresh.authorize(&offer)?;

// Compare the download with authorization.package(), and right before the
// installed plugin is changed:
authorization.check()?;
```

`Snapshot` cannot authorize anything. `Fresh` and `Authorization` come only
from a refresh in the same run, end when the snapshot expires and cannot be
saved. `refresh` and `cached` block; call them off the UI thread.

## T09: publish a snapshot

- The layout and the upload order are in the contract. `testing::Authority`
  and `Edition` make the files for a test host; details and media come from
  `deckly-registry generate`.
- `deckly_catalog::Client` still loads details and images, with an offer from
  a `Snapshot`. Its `catalog()` reads an unsigned `catalog.json`, for fixtures.

## T10: signer recovery

- `a_replaced_signer_is_followed_and_the_old_one_refused` is the client's side
  with disposable keys. The owner's steps and tools are open.
- The pinned root must stay the first one: saved state is verified from it.
  Replacing the pinned root itself, after losing the root key, needs a
  migration that does not exist.

## T13 and T19: revocations

- A second role next to `catalog-publisher` does not break this client, unless
  it lists `catalog.json`. But `tough` loads every delegated role, at most
  64 KiB each here, and one that has expired stops the catalog too. To refresh
  revocations independently, give them their own snapshot and timestamp.
- An `Authorization` does not know about revocations. Check those separately.

## T17, T18 and T20: Deckly

- `authorize` takes an offer from any snapshot, so the user can pick one in the
  saved catalog. It fails when the current catalog has other data for it.
- `Authorization::publisher` is what to bind an install to.
- An older `Fresh` stays valid until it expires. Keep the newest only.

## T29: production

Decisions for the owner: where the keys live and how many must sign, how long
each document is valid, and whether 30 days is the right limit. Then add the
public root file in `crates/deckly-trust/src/root.rs`.

## Cost

`tough` brings `tokio`, `rustls` and `aws-lc-rs`, also without its network
feature. `aws-lc-rs` compiles C, so building needs a C compiler, and on
Windows x64 NASM or `AWS_LC_SYS_PREBUILT_NASM=1`. A smaller tree would mean
writing the trust protocol ourselves. `deckly-catalog` does not depend on it.
