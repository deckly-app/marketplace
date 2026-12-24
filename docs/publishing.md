# Publishing a snapshot

How a generated catalog and its [signed documents](signed-snapshots.md) get
onto a host, so that readers always find one complete generation. The code is
`crates/deckly-registry/src/publish.rs`. There is no production host yet: the
tests publish to a folder that a fixture server serves on a loopback port,
with disposable keys.

```sh
deckly-registry publish <generated-folder> <signed-folder> <site-folder>
```

- `<generated-folder>` is the output of `deckly-registry generate`.
- `<signed-folder>` has what the signer made for that catalog:
  `<sha256>.catalog.json` and `trust/`, laid out as on the host.
- `<site-folder>` is what the host serves: the files of every earlier
  publication. It is created if it does not exist.

## What is checked first

Nothing is written when any of these fails:

- Every details document and image that the catalog names is in the
  generated folder, with its recorded size and SHA-256. The folder has
  nothing else.
- The signed catalog is the generated `catalog.json`, byte for byte.
- The timestamp lists a snapshot that is there, with its version and hash.
  The snapshot lists documents that are there, with their versions and
  hashes. The `catalog-publisher` document lists the generated catalog. No
  other documents are in the signed folder. Roots are numbered from 1 without
  gaps. Each document has at most 64 KiB.
- No file that the host has would get other content. In particular, a
  generation never gets another `catalog-publisher` document.
- The new timestamp has a higher version than the host's, and its generation
  is not lower.
- The host has no root that the signed folder lacks.

Signatures are not checked: clients do that. Unsigned `catalog.json` is never
published; nothing could check it.

## Upload order

| Step | Files |
| --- | --- |
| 1 | `media/<sha256>.png` |
| 2 | `details/<sha256>.json` |
| 3 | `<sha256>.catalog.json` |
| 4 | `trust/<n>.root.json`, from the lowest new one |
| 5 | `trust/<version>.targets.json` |
| 6 | `trust/<generation>.catalog-publisher.json` |
| 7 | `trust/<version>.snapshot.json` |
| 8 | `trust/timestamp.json` |

Files that the host already has with the same bytes are skipped, so a renewal
uploads a snapshot and a timestamp only. Each file is written as
`.<name>.<process>.partial` next to its place and renamed when complete.
Only `trust/timestamp.json` is ever replaced; nothing is deleted.

Until step 8, readers see the generation before, with all its details and
images. If a run stops, run it again with the same files: it uploads what is
missing and finishes. A stopped run may leave a `.partial` file; nothing
refers to it, and it can be deleted.

A new root takes effect as soon as it is there (step 4). When it replaces the
snapshot or timestamp key, clients that refresh between steps 4 and 8 find
the old timestamp signed by a key that is no longer trusted. They refuse it
and keep their saved catalog until step 8. A host that replaces the whole
site at once avoids this gap, except while a cache still serves the old
timestamp. Signer recovery is T10.

## Hosts that replace the whole site

GitHub Pages and similar hosts deploy a complete folder at once. The order
then does not matter within one deployment, but the content of each
deployment does. For T29:

- **Build each deployment from the last one.** Keep the deployed tree (for
  example in a branch or as the previous artifact), copy it, run `publish`
  into the copy and deploy the result. Starting from an empty folder loses
  the checks against reused numbers and drops files that clients need.
- **Never drop a file.** Every root stays, since a client that has not
  refreshed for a while follows them one by one. Details and images of
  earlier generations stay, since Deckly browses its saved catalog offline
  and loads them on demand. The trust documents of the generation before
  stay, since a client that read the old timestamp just before the switch
  asks for them next. Removing old details and images needs a rule for how
  old a saved catalog may be; that is the owner's decision.
- **Delete `.partial` files** before deploying.
- **One publication at a time.** The checks read the tree; they are not a
  lock. Two jobs that start from the same tree can both pass and publish
  different content under the same generation.
- **Keep the numbers.** The tree is the record of used generations and
  versions. If it is lost, continue above the last numbers that clients may
  have seen, which are in the served `trust/timestamp.json` and the snapshot
  it lists.
- **Caches.** Deckly asks for each file with `Cache-Control: no-cache` and
  must reach the host. Whether a CDN in front of the host honours that was
  not checked. A cached old timestamp is harmless, as every file it leads to
  stays. A cached "not found" for a new file would make refreshes fail until
  it expires; clients keep their saved catalog meanwhile. Check both against
  the real host.
- **Size.** Hosts limit the size of a site; check the current limit for
  GitHub Pages before relying on it. Approved images make up most of it.

## Tests

`crates/deckly-registry/tests/publish.rs` publishes the fixture registry,
starts a fixture HTTP server on `127.0.0.1` and reads the result with
`deckly_trust::Store` and `deckly_catalog::Client` over HTTP: the signed
snapshot, then every details document and image. It covers a stop after
every upload step, missing and substituted details and images in the
generated folder and on the host, a reused generation or version, and signed
documents that do not belong together. The keys come from
`deckly_trust::testing`, a development dependency only; `deckly-registry`
itself does not depend on `deckly-trust`.
