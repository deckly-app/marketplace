# Signer recovery

What a maintainer does when the working signer is lost, stolen or has
expired. The roles and files are in [signed-snapshots.md](signed-snapshots.md).
Who does what in an emergency, with the commands that exist, is in the
[runbook](runbook.md#5-the-signers-key-is-stolen).

The working signer is the publishing job's key. It signs the
`catalog-publisher`, `revocations`, snapshot and timestamp documents. The offline root key
decides who the signer is, so a new signer never needs the old one's consent.

**This is a rehearsed plan, not yet a production procedure.** There is no
production key, host or signing tool. The steps marked *owner* have no command
yet; the rehearsal does them with `deckly_trust::testing::Authority`, whose
keys cannot be saved.

## Rehearse it

```sh
cargo test -p deckly-trust --test recovery
```

It makes new keys in memory, signs with them, and lets the real client read
the result. Client folders are temporary. Nothing has to be cleaned up, and
no key can be committed by mistake.

## Which case is it?

| What happened | What to do |
| --- | --- |
| The catalog expired, and the key is safe | Publish with new dates. No new root |
| Only the targets document expired, and the keys are safe | Sign it again offline with a higher version, then publish. No new root |
| Only the `catalog-publisher` document expired, and the key is safe | Publish a new generation. No new root |
| The root expired, and the root key is safe | Sign the next root with a later date. The steps below without a new signer |
| The signer's key is lost | All steps below |
| The signer's key is stolen, or may be | All steps below, at once |
| The targets key is lost or stolen | Sign the next root and targets document with a new targets key, then publish. The signer can stay if its key is safe |
| The root key is stolen, but still there | All steps below, and replace every key in the same root. The old root key has to sign it too. The thief can also sign a next root, and a client follows the one it sees first |
| The root key is lost | No recovery for existing clients. They need a Deckly update with a new pinned root, and a migration that does not exist |

If in doubt whether a key was stolen, treat it as stolen.

## Steps

1. **Stop publishing.** Turn off the publishing job and take away its access to
   the key and to the host. Nobody else should be able to change the host.
2. **Find the last good publication.** Compare the served catalog with the
   registry's reviewed history. Write down the highest generation, snapshot
   and timestamp versions that were ever served. Keep a copy of what the thief
   published, outside the site.
3. **Restore the site** to the last good publication, with every root. Clients
   that saw newer versions refuse it until step 7; they can still browse.
4. ***Owner:* make a new working key** where the publishing job will use it.
   Only its public half goes to the offline computer. Never use a replaced key
   again: a root that lists it can make what a thief signed valid again.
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

   Then sign a new targets document with a higher version that delegates
   `catalog.json` and `revocations.json`, each to its own role and nothing
   else, to the new key.
6. **Sign a publication with the new key**, from a freshly generated and
   reviewed catalog. Go on above the highest versions from step 2, so no number
   gets a second content. If the thief used up the numbers, go on from the last
   good publication instead: clients forget the old signer's versions when they
   follow the new root.
7. **Try it, then publish.** Before the upload, read the complete new site with
   two clients: a new one, and one that has the thief's or the last good
   publication. Upload the root and the timestamp together, the timestamp last.
   Between the two, clients cannot refresh.
8. **Check the real host** with the same two clients. The new root
   has to arrive, not an old "not found" from a cache, and all earlier roots
   have to be there. Then try the old
   signer's files against the client that has recovered: it must refuse them.
9. **Destroy the old key** and turn the publishing job on again. Renew the
   dates once, to see that the job works alone.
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
  people involved.
- A real host and its caches. These tests hand the files to the client
  directly. The [drill](runbook.md#the-drill) restores a site folder, publishes to
  it with `deckly-registry publish` and reads it over HTTP. The tool
  refuses versions below the ones on the host, also after a signer change, so
  restore the site first (step 3).
- Several root keys that have to sign together.
- Days pass on the client's own clock in these tests; `tough` uses the
  computer's. The client refuses by both.

## Open for production

For the owner to decide before a production root exists (T29):

- Where the root and targets keys are kept, how many there are and how many have
  to sign. With one root key, losing it means that clients cannot recover.
- How long the root and the targets document are valid. Short limits what a
  hidden replacement costs; long means fewer offline sessions.
- Which tool signs offline, and how files get to that computer and back.
- Where the working key is kept, and who can stop the publishing job.
- Who may start a recovery, who has to agree, and how users are told.
- How often to rehearse with the real tools and disposable keys.
