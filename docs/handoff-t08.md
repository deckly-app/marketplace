# Handoff from T08

T08 is deckly-app/Deckly#25. Contract: [signed-snapshots.md](signed-snapshots.md).

```rust
let store = Store::new(folder, TrustRoot::production()?);

// At startup and offline: to browse, with snapshot.issued() as its date.
let saved: Option<Snapshot> = store.cached()?;

// `open` gets a relative path and returns the body as an `io::Read`. Ok(None)
// means that the host says the file does not exist; every other failure is an
// Err. The store stops reading at the file's limit.
let fresh: Fresh = store.refresh(|path| open(path))?;
let authorization = fresh.authorize(&offer)?;

// Compare the download with authorization.package(), and right before the
// installed plugin is changed:
authorization.check()?;
```

`Snapshot` cannot authorize anything. `Fresh` and `Authorization` come only
from a refresh in the same run and cannot be saved. They end when the snapshot
expires or any process saves newer versions in the folder. Roots are saved
immediately; timestamp and snapshot versions only after loading ends, even
on a later download failure. `refresh`, `cached`, `authorize` and `check` read
files; call them off the UI thread. Both `refresh` and `cached` need writable
temporary storage.

## T09: publish a snapshot

- The layout and the upload order are in the contract. `testing::Authority`
  and `Edition` make the files for a test host; details and media come from
  `deckly-registry generate`.
- Never publish other content under a number that was used before, not even for
  a snapshot that clients refused. Clients would refuse the correction too.
  The test signer gives the same bytes for the same version.
- Keep the publisher document valid for longer than the snapshot and
  timestamp. If it has to change, even its date only, use a new generation.
- Never drop a role from the snapshot. TUF clients refuse that until the
  snapshot key is replaced.
- `open` must reach the host. An answer from an HTTP cache would make an old
  publication look current until it expires. Set a time limit: the store
  limits the size only, and other refreshes have to wait.
- `deckly_catalog::Client` still loads details and images, with an offer from
  a `Snapshot`. Its `catalog()` reads an unsigned `catalog.json`, for fixtures.

## T10: signer recovery

- `a_replaced_signer_is_followed_and_the_old_one_refused` is the client's side
  with disposable keys. [signer-recovery.md](signer-recovery.md) has the owner's
  steps, their commands and the rehearsal.
- The pinned root must stay the first one: saved state is verified from it.
  Replacing the pinned root itself, after losing the root key, needs a
  migration that does not exist. The same goes for the 257th root after it:
  clients keep their catalog, but refuse to go on.
- A replaced signer takes effect with the new root alone, before there is a new
  timestamp. Publish both together, or clients cannot refresh in between.
  `deckly-registry publish` uploads roots directly before the timestamp; a
  run stopped between them still leaves that gap (`docs/publishing.md`).
- `deckly-registry publish` refuses a timestamp, snapshot or role version
  below the host's, also after a root that replaces the timestamp or
  snapshot key. The contract allows versions to start again then, and both
  clients accept it. Recovering from a thief who used up the versions needs no
  exception there: the site folder is restored first, and then has none of the
  thief's versions.

## T13 and T19: revocations

- A second role next to `catalog-publisher` does not break this client, unless
  it lists `catalog.json`. But `tough` loads every delegated role, and one that
  has expired stops the catalog too. A snapshot has at most 16 documents of
  64 KiB each. To refresh revocations independently, give them their own
  snapshot and timestamp.
- Since T13 a refusal names a revocation, see [handoff-t13.md](handoff-t13.md).

## T17, T18 and T20: Deckly

- `authorize` takes an offer from any snapshot, so the user can pick one in the
  saved catalog. It fails when the current catalog has other data for it.
- `Authorization::publisher` is what to bind an install to.
- After "a newer catalog has replaced", get the newest `Fresh` (refresh again if
  another process did) and authorize the same offer once more. If the package
  is still listed, its hash is the same and the download can be used.
- After "the record of trusted versions" is damaged or missing, the catalog can
  still be browsed, but nothing installs until the folder is deleted. That
  forgets which versions and keys were seen, so ask the user. Do not do it
  automatically.

## T29: production

> **Done in part on 2026-12-25.** The signing tool and the publishing workflow
> are there: `crates/deckly-signing` and `.github/workflows/publish-catalog.yml`.
> What is left is the owner's, in [owner-setup.md](owner-setup.md).

Decisions for the owner: where the keys live and how many must sign, how long
each document is valid, whether 30 days is the right limit, and whether a user
may reset a damaged store. Then add the public root file in
`crates/deckly-trust/src/root.rs`.

## Cost

`tough` brings `tokio`, `rustls` and `aws-lc-rs`, also without its network
feature: 107 more packages in `Cargo.lock`. `aws-lc-rs` compiles C, so building
needs a C compiler. On Windows x64 it uses NASM, or its own prebuilt objects if
there is none. Smaller implementations of the protocol exist, but `tough` is the
established one; this was not a full comparison. `deckly-catalog` does not
depend on it.
