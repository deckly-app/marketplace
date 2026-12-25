# Signer recovery

What a maintainer does when the working signer is lost, stolen or has
expired. The roles and files are in [signed-snapshots.md](signed-snapshots.md).
Who does what in an emergency, with the commands that exist, is in the
[runbook](runbook.md#5-the-signers-key-is-stolen).

The working signer is the publishing job's key. It signs the
`catalog-publisher`, `revocations`, snapshot and timestamp documents. The offline root key
decides who the signer is, so a new signer never needs the old one's consent.

The tool is `deckly-sign`, in `crates/deckly-signing`. It is made for one
offline key, which signs both roots and targets documents, and one working key.
There is no production key yet: [owner-setup.md](owner-setup.md) makes the
first ones. **Nobody has done this with production keys or on GitHub.**

The commands below are for `bash`, from the top of a clean checkout of the
default branch, with

```sh
cargo build --locked -p deckly-signing
tool="$PWD/target/debug/deckly-sign"
keys=/path/to/the/offline/keys   # not in a git checkout; the tool refuses that
```

## Rehearse it

```sh
cargo test -p deckly-trust --test recovery
```

It makes new keys in memory, signs with them, and lets the real client read
the result. Client folders are temporary. Nothing has to be cleaned up, and
no key can be committed by mistake. The same with the real tool, its key files
and `deckly-registry publish`:

```sh
cargo test -p deckly-signing
```

To go through the commands by hand, build the tool for test keys. It says
`environment: test`, and neither accepts nor makes anything for production, as
the normal build does neither for test:

```sh
cargo build --locked -p deckly-signing --features test-trust --target-dir target/rehearsal
tool="$PWD/target/rehearsal/debug/deckly-sign"
```

Do that in a temporary folder outside of the checkout, with its own `trust`
folder, and delete it afterwards.

## Which case is it?

| What happened | What to do |
| --- | --- |
| The catalog expired, and the key is safe | Publish with new dates. No new root |
| Only the targets document expired, and the keys are safe | The same as when the root expired: `next-root` always renews both |
| Only the `catalog-publisher` document expired, and the key is safe | Publish a new generation. No new root |
| The root expired or soon will, and the root key is safe | [Renew the offline documents](#renew-the-offline-documents) |
| The signer's key is lost | All steps below |
| The signer's key is stolen, or may be | All steps below, at once |
| The offline key is stolen, but still there | All steps below, and replace every key in the same root with `--new-key`. The old root key has to sign it too. The thief can also sign a next root, and a client follows the one it sees first |
| The offline key and all its copies are lost, or its passphrase | No recovery for existing clients. They need a Deckly update with a new pinned root, and a migration that does not exist |

If in doubt whether a key was stolen, treat it as stolen.

## Renew the offline documents

Once a year, and before `check` says that fewer than 60 days are left. A
publication is refused when it would outlast them.

```sh
"$tool" next-root trust --key "$keys/offline-key" --days 365
"$tool" check trust --pinned
```

It adds one root and one targets document to `trust` and keeps all keys. Bring
the two new files to the default branch with a pull request, then run the
workflow **Publish the catalog**.

## Steps

1. **Stop publishing.** Turn off the publishing job and take away its access to
   the key and to the host. Nobody else should be able to change the host:

   ```sh
   gh workflow disable "Publish the catalog" -R deckly-app/marketplace
   gh secret delete CATALOG_SIGNING_KEY --env catalog-signing -R deckly-app/marketplace
   ```
2. **Find the last good publication.** Compare the served catalog with the
   registry's reviewed history. Write down the highest generation, snapshot
   and timestamp versions that were ever served. Keep a copy of what the thief
   published, outside the site.
3. **Restore the site** to the last good publication, with every root. Clients
   that saw newer versions refuse it until step 7; they can still browse.
   Every publication of the job is a commit on the branch `catalog-site`. If
   the newest is not good, put the last good tree on top of it, without
   rewriting the evidence:

   ```sh
   git fetch origin catalog-site
   good=<commit of the last good publication>
   commit=$(git commit-tree "$good^{tree}" -p origin/catalog-site -m "Restore the site of $good")
   git push origin "$commit:refs/heads/catalog-site"
   ```

   That is what the job goes on from. GitHub Pages itself changes with the
   publication in step 7.
4. ***Owner:* make a new working key** where the publishing job will use it.
   Only its public half goes to the offline computer. Never use a replaced key
   again: a root that lists it can make what a thief signed valid again. The
   tool refuses a key that any root had before.

   ```sh
   work=$(mktemp -d -p /dev/shm)   # in memory, so no disk keeps it
   "$tool" new-signer-key "$work/signer-key"
   gh secret set CATALOG_SIGNING_KEY --env catalog-signing -R deckly-app/marketplace \
     < "$work/signer-key"
   cp "$work/signer-key.pub" "$keys/signer-key-$(date +%F).pub"
   rm -r "$work"
   ```

   Nobody needs a copy of the private half. If it is lost, this is done again.
5. ***Owner, offline:* sign the next root.**
   - Its version is the last one plus 1, and it has the same
     `x-deckly-environment`.
   - It names the new key for **both** the snapshot and the timestamp role, and
     no longer lists the old one. If only the catalog's key is replaced, clients
     keep the versions they saw, and a thief may have used those up.
   - It and the targets document stay valid for longer than the publications
     that come after them. For how long is an open decision, see below.
   - The root key signs it. If the root key changes, the old and the new one
     both sign.

   And a new targets document with a higher version that delegates
   `catalog.json` and `revocations.json`, each to its own role and nothing
   else, to the new key. One command signs both and checks all of this:

   ```sh
   "$tool" next-root trust --key "$keys/offline-key" \
     --signer "$keys/signer-key-$(date +%F).pub" --days 365
   "$tool" check trust --pinned
   ```

   To replace the offline key too, make the new one first with
   `"$tool" new-offline-key "$keys/offline-key-2"`, and add
   `--new-key "$keys/offline-key-2"`. From then on only the new one signs.

   Compare the key IDs that `check` prints with those from steps 4 and 5, then
   bring the two new files in `trust` to the default branch with a pull request.
6. **Sign a publication with the new key**, from a freshly generated and
   reviewed catalog. Go on above the highest versions from step 2, so no number
   gets a second content. If the thief used up the numbers, go on from the last
   good publication instead: clients forget the old signer's versions when they
   follow the new root. The publishing job does this step and the next:

   ```sh
   gh workflow enable "Publish the catalog" -R deckly-app/marketplace
   gh workflow run "Publish the catalog" -R deckly-app/marketplace
   ```

   It takes its numbers from the branch `catalog-site`. That is why step 3
   comes first.
7. **Try it, then publish.** Before the upload, read the complete new site with
   two clients: a new one, and one that has the thief's or the last good
   publication. Upload the root and the timestamp together, the timestamp last.
   Between the two, clients cannot refresh. The job checks with a new client
   and one that read the publication on `catalog-site`. GitHub Pages replaces
   the whole site at once, but its cache can still give out an old "not found"
   for the root for some minutes; see
   [publishing.md](publishing.md#github-pages).
8. **Check the real host** with the same two clients. The new root
   has to arrive, not an old "not found" from a cache, and all earlier roots
   have to be there. Then try the old
   signer's files against the client that has recovered: it must refuse them.
   `evidence` is the thief's site from step 2:

   ```sh
   site=https://deckly-app.github.io/marketplace
   "$tool" verify trust "$site" --before evidence
   # The thief's site with the new roots. This one has to fail.
   cp trust/*.root.json evidence/trust/
   "$tool" verify trust evidence
   ```
9. **Destroy the old key**: `gh secret set` in step 4 has replaced the only
   copy. Run the publishing job once more, to see that it renews the dates.
10. **Write down** the date, the reason, the versions before and after, the
    hash of the new root file, the public key IDs, who took part, and what the
    checks said. Never write down a private key, a passphrase, a token, or where
    the offline key is kept.

If the thief's catalog was served, also say so to users. A new signer stops new
installs from it. It does not stop a plugin that was already installed: revoke
that release if the registry approved it. A package that the registry never
had cannot be revoked. What the thief revoked works again when a client has
refreshed completely with the new signer. What the thief dropped is blocked
again then, but only if the new list has it: nothing compares the two lists
after a signer change. `generate --previous` with the last good catalog finds a
missing record.

## What clients do meanwhile

- After the last publication expires, they browse the saved catalog and install
  nothing.
- When a client sees the new root, it saves that before anything else. The old
  signer is refused from then on, also after a restart, and permissions that
  came from its catalog end.
- The saved catalog stays until the next complete refresh. If the thief signed
  it, it can be browsed until then, but it allows no install.
- A client that was off follows all missed roots, one by one. It does not
  matter that those in between have expired. If one is missing on the host,
  the client stays with the old signer.

## What replacement cannot do

A client learns about it only from the host. A thief who has the signer's key
**and** controls what a client receives can hide the new root and renew the
dates every day. The 30-day limit does not help, as the thief signs new dates.
That ends when the first offline document that this client knows expires: the
root, or the targets document. How long those are valid is therefore the longest
time that a stolen signer can go on.

## What was rehearsed

The last run was on 2026-12-24, on Linux, with disposable Ed25519 keys and one
signature per role.

| Rehearsed | Test |
| --- | --- |
| The signer expires: no installs, browsing works. The root names another, and installs work again. The old signer with newer versions and dates is refused, as are the files from before | `an_expired_signer_is_replaced_by_the_offline_root` |
| Clients accepted a thief's catalog. After the replacement its permissions end, its higher versions and its own next root are refused, and the new signer's files cannot be rolled back. The same for a new client | `a_stolen_signer_is_replaced_by_the_offline_root` |
| A client returns after 400 days, two new signers and a change of every key. If a root is missing on the host, the client does not reach the new signer. If the connection fails on the way, the roots it has read still count | `a_client_that_missed_roots_follows_all_of_them` |
| A thief hides the new root until the offline documents expire | `a_hidden_replacement_counts_once_the_offline_documents_expire` |

They are in `crates/deckly-trust/tests/recovery.rs`. Every step opens the
client's folder anew, as after a restart. `tests/authority.rs` has more: a thief
who used up the version numbers, a refresh that stops right after the new root,
and replacing only one of the keys.

Not rehearsed:

- Real key storage, moving files to and from an offline computer, and the
  people involved. The key files and the commands themselves are tested, on
  Linux only.
- The commands above that change something on GitHub.
- A real host and its caches. These tests hand the files to the client
  directly. The [drill](runbook.md#the-drill) restores a site folder, publishes to
  it with `deckly-registry publish` and reads it over HTTP. The tool
  refuses versions below the ones on the host, also after a signer change, so
  restore the site first (step 3).
- Several root keys that have to sign together.
- Days pass on the client's own clock in these tests; `tough` uses the
  computer's. The client refuses by both.

## Open for production

The owner's decisions, each with a proposal, are in
[owner-setup.md](owner-setup.md#decide-first).
