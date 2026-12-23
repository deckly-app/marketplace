# Handoff from T02

T02 is deckly-app/Deckly#19. Contract: [catalog-v1.md](catalog-v1.md).
Records and commands: [registry.md](registry.md).

## T08: signed snapshots

- Sign the exact bytes of `catalog.json`. Every other file follows from it by
  hash. Verify before `Catalog::parse`.
- Put generation, issue time, expiry and scope in the signed document around
  the index, not in the index.
- `Client` takes a fetch function, so verification and a cache fit around it.
  `Catalog::parse` succeeding does not mean the catalog is authentic.
- The last accepted snapshot is a folder of files that never change under
  their name; only `catalog.json` is replaced.

## T11: checking a submission

- `deckly_registry::load` returns up to 100 problems with their files, for
  the report. Its records are the submission's input.
- Not checked yet: that the package, commit, publisher and license exist and
  match; the archive and its manifest; provenance; dependencies.
- Images: size, hash and the dimensions in the PNG header are checked. The
  pixels are not decoded.
- `publisher.id` is a name chosen by maintainers. Binding it to a GitHub
  account is open.

## T14: listing metadata

- The release record is what `validate --marketplace` has to be able to fill.
  From the manifest: `id`, `version`, `name`, `license`, `protocol`,
  `actions` and the triples in `programs`. From the listing metadata: the
  other texts, the Deckly range, Linux sessions, declared access and media.
  From a published release: `source.revision` and `packages`.
- `Release::problems` and `Details::problems` in `deckly-catalog` are the
  local checks, with the limits in `limits.rs`.
- Images are PNG only in v1. A manifest icon may be SVG, so the author needs
  a PNG as well.
- The listing description may have 5,000 characters, the manifest's 2,000.
- Tags must be `v<version>`, as the workflow from `deckly-cli create` uses.
- Categories are free text. A fixed list is an open decision.
