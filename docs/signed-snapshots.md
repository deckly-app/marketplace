# Signed snapshots

How a client knows that a [catalog](catalog-v1.md) is authentic and current.
The code is `crates/deckly-trust`. There is no production key, root or host
yet; everything here runs on disposable keys.

Signatures, roles, expiry and versions follow
[The Update Framework](https://theupdateframework.io) (TUF), as implemented by
[`tough`](https://github.com/awslabs/tough). There is no cryptography and no
signature format of our own.

## Roles

| Role | Key | Signs |
| --- | --- | --- |
| root | Owner, offline | The keys of the other roles, and the next root |
| targets | Owner, offline | That `catalog-publisher` may sign `catalog.json` |
| `catalog-publisher` | Publishing job | The catalog: hash, size, issue time |
| snapshot, timestamp | Publishing job | Which documents are current, and until when |

The publishing job can sign catalogs and nothing else. It cannot name other
keys, sign other files or extend its own delegation.

## Files

Paths are relative to the catalog's base address.

| Path | Changes |
| --- | --- |
| `trust/timestamp.json` | Replaced by every publication |
| `trust/<version>.snapshot.json` | Never |
| `trust/<version>.targets.json` | Never |
| `trust/<generation>.catalog-publisher.json` | Never |
| `trust/<version>.root.json` | Never. All versions stay available |
| `<sha256>.catalog.json` | Never. The exact bytes of `catalog.json` |
| `details/`, `media/` | Never, as in the catalog format |

Upload `timestamp.json` last: until then readers see the generation before.

Deckly's additions to the TUF documents:

- `x-deckly-environment` in every root: `production` or `test`.
- `custom.issued` in the entry of `catalog.json`: an RFC 3339 time.
- The **generation** is the version of the `catalog-publisher` document. It
  goes up with every new catalog. Renewing the dates raises the versions of
  snapshot and timestamp only.

## What is accepted

A client pins the first root and follows it: each later root has to be signed
by the one before. It then refuses a snapshot when any of these is true:

- A signature, hash, size or version does not match, or a file is missing.
- A document has expired, or claims to be current for more than 30 days.
- A version is lower than the accepted one, or the same generation has other
  bytes.
- The delegation covers more than `catalog.json`, or another role lists it.
- The root is for another environment, or does not ask for consistent
  snapshots.
- The computer's clock is before the last successful check, or more than ten
  minutes before the issue time.
- `Catalog::parse` refuses the catalog.

A document has at most 64 KiB, a catalog 16 MiB, and 256 roots can follow the
pinned one.

When a root replaces the snapshot or timestamp key, versions may start again.
Otherwise a thief who signed the highest possible version would lock out the
new signer. The old key is refused from then on.

## What is remembered

`accepted.json` in the store's folder has the signed files as they came and
the time of the last check. It is written next to the old file and renamed.
A client that cannot write it does not accept the snapshot.

Reading it verifies everything again from the pinned root, without the dates.
A damaged file is an error, not a fresh start: a client that forgot its
versions would accept an older snapshot. Deleting the folder does forget them.
This protects against a bad host or network, not against programs that can
change the user's files.

## Test and production

`TrustRoot::production()` is an error until the owner provisions a root.
`TrustRoot::test` and the signer in `deckly_trust::testing` exist only with the
feature `test-trust`, which a Deckly release must not enable. With it,
production still refuses a root that says `test`, and the reverse.

The test signer makes its keys in memory and has no way to save them.
