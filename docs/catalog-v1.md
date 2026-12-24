# Catalog format v1

The contract between the registry and everything that reads its catalog. The
types are in `crates/deckly-catalog/src/lib.rs`, the bounds in `limits.rs`.
The format has its own number: it does not follow the versions of Deckly, the
SDK or the plugin protocol.

## Files

Paths are relative to the catalog's base address. The catalog never contains
that address, so its host can change.

| Path | Content | Loaded |
| --- | --- | --- |
| `catalog.json` | The index | Once per refresh |
| `revocations.json` | The releases that must not run | Once per refresh |
| `details/<sha256>.json` | One release's longer texts and image references | When it is shown |
| `media/<sha256>.png` | One approved image | When it is shown |

A file's name is the SHA-256 of its bytes. The index gives the hash and size
of each details document and icon; a details document gives those of its
screenshots and banner. A client checks both before it uses a file, so
trusting the bytes of `catalog.json` is enough to trust its details and images.
`revocations.json` is signed on its own.

Search, selection and update checks use the index only. A client must not
send queries or installed plugin IDs anywhere.

## Index

```json
{
  "format": 1,
  "listings": [{
    "id": "com.example.sky",
    "publisher": { "id": "example-sky-labs", "name": "Example Sky Labs" },
    "badge": "community",
    "repository": "https://github.com/deckly-fixtures/sample-sky",
    "releases": [{
      "version": "0.0.2",
      "name": "Sample Sky",
      "summary": "One line.",
      "license": "MIT",
      "categories": ["information"],
      "tags": ["forecast"],
      "actions": [{ "id": "com.example.sky.radar", "name": "Storm Radar" }],
      "deckly": { "min": "0.0.6", "below": "0.1.0" },
      "protocol": 1,
      "source": { "repository": "https://github.com/...", "revision": "<full commit hash>" },
      "packages": [{
        "url": "https://github.com/.../releases/download/v0.0.2/sky.decklyPlugin",
        "bytes": 1300000,
        "sha256": "<64 lowercase hex digits>",
        "targets": [
          { "target": "x86_64-unknown-linux-gnu", "sessions": ["wayland"] },
          { "target": "x86_64-pc-windows-msvc" }
        ]
      }],
      "icon": { "sha256": "...", "bytes": 136, "width": 64, "height": 64 },
      "details": { "sha256": "...", "bytes": 700 }
    }]
  }]
}
```

- `id`, `version`, `license`, `protocol`, `actions[].id` and the triples in
  `targets` mean what they mean in `deckly-plugin.json`.
- `publisher.id` identifies the publisher. `publisher.name` is only shown.
- `badge` is `deckly` or `community`. It comes from the registry, never from
  a manifest.
- Texts belong to a release, so an older release is searched and shown as it
  was approved.
- `deckly.min` is the first Deckly version that works, `deckly.below` the
  first that no longer does. `below` is optional.
- A release has one or more packages. A package covers one or more targets,
  and a target appears once in a release.
- `sessions` is required for Linux targets (`x11`, `wayland` or both) and
  absent for others.
- `version`, `deckly.min` and `deckly.below` are stable versions: no
  pre-release or build part.

The details document has `id`, `version`, `description`, `changelog`,
`access` (`what` and `why`), `paid_services`, `support_url`, `screenshots`
and optionally `banner`. Its `id` and `version` must be those of the release
that refers to it.

## Listings that are not on offer

```json
{
  "format": 1,
  "listings": [{ "id": "...", "deprecated": {
    "since": "2026-02-01T10:00:00Z", "reason": "One line.", "replacement": "com.example.dice"
  } }],
  "unlisted": [{ "since": "...", "reason": "...", "listing": { } }],
  "suspended": [{ "since": "...", "reason": "...", "listing": { } }]
}
```

All of these fields are optional and left out when empty. A `listing` in
`unlisted` or `suspended` has the form of one in `listings`, and a plugin is in
only one of the three lists.

- `deprecated`: show the reason, and `replacement` if the catalog has it.
  Installing and updating go on.
- `unlisted`: do not show it and do not install it. Update the copies that the
  user has.
- `suspended`: show it with the reason. Neither install nor update it. Copies
  that the user has keep working.

A reader that does not know these fields finds neither an unlisted nor a
suspended plugin in `listings`, and so offers neither. That is why they are
not marks on a listing, and why the format is still 1.

## Revocations

```json
{
  "format": 1,
  "revocations": [{
    "id": "com.example.sky",
    "version": "0.0.2",
    "packages": ["<SHA-256 of a package file>"],
    "reason": "One line.",
    "since": "2026-02-01T10:00:00Z"
  }]
}
```

This file has its own `format`. The SHA-256 of the package decides, not the ID
or version: compare it with the one an installed copy came from. A copy whose
package is listed must not run, start again, or be installed or restored.
Everything else goes on, also other releases of that plugin. The list only
grows, up to 10,000 releases. A revoked release is not in the catalog.

## Choosing a release

A release works on a computer when all of these hold:

1. The running Deckly is at least `deckly.min` and below `deckly.below`.
2. `protocol` is at most the newest protocol that Deckly speaks.
3. A target fits: the exact triple, else the first in alphabetical order for
   the same processor and system. This is how Deckly picks the program to
   start, so a `musl` build is offered to a `gnu` Deckly.
4. That target has no `sessions`, or they include the current one. An unknown
   session never fits a Linux target.

The offer is the highest version that works, compared as semantic versions.
The order of the file means nothing. A release that drops a target therefore
leaves the one before it on offer there.

Search takes the offered release of each listing and keeps those where every
word of the query occurs, ignoring case, in the ID, publisher, name, summary,
a category, a tag or an action name. Matches in the name come first, then the
order is by name and ID.

## Changing the format

- Readers ignore unknown fields. Information that a client can miss without
  harm may be added as a new field.
- Anything that restricts who may install a release, and any new value for
  `badge` or `sessions`, needs a new `format`: an older client would ignore
  it and offer something that does not work.
- Readers refuse a `format` they do not know, before reading the rest.
- Readers refuse a catalog as a whole when any part breaks a rule.

## What v1 does not have

A generation number, a date, an expiry and signatures. They would make the
same input give different bytes, and belong to the documents
[around the index](signed-snapshots.md).
