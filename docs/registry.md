# Registry records

```text
plugins/<plugin id>/plugin.json              who owns the ID
plugins/<plugin id>/releases/<version>.json  one candidate and its decision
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

`review` records a decision. It does not prove who made it: that is the
registry's branch protection and the approval work in T12.

## Commands

`deckly-registry validate <registry>` reports up to 100 problems with their
files (up to 1,024 bytes each). A rejected folder is not entered. Invalid
records can skip dependent checks; fix the reported problems and run again.

`deckly-registry generate <registry> <new-folder> [--previous <catalog.json>]`
does the same checks, then writes the catalog. The folder is complete or does
not exist. The same approved input gives the same bytes: the order of
packages, targets, sessions, tags and categories in a record does not matter,
and neither do candidates that are not approved. The order of actions and
screenshots is the author's and is kept.

`deckly-registry publish <generated-folder> <signed-folder> <site-folder>`
puts a generated catalog and its signed documents on a host folder, in an
order that keeps the previous generation readable until the new one is
complete. See [publishing.md](publishing.md).

`deckly-registry check <registry> <submitted-registry> <report-folder>
--submitter <GitHub account number>` checks one submitted release. See below.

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
- `publishers`: by publisher ID, the confirmed publishers. `account` is the
  number of the GitHub account that owns their repositories, `submitters` are
  other accounts that may submit for them, and `deckly` allows the Deckly
  badge and `com.deckly.*` IDs. `gh api users/<name> --jq .id` prints a
  number. Names are not used: they can change hands.

| Check | Blocks | Only warns |
| --- | --- | --- |
| Record | The rules on this page and the listing limits, other changed files, a version that was already decided | New name or license, dropped target, version below the published one |
| Publisher and ID | Not confirmed, submitter not allowed, changed publisher, repository or badge, namespace of another publisher, repository moved, renamed or not public | New listing, new publisher name, fork, archived |
| License | Not an SPDX expression, not on the OSI or FSF lists, no license file in the source | GitHub takes the file for another license or does not know it |
| Release | No tag `v<version>`, a tag on another commit, draft or pre-release | Not an immutable release |
| Package | Another address, size or SHA-256 | |
| Provenance | No signed evidence for this file, repository, commit and an approved builder | |
| Archive | Unsafe, repeated or case-colliding paths, links, encryption, data around the archive, more than 100 MB packed or 300 MB unpacked, 50,000 files | Programs that the manifest does not name, names that are not ASCII |
| Manifest | ID, version, name, license, protocol, actions or targets differ from the record, a program or image is missing, a program is for another system | Author is not the publisher's name, program not marked as executable |
| Images | Missing, not as recorded, not a valid still PNG, more than 4096 pixels wide or high, no permission, not used | No screenshots |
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
stays. Name, texts, images, actions and the Deckly range may be corrected.
Always pass it once a catalog is published. It sees one generation back: a
release withdrawn before that is protected by the review of this repository's
history only.

Moving a plugin to another publisher or repository is refused. It needs a
separate transfer review, which does not exist yet.
