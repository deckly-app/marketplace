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
  `<sha256>.catalog.json`, `<sha256>.revocations.json` and `trust/`, laid out
  as on the host.
- `<site-folder>` is what the host serves: the files of every earlier
  publication. It is created if it does not exist, with its parents. Its `trust`, `details`
  and `media` folders must be real folders, not links.

One publication to a site runs at a time. It holds the lock file
`.<site-folder name>.publish.lock` next to the site folder from its checks
to its last upload; a second one stops with an error. The lock file is not
part of the site.

## What is checked first

Nothing is written when any of these fails:

- Every details document and image that the catalog names is in the
  generated folder, with its recorded size and SHA-256. Each details
  document is within the format's limits. The folder has nothing else.
- The signed catalog and revocations are the generated `catalog.json` and
  `revocations.json`, byte for byte. The catalog lists nothing that is revoked.
- The timestamp lists a snapshot that is there, with its version and hash.
  The snapshot lists documents that are there, with their versions and
  hashes. The `catalog-publisher` document lists the generated catalog, and
  the `revocations` document the generated revocations. No
  other documents are in the signed folder. Roots are numbered from 1 without
  gaps. Each document, roots included, has at most 64 KiB.
- Each root is a root, has the version of its file name and names the same
  `x-deckly-environment` as the first.
- No file that the host has would get other content. In particular, a
  generation never gets another `catalog-publisher` document.
- Compared with the host's current publication: the timestamp version is
  higher, the generation and the snapshot version are not lower, and the
  snapshot lists every role that the host's lists, none with a lower
  version.
- Every revocation that the host has is still there, unless a new root
  replaces the timestamp or snapshot key. Then nothing here notices a lost
  revocation; `generate --previous` does.
- The host has no root that the signed folder lacks.
- The host as it would be after the upload verifies the way Deckly verifies
  it, with `tough`: signatures, keys, hashes and versions, then Deckly's own
  rules from [signed-snapshots.md](signed-snapshots.md). Every root is for
  `production` or `test` and asks for consistent snapshots. There are at most
  16 documents besides roots, each listed with its hash. One
  `catalog-publisher` signs only `catalog.json`, and one `revocations` only
  `revocations.json`. Nothing has expired, the
  issue time is before the first expiry and at most ten minutes ahead, and
  the publication is current for at most 30 days. This runs twice: as a client that read the
  host's current publication, starting from the newest root that this
  publication verifies with, and as a new client starting from
  `trust/1.root.json`. For a first publication only the second runs, from
  the root being published.
- Reading the host works. Only "not found" counts as a missing file; any
  other error stops the publication.

The second last check trusts the host's own first root, not a pinned one: it
finds mistakes, not a host that was taken over. Unsigned `catalog.json` and
`revocations.json` are never published; nothing could check it. `deckly-registry` uses `tough`
directly for this, and so needs a C compiler to build, as `deckly-trust`
does. It does not depend on `deckly-trust`.

## Upload order

| Step | Files |
| --- | --- |
| 1 | `media/<sha256>.png` |
| 2 | `details/<sha256>.json` |
| 3 | `<sha256>.catalog.json`, `<sha256>.revocations.json` |
| 4 | `trust/<version>.targets.json` |
| 5 | `trust/<generation>.catalog-publisher.json`, `trust/<version>.revocations.json` and other roles |
| 6 | `trust/<version>.snapshot.json` |
| 7 | `trust/<n>.root.json`, from the lowest new one |
| 8 | `trust/timestamp.json` |

Files that the host already has with the same bytes are skipped, so a renewal
uploads a snapshot and a timestamp only. Each file is written as
`.<name>.<process>.partial` next to its place, flushed and renamed when
complete; then its folder is flushed before the next upload, so a power
failure cannot keep the timestamp without what it leads to. Windows
documents no way to flush a rename; there only the file is flushed under its
new name. Only `trust/timestamp.json` is ever replaced; nothing is deleted.
Right before it is replaced, it is compared with the one that was checked.
If something else changed it meanwhile, it is left alone and the run stops.

Until step 8, readers see the generation before, with all its details and
images. If a run stops, run it again with the same files: it uploads what is
missing and finishes. A stopped run may leave a `.partial` file; nothing
refers to it, and the next run that uploads something deletes it.

If the host lost a signed document of its current publication, other
publications are refused. Publish the current one again first: it puts back
what is missing. That works until it expires; after that, copy the missing
file from its signed folder by hand.

**The exception: a signer change.** A new root takes effect as soon as it is
there (step 7). When it replaces the snapshot or timestamp key, the old
timestamp no longer verifies. Between steps 7 and 8, and after a run that
stopped there, no client can refresh: one with a saved catalog keeps
browsing it, a new one has nothing. Roots go up last for this reason; the
gap cannot be closed file by file. Run the publication again to close it.
A host that replaces the whole site at once does not have this gap, except
while a cache still serves the old timestamp. Signer recovery is T10.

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
- **Delete `.partial` files** before deploying a tree where a run stopped.
- **One publication at a time.** The lock covers one folder on one
  machine. Two jobs that start from copies of the same tree can both pass
  and publish different content under the same generation. Run deployments
  one after the other, for example with a concurrency group.
- **No links.** Git stores symbolic links; `publish` refuses them in the
  site's folders.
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
every upload step, with and without a signer change, missing and substituted
details and images in the generated folder and on the host, a reused
generation or version, signed documents that do not belong together or that
clients would refuse, wrong roots, overlapping publications, unreadable
hosts, hosts that lost a document, and linked folders. One test gives the
same publications to `deckly_trust::Store` and to the publisher, and both
have to agree on each. The keys come from `deckly_trust::testing`, a
development dependency only. That folders are flushed is not tested.
