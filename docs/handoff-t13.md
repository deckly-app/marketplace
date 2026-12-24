# Handoff from T13

T13 is deckly-app/Deckly#30. Rules: [registry.md](registry.md#states) for the
records, [reporting.md](reporting.md) for reports,
[catalog-v1.md](catalog-v1.md#revocations) and
[signed-snapshots.md](signed-snapshots.md#what-stops-a-copy) for clients.

The code is `state.rs` in `crates/deckly-registry/src`, `revocations.rs` in
`crates/deckly-catalog/src`, and a second signed role in `deckly-trust`. The
demonstration with disposable keys, from the records to a client:

```sh
cargo test -p deckly-trust --test revocation
```

## Before reports can come in: the owner's setup

See the end of [reporting.md](reporting.md). Private vulnerability reporting is
the one that matters: until it is on, the private link does not work.

## T19 and T22: Deckly

There was no signed revocation document before this. It is a second role next
to `catalog-publisher`, as [handoff-t08.md](handoff-t08.md) proposed.

What Deckly pins today (`f385183`) reads the new publications: it ignores the
new role and fields, and offers neither suspended nor unlisted plugins. It also
shows no reasons and blocks nothing. The reverse does not hold: the new client
refuses a publication without revocations, and a state folder saved from one
has no catalog until the next refresh. Only test data is affected.

To adopt it, pin both crates to the new commit, then:

- `Catalog` has the new fields `unlisted` and `suspended`, and `Listing` has
  `deprecated`. Code that builds them, such as Deckly's fixtures, has to name
  them. `testing::Edition` has `revocations`, empty by default.
- **T22, updates:** find them with `catalog.update(id, host)`, not in
  `listings`, and allow them with `fresh.authorize_update(&offer)`. The offer
  can be the installed version or an older one: compare. Code that looks up
  the listing again, such as for its badge, has to use `catalog.all()`.
- **Suspended:** `catalog.search_suspended` finds what to show, with the
  reason. Do not mark installed copies as broken or stopped.
- **Deprecated:** show `listing.deprecated`. The replacement may be missing in
  the catalog, or have no release for this computer.
- **T19, revoked:** `snapshot.revocations().of(sha256)` with the SHA-256 of the
  package that a copy was installed from, so remember that for every copy. Ask
  at startup with `store.cached()`, after every refresh, and before an install,
  restore or rollback.
- `cached()` is an error when the saved file is damaged, and then nothing is
  known to be revoked. Remember on the copy itself that it was blocked. A
  complete refresh decides anew, in both directions: after a stolen signer was
  replaced, what only the thief revoked has to work again.
- The list comes with the catalog's snapshot. A refresh gets both or neither,
  so it must not depend on whether the user wants automatic updates.

## Open

- Who may decide what: one maintainer alone, or two, and who may revoke. The
  tool does not check `account` against `policy.json`.
- State records are written by hand. A workflow like the one for approvals
  could write them with the account that started it.
- How fast a revocation has to reach users decides how often Deckly refreshes
  and how long a publication is valid.
- A private way to reach the maintainers if GitHub's does not work.
- One key signs the catalog and the revocations. Another one for revocations,
  or a snapshot of their own, would be a change of the offline documents and
  the client.
- 10,000 revocations fit. After that the format has to change.
