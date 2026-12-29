# Registry records

```text
plugins/<plugin id>/plugin.json              who owns the ID
plugins/<plugin id>/releases/<version>.json  one candidate and its decision
plugins/<plugin id>/approvals/<version>.json who approved it, and what exactly
plugins/<plugin id>/states/<n>.json          what was decided later
plugins/<plugin id>/media/<name>.png         approved images
policy.json                                  whom and what maintainers trust
```

`fixtures/registry` has complete examples. Unknown fields and files are
errors, so that a misspelled restriction does not vanish. A record is at most
256 KiB. Use a fixed checkout while validating or generating. The registry
root and the folders and files read inside it must not be symbolic links.
These path checks do not protect against concurrent changes.

**plugin.json** has `id`, `badge`, `publisher` (`id`, `name`) and
`repository`.

**A release** has the fields of a [catalog release](catalog-v1.md), those of
its details document, and:

- `review`: `pending`, `approved`, `rejected` or `superseded`. Only
  `approved` releases enter the catalog. The others are checked all the same,
  except that their images may be missing.
- `media`: `icon`, `screenshots` and `banner`. Each names a `file` with its
  `sha256`, `bytes`, `width` and `height`. `redistributable` says that the
  rights holder permits a copy; an approved image needs it.

**An approval** is written by the approval workflow, never by hand. It has:

- `authorization`: `independent review`, or `owner authorization, no
  independent review`;
- `approver`, `approved_at`, and `run`, the workflow run;
- `pull_request`, `head` (its approved commit) and `registry` (the commit it
  was checked against);
- `submitter`, `pushers` (everybody who pushed to the branch), `publisher`
  and `publisher_account`. Accounts are GitHub's numbers;
- `builders` that built the packages, and `previous`, the published version
  it was compared with;
- `candidate`, and `files`: the submitted files with their SHA-256, which
  `candidate` is the SHA-256 of;
- `superseded`: the candidates that the pull request proposed before.

An `approved` release without a valid approval makes the whole registry
invalid. So does one that differs in any byte from the submitted record, apart
from `review`; the record names the packages and images by SHA-256. A changed
text therefore needs a new version. An approval stays when a release is
withdrawn, by changing `review` to `rejected`. The tool cannot see whether a
person wrote an approval by hand: only the workflow's key may write to the
default branch, see [handoff-t12.md](handoff-t12.md).

## States

What maintainers decide after an approval is a record of its own:

```json
{
  "id": "com.example.sky",
  "state": "suspended",
  "change": "set",
  "account": 11,
  "at": "2026-02-01T10:00:00Z",
  "reason": "Under review by the maintainers."
}
```

| `state` | Effect | More fields |
| --- | --- | --- |
| `unlisted` | Not shown, no new installs. Copies still update | |
| `deprecated` | Shown with the reason. Installs and updates go on | `replacement`: the ID of another plugin here, optional |
| `suspended` | Shown with the reason. No installs, updates or new submissions. Copies keep working | |
| `revoked` | One release leaves the catalog and its copies are blocked, for good | `version`, and `packages`: the SHA-256 of all its packages |

- The files are numbered from 1 without gaps, each later than the one before.
  Nothing is edited or deleted: to end a state, add a record with `change`
  set to `lift`. A revocation cannot be lifted.
- `account` is the GitHub number of the maintainer who decided. The tool
  cannot check who wrote it; the review of the pull request has to.
- `reason` is one line, at most 500 characters, and **public**. Users see it.
- The states are independent. A suspended plugin is shown as suspended, also
  when it is unlisted.
- A revocation is only for a release that has an approval, and names exactly
  its packages. It wins over the approval, whatever `review` says. The same
  package cannot come back as another version.
- A submission never adds, changes or removes these files. Maintainers do it
  in a pull request of its own, which a person reads and merges.

When to use which, and how to handle a private report:
[reporting.md](reporting.md).

## Commands

`deckly-registry validate <registry>` reports up to 100 problems with their
files (up to 1,024 bytes each). A rejected folder is not entered. Invalid
records can skip dependent checks; fix the reported problems and run again.

`deckly-registry generate <registry> <new-folder> [--previous <catalog.json>]`
does the same checks, then writes the catalog and `revocations.json`. The
folder is complete or does not exist. The same approved input gives the same bytes: the order of
packages, targets, sessions, tags and categories in a record does not matter,
and neither do candidates that are not approved. The order of actions and
screenshots is the author's and is kept.

`deckly-registry publish <generated-folder> <signed-folder> <site-folder>`
puts a generated catalog and its signed documents on a host folder, in an
order that keeps the previous generation readable until the new one is
complete. See [publishing.md](publishing.md).

`deckly-registry pages <generated-folder> <site-folder>` writes the
Marketplace website: the cards, a page for each plugin, and the page where a
README's button "Install in Deckly" leads. See
[publishing.md](publishing.md#the-website).

`deckly-registry check <registry> <submitted-registry> <report-folder>
--submitter <GitHub account number>` checks one submitted release before there
is a pull request. With `--pull-request <owner/registry> <number>` instead, it
checks that pull request. See below.

`deckly-registry approve <registry> <submitted-registry> <new-folder>
--pull-request <owner/registry> <number> --head <commit> --candidate <SHA-256>
--run <number> --authorization <kind>` checks it again and writes the files
that approve it to the new folder. Only the approval workflow has a use for it.

All exit with 0, with 1 for problems and with 2 for wrong arguments.

## Checking a submission

A submission is a copy of the registry with one new release record and its
images, and for a new plugin its `plugin.json`. The record's `review` is
`pending`. Anything else that differs is a blocker.

`check` takes a trusted checkout and the submitted one. Ownership, published
releases and policy are read from the trusted one only. It writes
`report.md`, for a comment, and `report.json`, replacing those of an earlier
run. It exits with 1 when there are blockers. The same input and the same
answers from outside give the same bytes. [An example](submission-report.md).

No submitted code is built or started, and no package is unpacked to disk.
It asks GitHub through `gh` (signed in; read access to public repositories is
enough) and RustSec through `cargo-audit` 0.23. Both are trusted programs on
PATH. Build evidence is checked by `deckly-verify-build`, compiled in from a
full commit of `deckly-app/plugin-workflows`.

`policy.json` in the trusted registry has:

- `builders`: the approved build workflows, each
  `owner/repository/.github/workflows/<file>.yml@<full commit>`.
- `maintainers`: the accounts that may approve submissions of others, and
  `owner`: the one account that may also authorize its own.
- `publishers`: by publisher ID, the confirmed publishers. `account` is the
  number of the GitHub account that owns their repositories, `submitters` are
  other accounts that may submit for them, and `deckly` allows the Deckly
  badge and `com.deckly.*` IDs. `gh api users/<name> --jq .id` prints a
  number. Names are not used: they can change hands.

| Check | Blocks | Only warns |
| --- | --- | --- |
| Record | The rules on this page and the listing limits, a suspended plugin, other changed files, a version that was already decided, an older open pull request for the plugin, earlier candidates that cannot be read | New name or license, dropped target, version below the published one |
| Publisher and ID | Not confirmed, submitter or the account that pushed the head not allowed, changed publisher, repository or badge, namespace of another publisher, repository moved, renamed or not public | New listing, new publisher name, fork, archived |
| License | Not an SPDX expression, not on the OSI or FSF lists, no license file in the source | GitHub takes the file for another license or does not know it |
| Release | No tag `v<version>`, a tag on another commit, draft or pre-release | Not an immutable release |
| Package | Another address, size or SHA-256 | |
| Provenance | No signed evidence for this file, repository, commit and an approved builder | |
| Archive | Unsafe, repeated or case-colliding paths, links, encryption, data around the archive, more than 100 MB packed or 300 MB unpacked, 50,000 files | Programs that the manifest does not name, names that are not ASCII |
| Manifest | ID, version, name, license, protocol, actions or targets differ from the record, a program or image is missing, a program is for another system | Author is not the publisher's name, program not marked as executable |
| Images | Missing, not as recorded, not a valid still PNG, more than 4096 pixels wide or high, no permission, not used, no screenshot | |
| Access | | New access or reason, new paid service, nothing declared |
| Dependencies | No `Cargo.lock`, a known vulnerability | Unmaintained, unsound or withdrawn crates, crates not from crates.io, no comparison with the published release |

A check that could not run, such as without a network, is a blocker, and the
report calls it not finished. The one exception is comparing dependencies
with the published release, which only helps the reviewer.

The checks do not show that a plugin is harmless. The report lists what a
person has to look for in the source.

`.github/workflows/check-submission.yml` runs `check` for a pull request and
keeps one comment with the report. A maintainer starts it by hand. The job
that reads the submission cannot write on GitHub, and the job that can sees
only the report. It has not run on GitHub yet, and works only once the
registry is at the top of this repository.

## Replacing a submission

A pull request is a submission, and a plugin has one active one: the oldest
open pull request that changes the plugin's folder. Others are refused, and
the report names the active one. Pull requests by accounts that may not submit
for the plugin do not count, so a stranger cannot block a publisher.

To replace a candidate, push to the same pull request: remove the old release
record and add the new one. The publisher's account and the listed submitters
may do that. Who pushed comes from GitHub's activity log of the branch, not
from the commits, whose authors can be made up. When the log does not name the
account behind the head, or has 100 or more pushes, the check stops.

The report compares with the last published release that is not revoked, never
with an earlier candidate, and lists the candidates that were replaced, also after a forced
push. When the last one is approved, the replaced versions are kept as
`superseded` records. One that the registry could not hold, or with the same
version as the approved one, is only listed in the approval.

## Approving a submission

1. Run "Check a submission". Read the report and the source.
2. Run "Approve a submission" with the pull request's number, and the head and
   candidate from the report. Whoever starts it is the approver.

It trusts no earlier report or comment. It checks everything again and
refuses when the head, the candidate or the registry changed, also while it
runs, and when a check has a blocker or did not finish. It cannot be run
again; start a new one. There is no way to override it.

| Approver | Candidate of others | Own candidate |
| --- | --- | --- |
| Maintainer | `independent review` | Refused |
| Owner | `independent review` | Only `owner authorization, no independent review` |
| Anybody else | Refused | Refused |

A candidate is somebody's own when they opened the pull request, ever pushed
to its branch, or have the publisher's account. The owner's authorization is
another choice in the form with another protected environment. It skips no
check, and the record says that there was no independent review.

The result is one commit on the default branch with the approved files. The
pull request's head is its second parent, so GitHub shows it as merged. **Do
not use GitHub's merge button**: the merged release would stay `pending`.

## Identity

- An ID belongs to one plugin, also when only the case differs. Action IDs
  start with the plugin ID and belong to one plugin.
- `com.deckly.*` IDs and the Deckly badge go together.
- A publisher ID has one display name. A repository has one publisher.
- A package belongs to one release. Its address is a file attached to the
  GitHub release `v<version>` of the plugin's repository, never `latest`.
- A version has one record. A rejected version is not reused with another
  package; the publisher raises the version. The tool can only check this for
  a version that was published.

With `--previous`, what the published catalog lists must still be recorded
with the same publisher ID, repository, packages, targets, source and
protocol. An approval can be withdrawn by changing `review`, but the record
stays.
Every state and revocation that is published also needs its record, with the
same time, reason and replacement; it may have been lifted. For that,
`revocations.json` has to be next to the given catalog.
Always pass it once a catalog is published. It sees one generation back: a
release withdrawn, or a state lifted, before that is protected by the review
of this repository's history only. So is `account`, which is not published.
Revocations are in every generation, so none can get lost.

Moving a plugin to another publisher or repository is refused. It needs a
separate transfer review, which does not exist yet.
