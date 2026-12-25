# Signed snapshots

How a client knows that a [catalog](catalog-v1.md) is authentic and current.
The client is `crates/deckly-trust`; `crates/deckly-signing` makes keys and
signs. There is no production key, root or host yet; everything here runs on
disposable keys. [owner-setup.md](owner-setup.md) is how that changes.

Signatures, roles, expiry and versions follow
[The Update Framework](https://theupdateframework.io) (TUF), as implemented by
[`tough`](https://github.com/awslabs/tough). There is no cryptography and no
signature format of our own.

## Roles

| Role | Key | Signs |
| --- | --- | --- |
| root | Owner, offline | The keys of the other roles, and the next root |
| targets | Owner, offline | That `catalog-publisher` may sign `catalog.json`, and `revocations` may sign `revocations.json` |
| `catalog-publisher` | Publishing job | The catalog: hash, size, issue time |
| `revocations` | Publishing job | The revocations: hash, size, issue time |
| snapshot, timestamp | Publishing job | Which documents are current, and until when |

`deckly-sign` uses one offline key for root and targets, and one key for all
roles of the publishing job. Keys are Ed25519, one signature for each role. The
client would accept separate keys too.

The publishing job can sign catalogs and revocations and nothing else. It cannot name other
keys, sign other files or extend its own delegation.

## Files

Paths are relative to the catalog's base address.

| Path | Changes |
| --- | --- |
| `trust/timestamp.json` | Replaced by every publication |
| `trust/<version>.snapshot.json` | Never |
| `trust/<version>.targets.json` | Never |
| `trust/<generation>.catalog-publisher.json`, `trust/<version>.revocations.json` | Never |
| `trust/<version>.root.json` | Never. All versions stay available |
| `<sha256>.catalog.json`, `<sha256>.revocations.json` | Never. The exact bytes of `catalog.json` and `revocations.json` |
| `details/`, `media/` | Never, as in the catalog format |

Upload `timestamp.json` last: until then readers see the generation before.
`deckly-registry publish` does this; see [publishing.md](publishing.md).

Deckly's additions to the TUF documents:

- `x-deckly-environment` in every root: `production` or `test`.
- `custom.issued` in the entry of `catalog.json`: an RFC 3339 time.
- The **generation** is the version of the `catalog-publisher` document. It
  goes up with every new catalog. Renewing the dates raises the versions of
  snapshot and timestamp only, so all other documents must be valid for
  longer than those two.

A number is used once, also when clients refused what it was used for. The
snapshot and timestamp must have the hash of every document they list; in TUF
that is optional.

## What is accepted

A client pins the first root and follows it: each later root has to be the
next version, signed by the one before, and for the same environment. It then
refuses a snapshot when any of these is true:

- A signature, hash or version does not match, or a file is missing.
- A document has expired, also when that happens while the rest loads.
- All documents together would stay current for more than 30 days from now.
- The catalog was issued after it expires.
- A version is lower than one that was seen before, or has other content.
- There is not exactly one `catalog-publisher`, its delegation covers more
  than `catalog.json`, or another role lists that file too. The same for
  `revocations` and `revocations.json`.
- A package that the last accepted snapshot revoked is not revoked any more,
  and the same keys sign the timestamp and snapshot.
- The root does not ask for consistent snapshots.
- The computer's clock is before the last successful check, or more than ten
  minutes before the issue time.
- `Catalog::parse` refuses the catalog, or `Revocations::parse` the
  revocations.

The 30 days are about the first document to expire, counted from the check.
They limit how long a host can withhold news. They do not limit a single
document, or the time since the catalog was issued: an unchanged catalog can
be renewed for years.

A document has at most 64 KiB, a catalog 16 MiB, the
revocations 8 MiB. A snapshot has at most 16
distinct metadata paths besides roots. Repeated delegations can make
`tough` process a document more than once, but it is downloaded only once per
refresh. At most 256 roots can follow the pinned one across all refreshes.
The client itself stops reading a file at its limit. The sizes in
the signed documents are upper bounds, as in TUF; the hashes fix the content.

When a root changes the snapshot or timestamp role or its keys, versions may
start again. Otherwise a thief who signed the highest possible version would
lock out the new signer. This also applies if a root lists a key ID but omits
the key itself. That key cannot authorize documents until a later root
restores it.

## What is remembered

The store's folder has two files. Each is written next to the old one and
renamed, so it is always complete.

| File | Content | Without it |
| --- | --- | --- |
| `trust.json` | All roots since the pinned one, the newest timestamp and snapshot documents, the time of the last successful check | Nothing is accepted |
| `accepted.json` | The last accepted snapshot, with its roots and signed files as they came | Nothing can be browsed until the next refresh |

Each new root is saved to `trust.json` before the next request. The timestamp
and snapshot are saved together **after** loading finishes, including when a
later download or check fails. Until that write, an older authorization can
still pass, and a process that stops mid-refresh can lose the new versions.
Put a time limit on requests. `accepted.json` changes last, only on success.

The record keeps each signed document as separate JSON text so the record's
nesting does not count against the document's parsing limit. Before replacing
the record, the client decodes the proposed bytes, checks that the roots match
the chain it verified and verifies the documents under the last root. It can
also read earlier records with embedded documents.

Reading either file verifies it again from the pinned root, without the dates.
`accepted.json` does not need the other file: browsing goes on when
`trust.json` is damaged or lost. Both refresh and offline browsing need a
writable system temporary directory for `tough`'s verification files.

## What allows an install

A saved snapshot never does. The result of a refresh does, and what it
authorized, until the first of these:

- Its first document expires. This is final, also if the clock is set back.
- The store saves a newer root, timestamp or snapshot. This includes a
  refresh by another process, and one that failed after it saw them.
- `trust.json` is damaged or lost.

It also names a suspension or revocation as the reason of a refusal.
`authorize` is for new installs. `authorize_update` is for a plugin that the
user already has, and allows unlisted ones too.

## What stops a copy

Only `Snapshot::revocations`, and unlike an install that needs no fresh
snapshot: the saved one counts offline, after a restart and after it has
expired. An older snapshot is refused, and so is a newer one from the same
signer that lacks a revocation. A signer that the offline root replaced loses
its say, also about what it revoked. Clients then follow the new signer's
list, which comes from the registry's records.

A client learns of a revocation at its next refresh, so a host that withholds
news also withholds these.

## What this does not protect against

- **Losing both files.** An empty folder is a first start: versions and
  replaced keys are forgotten, back to the pinned root. The same goes for
  losing `trust.json` before a first catalog was accepted. A damaged `trust.json`,
  or one that is missing next to `accepted.json`, is an error instead. The only
  way out of that error is to delete the folder, so it has to be the user's
  decision.
- **Losing `accepted.json`, or damage to it.** It has the only list of
  revocations. Until the next refresh nothing is known to be revoked, and that
  refresh cannot notice when the same signer dropped one.
- **Programs that can change the user's files.** They can put an older copy
  of both files back, or change the version numbers.
- **A host that withholds news.** It can repeat the last publication until
  that expires, and a client cannot tell. With a stolen signer's key it can
  also hide the signer's replacement, until the root or targets document
  expires. See [signer-recovery.md](signer-recovery.md).
- **A wrong clock.** The clock is compared with the last successful check. If
  it is set back to a time after that, a refresh does not notice.
- **A power failure on Windows.** File contents are flushed before a rename,
  but Windows documents no way to flush the rename itself. The client flushes
  the renamed file, which is the most it can do without unsafe code. If the
  rename is lost all the same, the previous complete file is back, and with it
  the previous versions. This was not tested, on any system.
- **An install that has already begun.** A check answers for that moment.

## Test and production

`TrustRoot::production()` is an error until the owner provisions a root.
`TrustRoot::test` and the signer in `deckly_trust::testing` exist only with the
feature `test-trust`, which a Deckly release must not enable. With it,
production still refuses a root that says `test`, and the reverse.

The test signer makes its keys in memory and has no way to save them.

`deckly-sign` can save keys, so it has the environment in every file: in the
first line of a private key, in the `.pub` file and in every root. The normal
build makes, reads and signs `production` only, and `sign` and `verify` also
need the root that is built into `TrustRoot::production()`. A build with
`test-trust` does all that for `test` only. No build does both, and CI also
checks the build without the feature.

## Key files

| File | Content |
| --- | --- |
| Offline key | PKCS #8, encrypted with a passphrase of at least 16 characters: scrypt (N = 2^17, r = 8, p = 1) and AES-256-CBC, by the crate `pkcs8` |
| Signer's key | PKCS #8, **not encrypted**: the publishing job has nobody to type a passphrase. It is made to be moved into a GitHub secret and deleted |
| `<key>.pub` | The public half as JSON. Not secret |

A private key is written once, to a new file that only its owner can read
(mode 600), and never inside a git repository. The tool refuses to use one that
other users can read. It never prints a key, takes none on the command line, and
asks for the passphrase without showing it. On Windows it makes no keys, as it
could not keep the file private there. The format of the encrypted file has no
checksum of its own: a wrong passphrase and a damaged file look the same.
