# Publishing a snapshot

How a generated catalog and its [signed documents](signed-snapshots.md) get
onto a host, so that readers always find one complete generation. The code is
`crates/deckly-registry/src/publish.rs`; the documents are signed by
`crates/deckly-signing`. The production host will be
[GitHub Pages](#github-pages). It is not turned on yet: the tests publish to a
folder that a fixture server serves on a loopback port, with disposable keys.

```sh
deckly-sign sign <generated-folder> <trust-folder> <site-folder> <signed-folder> --days 28
deckly-registry publish <generated-folder> <signed-folder> <site-folder>
deckly-sign verify <trust-folder> <site-folder or https address> --before <site-before>
```

- `<trust-folder>` has all roots and targets documents, which the owner signs
  offline: `trust` at the top of this repository.
- `sign` takes the key from the variable `DECKLY_SIGNING_KEY`, or from
  `--key <file>`. Its version is one above every version that the site folder
  has. An unchanged catalog keeps its generation; a changed one gets that
  version as its generation, so generations can skip numbers. The very first
  time needs `--first`.
- `verify` is Deckly's own client with the root that is built into it. It
  reads all roots, the snapshot, and every details document and image: as a new
  client, and as one that has read `<site-before>`.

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

## The website

`deckly-registry pages <generated-folder> <site-folder>` writes the Marketplace
as a website next to the catalog. The workflow runs it after `publish`, so a
newly listed plugin is on the site with the publication that lists it. Its
author does nothing.

| Address | Page |
| --- | --- |
| `index.html` | A card for every plugin, by name |
| `categories/<category>/` | The cards of one category |
| `plugins/<id>/` | Everything about a plugin that Deckly shows, with **Open in Deckly** (`deckly://install/<id>`), **Get Deckly** and the line for the README |
| `install/<id>/` | Opens the plugin in Deckly by itself |
| `buttons/` | The pictures for READMEs |
| `web/` | The style, the scripts, and small pictures for the cards |

- The button **Install in Deckly** in a README leads to `install/<id>/`, as
  GitHub removes `deckly:` links from READMEs. That page opens the link by
  itself (`http-equiv="refresh"`), so who has Deckly gets there with the one
  click in the README, after the browser's own question. Who does not have it
  stays on the page. For a suspended or unlisted plugin it leads to
  `plugins/<id>/`, which says why. No other page opens anything by itself.
- The site may use web languages, but keeps to two small scripts without
  packages in `crates/deckly-registry/src/pages`. Without them everything can
  still be read. `theme.js` keeps the choice of **Auto**, **Light** or **Dark**
  in the browser. `site.js` searches the cards of the page with the rules of
  `Catalog::search`: keep the two alike. It loads and sends nothing.
- A page cannot tell whether Deckly is installed. When it keeps the focus after
  **Open in Deckly**, it suggests **Get Deckly**. It says from which version on
  Deckly opens the links: `FIRST_DECKLY` in
  `crates/deckly-registry/src/pages.rs`.
- A suspended plugin has a card that says so. An unlisted one has only its
  page. Neither has the link. A plugin that is not in the catalog has no page.
- The pages are not signed, and Deckly never reads them. Somebody who can
  change them can send people elsewhere, as with any web page, but a link only
  names an ID, and Deckly shows and installs from the signed catalog alone.
- Unlike the signed files, they are replaced with each publication, so a change
  of the site is seen after the next one. The addresses of `plugins/`,
  `install/` and `buttons/` never change: READMEs of other people refer to them.

To look at the site locally:

```sh
cargo build -p deckly-registry
target/debug/deckly-registry generate . /tmp/generated
cp -R /tmp/generated /tmp/site
target/debug/deckly-registry pages /tmp/generated /tmp/site
python3 -m http.server --directory /tmp/site
```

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
deployment does. What such a host needs:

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
  must reach the host. GitHub Pages does not honour it, see below. A cached old timestamp is harmless, as every file it leads to
  stays. A cached "not found" for a new file would make refreshes fail until
  it expires; clients keep their saved catalog meanwhile.
- **Size.** Hosts limit the size of a site. Approved images make up most of it.

## GitHub Pages

The workflow **Publish the catalog** (`.github/workflows/publish-catalog.yml`)
publishes to <https://deckly-app.github.io/marketplace/>. A maintainer starts it
by hand on the default branch. **It has never run on GitHub**: until the owner
has done [owner-setup.md](owner-setup.md), it stops in the first job.

| Job | Does | Can use |
| --- | --- | --- |
| Generate | Builds the tools, gets the last site from the branch `catalog-site`, generates with `--previous` | Nothing secret. Reads the repository |
| Sign | Runs the finished `deckly-sign sign` | The signer's key, in the environment `catalog-signing` |
| Check | Runs `publish` and `pages` into the site, and `verify` on all of it | Nothing |
| Record | Commits the new site to `catalog-site` | May write to the repository |
| Deploy | Replaces the site on GitHub Pages | May deploy, in the environment `github-pages` |
| Verify the host | Runs `verify` on the real address, for up to 25 minutes | Nothing |

- **A job that fails stops the ones after it.** Before Deploy, the host has not
  changed. When Deploy itself fails, GitHub keeps the last deployment.
- **The branch is the record.** It has every file that was ever meant for the
  host, also of a deployment that failed. The next run goes on from it, above
  all its numbers. Never delete it or push to it by hand, except to restore it
  as in [signer-recovery.md](signer-recovery.md#steps). If the branch and the
  host are both lost, so are the numbers; then only a new signer lets clients
  start again.
- **Run it anew after a failure**, or only the failed jobs of the newest run.
  Deploy refuses to bring back a site that is no longer the newest record.
- **Renew.** A publication ends after 28 days (`VALID_DAYS` in the workflow).
  Then nobody can install until there is a new one. Run it every three weeks
  at the latest, also when nothing changed. Nothing reminds you.

What GitHub Pages cannot do. Observed on 2026-12-25 at
`deckly-app.github.io/Deckly/`, with `curl`:

- **It ignores `Cache-Control: no-cache`.** It sends `max-age=600`, and an edge
  server answered such a request from its cache. So a client can read the
  publication before for about ten more minutes, on top of its own schedule:
  **a revocation can arrive that much later.** Nothing wrong is accepted: the
  older publication is complete and still valid.
- **It caches "not found" too**, also with `no-cache`: the same cached answer
  was still there after 9.5 minutes. Every client asks for the next root at
  each refresh, so a new root can stay "not found" for a while. After a **signer
  change** a client can then get the new timestamp without the new root. It
  refuses that and keeps its saved catalog, installs nothing, and works again
  when the cache has expired. A thief's publication can also be believed for
  that much longer.
- **The order of files cannot be kept**, as the whole site changes at once.
  That is better than the order, except for the mixed answers above. Whether all
  edge servers change at the same moment was not observed.

Limits, from GitHub's documentation on the same day: a site has at most 1 GB,
100 GB of traffic a month is a soft limit, and a deployment may take 10 minutes.
The workflow stops at 900 MB. The first real host check shows whether the
25 minutes are enough.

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
