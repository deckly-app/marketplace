# Handoff from T28

T28 is deckly-app/Deckly#45. The [runbook](runbook.md) is the result, and
`crates/deckly-registry/tests/drill.rs` is its drill.

## T19: Deckly (deckly-app/Deckly#36)

- A mark on a copy that it is blocked must end when a complete refresh no longer
  lists its package. Otherwise what a thief revoked stays blocked for ever.
  After an error, or offline, keep the mark.
- `catalog.update` can offer a release that the same snapshot revokes, when a
  thief or a mistake lists both. Only `authorize` and `authorize_update`
  refuse it, so do not show an offer as installable without them.
- When it works, add the check on a real computer to the runbook, section 8.

## T29: production

> **Done in part on 2026-12-25.** The signing tool and the publishing workflow
> are there: `crates/deckly-signing` and `.github/workflows/publish-catalog.yml`.
> What is left is the owner's, in [owner-setup.md](owner-setup.md).

Replace each **[no tool yet]**, **[no host yet]** and **[no job yet]** in the
runbook with a command, and do the drill again with the real tools and
disposable keys.

## Gaps that could be closed

They are in the runbook under "Known gaps". Proposals, none of them done:

- Keep the list of revocations in `trust.json` too, or in a file of its own, so
  that a damaged `accepted.json` does not lose it.
- Let `publish` refuse a lost revocation also after a signer change, unless the
  maintainer names it.
- A record that revokes a package by its SHA-256 without an approval, for
  packages that only a thief listed. The format for clients can already say it.
