# Handoff from T11

T11 is deckly-app/Deckly#28. Rules and commands: [registry.md](registry.md).
Example: [submission-report.md](submission-report.md).

The code is `crates/deckly-registry/src/submission`. `submission::check`
returns a `Report`; `submission::write` saves it. Everything from outside goes
through the trait `Outside`, so tests need no network: see `Submission` in
`crates/deckly-registry/tests/submitted`.

## T12: exact candidates and approval

- `candidate` in `report.json` is a SHA-256 over all files the submission
  changes. Bind an approval to it: any change of a submitted file changes it.
  It does not cover the trusted registry, the advisories or GitHub's answers,
  so check again right before a merge.
- `--submitter` is the account that opened the pull request. Who pushed the
  latest commit, racing pull requests and who may approve are not checked.
- The report links the source changes since the last published release. A
  release is compared with the highest approved version.
- `check` does not object to replacing a version that is still `pending` in
  the trusted registry.
- The comment starts with `<!-- deckly-submission-report -->`. Anybody can
  write that line, so only the bot's own comment is replaced. When a run
  fails before there is a report, the old comment stays: compare `candidate`.
- The workflow has no pull request trigger. A `pull_request` run uses the
  workflow file of the submission, so its report could be forged.

## T13: suspension and revocation

- Neither has a place in the records yet. `check` does not know that a listing
  is suspended, and would report on a new release for it as usual.
- `published` in `submission/mod.rs` reads the trusted records of the plugin;
  such a state belongs there.

## T15: publishing a GitHub release

A release passes when:

- the tag is `v<version>` and names the commit that the package was built from;
- it is not a draft or pre-release. Turn on immutable releases for the
  repository: otherwise the report warns;
- the package is attached to it, comes unchanged from the approved build, and
  that build ran for the same commit. A rebuilt or repacked file has no
  evidence;
- the source at that commit has a license file and a committed `Cargo.lock`
  without known vulnerabilities.

## T16: submitting through the CLI

- `deckly-cli validate --marketplace` checks the author's texts and images.
  A submission adds the source commit, and the address, size and SHA-256 of
  the package, with `review` set to `pending`. It changes nothing else, and
  comes from a branch that is up to date.
- The license must be an SPDX expression from the OSI or FSF lists. The
  preflight does not check that yet.
- The first submission of a publisher needs a maintainer to add their account
  number to `policy.json` first, in a change of its own.

## Open

- The build's evidence does not say which folder was built, so all
  `Cargo.lock` files of the source count, at most 8.
- Services in the manifest are shown but not compared: the catalog does not
  record them.
- Advisories cover crates only, not C libraries or programs a plugin starts.
- `gh` and `cargo-audit` have no time limit here; the workflow has one.
- The `zip` version is pinned to the one Deckly uses, so both read an archive
  alike. Change both together. The same holds for `deckly-plugin-protocol`.
