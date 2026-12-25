# Handoff from T12

T12 is deckly-app/Deckly#29. Rules: [registry.md](registry.md), from
"Replacing a submission" on. The code is `submission/pull.rs` (the pull
request), `submission/approve.rs` and `approval.rs` (the record) in
`crates/deckly-registry/src`; the tests are `tests/approval.rs`.

## Before the first approval: the owner's setup on GitHub

[owner-setup.md](owner-setup.md) has these steps in order, with those for
publishing.

Without these the rules hold only as long as everybody follows them.

1. Put real account numbers for `owner` and `maintainers` into `policy.json`.
   Changing that file is how somebody gets the right to approve.
2. Create three environments, each limited to the default branch. GitHub
   creates a missing one without any protection, so do this first:
   - `release-approval`: the maintainers as required reviewers.
   - `owner-authorization`: only the owner as required reviewer. Leave
     "Prevent self-review" off here, or the owner cannot use it.
   - `registry-write`: **no** reviewers, or the checks get old while it waits.
     It has the secret `REGISTRY_DEPLOY_KEY`, the private half of an SSH
     deploy key with write access. Do not store the key anywhere else.
3. Add a ruleset for the default branch: require a pull request, block forced
   pushes and deletion, and let only deploy keys bypass it. GitHub means every
   deploy key of the repository, so it must have no other with write access.
   Do not require a linear history. The workflow's own token cannot bypass a ruleset, which
   is why there is a key.
   The ruleset is on since 2026-12-25, with the check `Checks` required and
   nobody who can bypass it. Deploy keys have to be added to it together with
   the key; until then the write step of an approval is refused.
4. Other changes, such as to the policy or a tool, still need pull requests
   and a person who merges them. Whoever can merge there can write an approval
   by hand. Require a review for them, by the owner for `policy.json`,
   `.github` and `crates`.

The approver in the record is whoever started the workflow, not whoever
clicked in the environment.

## Not proven until it runs there

- Both workflows, the environments, and a push with the deploy key past the
  ruleset. The shell of the write step ran against local repositories only.
- That GitHub shows the pull request as merged after that push.
- That a workflow's token may read the activity log of a fork. A signed-in
  `gh` could: reading a pull request, its merge commit and who pushed was
  tried on a public repository, also for commits that a forced push replaced.
- How soon the log has a new push. Until then the check says to try again.

## T13: suspension and revocation

- An approval says that a release was let in. It says nothing about later:
  give suspension and revocation records of their own.
- Withdrawing a release by hand (`rejected`) keeps its approval, so changing
  it back by hand is valid again. A revocation has to win over an approval.

## T16: submitting through the CLI

- `check --submitter` needs no pull request, for use before opening one.
- Submit from a new branch and replace a candidate by pushing to it. Closing
  the pull request loses the list of replaced candidates; only GitHub has it
  then.
- Maintainers must not press "Update branch": they would be the ones who
  pushed.

## Open

- A rejection has no record of its own. Closing the pull request is one.
- Accounts listed as `submitters` count as independent when they had no part
  in this pull request.
- The name of a publisher is not bound to an approval, only its ID. Moving a
  plugin to another publisher makes its old approvals invalid until there is a
  transfer review.
- The approved builder is recorded. Removing it from the policy later does
  not withdraw what it built.
- A pull request that proposes a new ID counts as active when its author is
  any confirmed publisher, since nobody owns the ID yet.
