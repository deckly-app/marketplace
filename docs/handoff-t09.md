# Handoff from T09

T09 is deckly-app/Deckly#26. Contract: [publishing.md](publishing.md).

```sh
deckly-registry publish <generated-folder> <signed-folder> <site-folder>
```

Nothing is deployed. The tests publish to a folder, serve it on a loopback
port and read it over HTTP with `deckly_trust::Store` and
`deckly_catalog::Client`.

## T10: signer recovery

- A new root goes up directly before the timestamp. If a run stops between
  them, clients cannot refresh until it is run again.
- Versions that start again after a key change are still refused. See
  [handoff-t08.md](handoff-t08.md).

## T17 and T18: Deckly

- The HTTP client in the tests is a fixture. Deckly needs its own, with `https`
  and time limits. `Store` limits what it reads; `Client` passes the limit on.
- An image or details document that is missing or was substituted is an error
  for that file only. The catalog itself stays usable.

## T29: production

> **Done in part on 2026-12-25.** The signing tool and the publishing workflow
> are there: `crates/deckly-signing` and `.github/workflows/publish-catalog.yml`.
> What is left is the owner's, in [owner-setup.md](owner-setup.md).

- `publish` writes to a local folder. Getting that folder to a real host, and
  what to keep between deployments, is in publishing.md under "Hosts that
  replace the whole site". It was not tried on a real host or behind a CDN.
- The limits of the client are repeated in `deckly-registry/src/clients.rs`,
  since that crate does not depend on `deckly-trust`. Change both together;
  `publish_refuses_what_clients_refuse` compares them.
- Old details and images are never removed. When they may be is open.
