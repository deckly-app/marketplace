# Owner setup: the first publication

What only the owner can do, in this order. Until step 5 is done, the workflow
**Publish the catalog** stops with a message and changes nothing.

Nothing of this has been done for real yet. What was tried, and with what, is
at the end.

## Decide first

| Question | Proposal | Why |
| --- | --- | --- |
| How many offline keys? | One, encrypted, with two copies in two places | The tool is made for one. Two copies protect against loss. **Without any copy, or without the passphrase, clients can never be recovered** |
| How long are the offline documents valid? | 365 days, renewed after about 10 months | It is also the longest time that somebody with the stolen signer's key **and** the host can hide its replacement. Shorter is safer and means more sessions; 60 to 1095 are possible |
| How long is a publication valid? | 28 days, renewed every 3 weeks | Clients refuse more than 30. Shorter means more runs by hand, and nobody can install if one is forgotten. It is `VALID_DAYS` in the workflow |
| Who may let the job sign? | You, and each maintainer who may revoke alone | A revocation must not wait for you |
| Renew by a schedule? | Not at first | It would need an environment without a reviewer. Decide after a few runs |
| Is 30 days the right limit in Deckly? | Yes | It fits the 28 days |
| May a user reset a damaged record of trusted versions? | Yes, after a clear question, never automatically | It forgets which versions and keys were seen |
| When are old details and images removed? | Never, until the site nears 900 MB | Offline clients still show them |
| Who may start a recovery, and how are users told? | Any maintainer stops publishing; only you replace keys. Tell users in the release notes and a GitHub issue | Only you have the offline key |
| How often to rehearse? | Now, and with each yearly renewal | |

## 1. Settings on GitHub

At <https://github.com/deckly-app/marketplace/settings>:

1. **Environments → New environment**, name `catalog-signing`:
   - *Required reviewers*: on, with the people from the table.
   - *Prevent self-review*: off, or nobody can publish alone.
   - *Allow administrators to bypass configured protection rules*: off.
   - *Deployment branches and tags*: *Selected branches and tags*, and add the
     default branch, now `feature/marketplace`. **This matters most**: without
     it a changed workflow on any other branch could ask for the key.
   - No secret yet.
2. **Pages → Build and deployment → Source**: *GitHub Actions*. Do not choose a
   branch. Then look at the environment `github-pages`, which GitHub makes: it
   too has to allow the default branch only.
3. **Rules → Rulesets → New branch ruleset**, name `Published site`, *Active*,
   for the branch `catalog-site`, which does not exist yet: *Restrict deletions*
   and *Block force pushes*. Nothing else, or the job cannot write.
4. The environments and the deploy key for approvals:
   [handoff-t12.md](handoff-t12.md#before-the-first-approval-the-owners-setup-on-github).

If the default branch gets another name, change it in all environments.

## 2. Rehearse with throwaway keys

```sh
cargo test -p deckly-signing
cargo test -p deckly-registry --test drill -- --nocapture --test-threads 1
```

Both have to pass. To type the commands yourself first, see
[signer-recovery.md](signer-recovery.md#rehearse-it).

## 3. Make the keys

On your own Linux or macOS computer, or better one without a network. The
commands are for `bash`, from the top of a clean checkout of the default branch.
`keys` is a folder outside of every git checkout, on a drive with Linux or macOS
file permissions; most USB sticks have none, and the tool then refuses.

```sh
cargo build --locked -p deckly-signing
tool="$PWD/target/debug/deckly-sign"
keys=~/deckly-keys
mkdir -m 700 "$keys"

"$tool" new-offline-key "$keys/offline-key"

work=$(mktemp -d -p /dev/shm)   # Linux: in memory, so no disk keeps it
"$tool" new-signer-key "$work/signer-key"
gh secret set CATALOG_SIGNING_KEY --env catalog-signing -R deckly-app/marketplace \
  < "$work/signer-key"
cp "$work/signer-key.pub" "$keys/signer-key-$(date +%F).pub"
rm -r "$work"
```

It asks for a new passphrase, at least 16 characters. Use one that nothing else
has, best six or more random words. Then:

| What | Where |
| --- | --- |
| `offline-key` | Two copies on two drives in two places, and not on this computer afterwards. Never in a cloud folder, a chat or a repository |
| Its passphrase | In a password manager and on paper, not next to a copy of the key |
| The signer's private key | Only in the GitHub secret. Nobody needs a copy: a lost one is [replaced](signer-recovery.md#steps) |
| The `.pub` files | Anywhere. They are not secret |

Look at *Environments → catalog-signing*: it lists `CATALOG_SIGNING_KEY`. It must
not be under *Secrets and variables → Actions → Repository secrets*, where every
workflow could use it.

## 4. Sign the first root

Every Deckly will trust this root, so do it once, with care:

```sh
"$tool" first-root trust --key "$keys/offline-key" \
  --signer "$keys/signer-key-$(date +%F).pub" --days 365
"$tool" check trust
```

Compare the two key IDs with those that step 3 printed. Write down the SHA-256
of `1.root.json`, the key IDs and the date. Test **both copies** of the offline
key and the passphrase now, in a folder that you delete again:

```sh
cp -R trust /tmp/try
"$tool" next-root /tmp/try --key <copy of offline-key> --days 365
rm -r /tmp/try
```

## 5. Put the root into Deckly's client

In `crates/deckly-trust/src/root.rs`, replace the line with `PRODUCTION`:

```rust
const PRODUCTION: Option<&[u8]> = Some(include_bytes!("../../../trust/1.root.json"));
```

Open **one** pull request with this line, `trust/1.root.json` and
`trust/1.targets.json`, and nothing else. Look at its files once more: no private
key. The check fails when the line and the file do not belong together. After
the merge, `deckly-sign check trust --pinned` has to pass in a new build.

## 6. The first publication

1. The registry needs `policy.json` with your account number (`gh api user
   --jq .id`) and at least one approved plugin; see
   [registry.md](registry.md). The workflow says what is missing.
2. **Actions → Publish the catalog → Run workflow**, on the default branch, with
   *Only for the very first one* ticked. Allow the job **Sign** when it asks.
3. Wait until **Verify the host** is green.

## 7. Verify

- From another computer:

  ```sh
  cargo run -q -p deckly-signing -- verify trust https://deckly-app.github.io/marketplace
  ```

- Run the workflow again without the tick. It has to say `generation 1, version 2`.
- **The exercise with a failed deployment**, which the ticket asks for: under
  *Environments → github-pages*, take away the default branch for a moment and
  run the workflow. **Deploy** has to fail, and the `verify` command above still
  has to pass with version 2 on the host. Allow the branch again and start a new
  run: it continues with version 4.
- Start the workflow from another branch: no job may run.
- Give Deckly the address `https://deckly-app.github.io/marketplace/` and a version
  of `deckly-trust` with the root. That is work in the Deckly repository.

Set two reminders: every 3 weeks to publish, and in 10 months to
[renew the offline documents](signer-recovery.md#renew-the-offline-documents).

## What was tried

On 2026-12-25, on Linux, with throwaway test keys only:

- The tests of `deckly-signing`: making keys, signing, publishing, reading over
  HTTP, renewing, replacing each key, refusals, and a deployment that does not
  arrive.
- The shell steps of the workflow, up to the deployment, outside GitHub against
  a local repository: not set up, no secret, a first and a second publication, a
  first one twice, and an old record.

Not tried, as it can only be done on GitHub: the environments and their
reviewers, the secret, passing files between jobs, the push to `catalog-site`
with the workflow's token, the deployment, and the check of the real address.
Neither was the tool on macOS, nor a build with a production root and its keys.
