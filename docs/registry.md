# Registry records

```text
plugins/<plugin id>/plugin.json              who owns the ID
plugins/<plugin id>/releases/<version>.json  one candidate and its decision
plugins/<plugin id>/media/<name>.png         approved images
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

All exit with 0, with 1 for problems and with 2 for wrong arguments.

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
