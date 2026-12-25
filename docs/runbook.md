# Runbook for emergencies

What maintainers do when a plugin does harm, the signer's key is lost or
stolen, or a publication fails. Follow the numbered steps. The reasons behind
them are in the linked pages.

**What does not exist yet** (2026-12-25). The tools and the publishing job are
there, but no production key and no host: the owner has to do
[owner-setup.md](owner-setup.md) first. Until then the job stops, and the
[drill](#the-drill) does it all with test keys. Deckly stops revoked copies only
from the version that has deckly-app/Deckly#36, which is not released.

| What happened | Go to |
| --- | --- |
| Somebody reports a security problem | [1](#1-a-private-report-arrives) |
| A plugin is probably harmful, but that is not confirmed | [2](#2-suspend-while-unsure) |
| A release is harmful | [3](#3-revoke-an-exact-release) |
| The signer's key is lost | [4](#4-the-signers-key-is-lost) |
| The signer's key is stolen, or may be | [5](#5-the-signers-key-is-stolen), **before** 2 and 3 |
| A publication failed, stopped, or was wrong | [6](#6-a-publication-failed) |
| A repaired release is ready after a revocation | [7](#7-publish-a-repaired-release) |
| What do clients do now? | [8](#8-check-what-clients-do) |

Who acts: a **maintainer** does 1 to 3, 6 and 7. The **owner** has the offline
keys, so 4 and 5 need the owner. Whoever starts leads until somebody else says
in the private report that they take over.

## Before you start

You need `gh` (signed in), `jq` 1.7 or newer, Rust, and a clean checkout of this repository
at the newest commit. The commands are for `bash`, from the top of the
checkout. Set these first; the example is the made-up registry for tests:

```sh
registry=fixtures/registry
id=com.example.sky
version=0.0.2
```

Three rules:

- Never write about an open security problem in an issue, branch, commit or
  pull request. This repository is public.
- Never put a key, passphrase or token in a report, a log or this repository.
- Never lower a number or reuse one. Clients refuse both.

## 1. A private report arrives

Reports are at
<https://github.com/deckly-app/marketplace/security/advisories>. To list them:

```sh
gh api repos/deckly-app/marketplace/security-advisories \
  --jq '.[] | [.ghsa_id, .state, .summary] | @tsv'
```

1. Answer in the report: you have it, and you lead.
2. Escalate. Get the **owner** now, by a private way, when any of these is true:
   - the signer's key, the deploy key or a maintainer's account may be in other
     hands;
   - the harm is happening now, or more than one plugin is affected;
   - the publisher seems to be the attacker, or is a maintainer.

   Add only the people who are needed to the report. Do not invite the
   publisher if they may be the problem.
3. If the signer's key may be stolen, go to
   [5](#5-the-signers-key-is-stolen). Otherwise compare the reported file with
   the release record:

   ```sh
   sha256sum reported.decklyPlugin
   jq -r '.packages[].sha256' "$registry/plugins/$id/releases/$version.json"
   ```

   If they are the same, it is our release. If not, look at the plugin's
   other releases. If none has it, it did not come from the Marketplace, and
   it cannot be revoked. Do not start the file on your own computer.
4. Harmful: go to [3](#3-revoke-an-exact-release). Probably, or you need
   more time: [2](#2-suspend-while-unsure). Not harmful: say why in the
   report and close it.
5. Write in the report what you did and when. That is the record of the case.

**If somebody wrote about it in public:** open a private report yourself, copy
the facts there, and remove the text as in
[reporting.md](reporting.md#handling-each-kind).

**If GitHub's private reports do not work:** no other private way is decided.
Ask the reporter for one, and do not ask for details in public.

## 2. Suspend while unsure

This stops new installs and updates. Copies that users have keep running, so
it is not enough for a harmful release.

1. Write the next state record. Your account number is
   `gh api user --jq .id`.

   ```sh
   states="$registry/plugins/$id/states"
   mkdir -p "$states"
   next=$(( $(ls "$states" | wc -l) + 1 ))
   jq -n --arg id "$id" --argjson account "$(gh api user --jq .id)" \
     --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
     '{id: $id, state: "suspended", change: "set", account: $account, at: $at,
       reason: "Under review by the maintainers."}' > "$states/$next.json"
   ```

2. Check it. It has to say `valid`; if not, it names the file and the problem:

   ```sh
   cargo run -q -- validate "$registry"
   ```

3. Open a pull request with only this file. Another maintainer reads and merges
   it. The branch, title and text say no more than the reason does.
4. [Publish](#publish-the-next-generation).
5. Check with [8](#8-check-what-clients-do): the plugin is not offered, and
   no copy is blocked.

To end it, add a record with `"change": "lift"` and its own reason, the same
way.

## 3. Revoke an exact release

This blocks the copies that users have. **It cannot be taken back.** Do it for
harm only, and only for the releases that do it.

1. Look for the same problem in every other release of the plugin. Clients
   are offered the newest one that is left. Revoke each harmful one, with a
   record of its own.
2. Write the reason: what the user should do, and nothing about how the
   problem works. Then the record:

   ```sh
   reason="This version has a security problem. Use another version or remove it."
   states="$registry/plugins/$id/states"
   mkdir -p "$states"
   next=$(( $(ls "$states" | wc -l) + 1 ))
   jq --arg id "$id" --argjson account "$(gh api user --jq .id)" \
     --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg reason "$reason" \
     '{id: $id, state: "revoked", change: "set", account: $account, at: $at,
       reason: $reason, version, packages: [.packages[].sha256]}' \
     "$registry/plugins/$id/releases/$version.json" > "$states/$next.json"
   ```

3. If the plugin is suspended and you have checked that the other releases are
   safe, lift the suspension in the same pull request. Otherwise nobody gets
   them, and the publisher cannot submit a repair.
4. Check it with `cargo run -q -- validate "$registry"`. Then read the ID,
   version and packages in the file once more.
5. Have the next steps ready before you push: the record is public from then
   on. One maintainer may do this alone, so that harm is not left standing
   while nobody else is there. If somebody else can read the pull request at
   once, let them.
6. [Publish](#publish-the-next-generation) at once, without waiting for other
   changes.
7. Check with [8](#8-check-what-clients-do): this release is blocked, the
   others are not.
8. Go on in the private report as in
   [reporting.md](reporting.md#handling-each-kind), and with
   [7](#7-publish-a-repaired-release).

**If you revoked the wrong release:** the publisher has to release it again as
a new version with a new package.

## Publish the next generation

When the records are on the default branch:

```sh
gh workflow run "Publish the catalog" -R deckly-app/marketplace
gh run watch -R deckly-app/marketplace
```

A reviewer of the environment `catalog-signing` has to allow the job **Sign**.
The run is done when **Verify the host** is green; that can take 25 minutes.
What each job does is in [publishing.md](publishing.md#github-pages). If one
fails, go to [6](#6-a-publication-failed).

The same by hand, to look at each step or for the drill. It needs a folder with
the site and, for real, the signer's key, which only the job has:

```sh
git clone --branch catalog-site https://github.com/deckly-app/marketplace.git ../site
site=../site
```

1. Get the catalog that is published now into `last-good`:

   ```sh
   cargo run -q -p deckly-signing -- current "$site" last-good
   ```

2. Generate. **Never leave out `--previous`**: it is what notices a missing
   record of a revocation.

   ```sh
   cargo run -q -- generate "$registry" next --previous last-good/catalog.json
   ```

3. Sign `next` into the folder `signed`. The tool takes a version above every
   one that `$site` has. Do not lose `signed` before step 5 worked:

   ```sh
   cargo run -q -p deckly-signing -- sign next trust "$site" signed --days 28 --key <signer-key>
   ```

4. Publish:

   ```sh
   cargo run -q -- publish next signed "$site"
   ```

   It says `published: <n> new files`. If it stops, go to
   [6](#6-a-publication-failed).
5. Read all of it as Deckly does, before it is deployed and afterwards with
   the address instead of the folder. Only the job can deploy.

   ```sh
   cargo run -q -p deckly-signing -- verify trust "$site"
   cargo run -q -p deckly-signing -- verify trust https://deckly-app.github.io/marketplace \
     --deployed "$site" --wait 25
   ```

## 4. The signer's key is lost

Nobody else has it, so there is no hurry beyond the dates: when the last
publication expires, clients install nothing until there is a new one.
Copies keep running and revoked ones stay blocked. If you cannot rule out that
somebody has the key, go to [5](#5-the-signers-key-is-stolen).

1. *Maintainer:* note when the publication expires:

   ```sh
   jq -r .signed.expires "$site/trust/timestamp.json"
   ```

2. *Owner:* do steps 4 to 10 of [signer-recovery.md](signer-recovery.md#steps).
   The host is still good, so there is nothing to restore.
3. Check with [8](#8-check-what-clients-do).

If the **root** key is lost, clients cannot be recovered; see
[signer-recovery.md](signer-recovery.md#which-case-is-it).

## 5. The signer's key is stolen

Act as if it is stolen when in doubt. Nothing that you revoke or suspend
counts until this is done: the thief can publish over it.

1. *Maintainer:* get the owner. Stop approvals, so that the registry does not
   change meanwhile:

   ```sh
   gh workflow disable "Approve a submission" -R deckly-app/marketplace
   ```

   Stop the publishing job too, and take away the key. Nobody can read a
   GitHub secret back, but a job could still use it:

   ```sh
   gh workflow disable "Publish the catalog" -R deckly-app/marketplace
   gh secret delete CATALOG_SIGNING_KEY --env catalog-signing -R deckly-app/marketplace
   ```
2. *Maintainer:* check that the registry itself is untouched. Look at every
   change since the last publication that you trust:

   ```sh
   git log --stat -- "$registry" .github crates
   ```

   A person made and reviewed each one? If not, undo those first.
3. *Maintainer:* copy what the host serves to a safe place, as evidence. Then
   restore the last good tree. Do **not** publish yet: clients that saw the
   thief's files refuse this one, and the old key still counts. The commands
   are in step 3 of [signer-recovery.md](signer-recovery.md#steps).
4. *Owner:* steps 4 and 5 of [signer-recovery.md](signer-recovery.md#steps):
   a new key, a new root and a new targets document.
5. *Maintainer:* [publish the next generation](#publish-the-next-generation)
   with the new signer. `last-good` has to come from the **restored** site. With
   the thief's catalog `generate` refuses, or it asks for records of what
   the thief revoked. Never add those.

   Before you sign, compare the revocations. The new list has to have every
   line of the old one:

   ```sh
   diff <(jq -S '.revocations[]' last-good/revocations.json) \
        <(jq -S '.revocations[]' next/revocations.json)
   ```

   Lines with `>` are new revocations. A line with `<` is one that got lost:
   stop, and find its record. After a signer change neither `publish` nor
   clients notice that.
6. *Both:* check with [8](#8-check-what-clients-do), with a new client, one
   that saw the last good publication, and one that saw the thief's.
7. *Owner:* steps 8 to 10 of [signer-recovery.md](signer-recovery.md#steps).
   Then allow approvals again:

   ```sh
   gh workflow enable "Approve a submission" -R deckly-app/marketplace
   ```

8. *Owner:* tell users in public. Compare the thief's catalog with ours for
   what to say:

   ```sh
   diff <(jq -S . last-good/catalog.json) <(jq -S . from-thief/catalog.json)
   ```

   `from-thief` is made like `last-good`, with the evidence as `$site`. Who
   installed a package that only the thief listed has to remove it by hand.

### What a thief can do, and what happens to it

| The thief | A client that knew better | A new client, or one that was off | After the new root |
| --- | --- | --- | --- |
| drops a revocation | Refuses the whole publication and keeps blocking | **Is offered the harmful release** | Blocked for everybody |
| revokes a good release | Blocks it, also offline | Blocks it | Works again after a complete refresh. A client that stays offline keeps blocking it |
| lists another package | Can install it | Can install it | No new installs. **Copies are not blocked** |
| uses up the version numbers | Accepts them | Accepts them | They no longer count |
| hides the new root, with control of the host | Believes the thief until the root or targets document expires | The same | The client has to see it first |

## 6. A publication failed

**In the workflow:** see which job is red.

| Job | The host | What to do |
| --- | --- | --- |
| Generate, Sign, Check | Has not changed | Correct what the message says and start a new run |
| Record | Has not changed | Somebody changed `catalog-site` meanwhile. Find out who, then start a new run |
| Deploy | Has the publication before | Run the failed jobs again, or start a new run. The numbers of the failed one are used up; that does no harm |
| Verify the host | Probably has the new publication | Read the message. `the host serves version <n>` means that the cache is slow or the deployment did not arrive: run the failed job again after a while. Anything else means that clients refuse the site: start a new run, and if that does not help, look at [8](#8-check-what-clients-do) |

**By hand, in a folder:**

Until the last file, `trust/timestamp.json`, is in place, clients read the
publication before. The one exception is a new signer: after its root is there
nobody can refresh until the timestamp is too, so finish that at once.

| What you see | What to do |
| --- | --- |
| It stopped, or the computer did | Run the same `publish` command with the same folders. It uploads what is missing. Repeat until it says `published: 0 new files` |
| `another publication to ... is running` | Wait for it. The lock ends with its process; do not delete the file |
| `trust/timestamp.json changed on the host since the checks` | Somebody else published. Find out who. Start again at step 1 of [publish](#publish-the-next-generation) |
| `generation <n> was already published with other content`, or `a published file never changes` | Sign again with numbers that were never used |
| `the host has trust/<n>.root.json, which this publication does not have` | A signer change is half done, and `signed` lacks its root. Copy that root from the host to `signed/trust` and sign with the new key |
| `... is missing. If the host lost some of its files, publish the current publication again first` | Do that, with the folders of the current publication |
| `the publication has expired` | Sign again with new dates and higher numbers |
| `the revocation of ... is missing` | A state record is gone. Restore it, and generate again with `--previous` |
| `signed` is lost and the run was not complete | Sign again with numbers above all in `$site/trust` |

**If a wrong publication went out:** do not put the older tree back. Clients
refuse lower numbers. Correct the records, and publish the next generation.

**To check:** the same `publish` command says `published: 0 new files`. More:
[publishing.md](publishing.md#upload-order).

## 7. Publish a repaired release

1. The publisher raises the version, builds a new package and submits it. A
   revoked version or package never comes back.
2. If the submission is blocked with `suspended since`, lift the suspension
   ([2](#2-suspend-while-unsure)). The repair is public from the moment it is
   submitted, so be quick from here on.
3. Check and approve it as always; there is no shorter way for emergencies. See
   [registry.md](registry.md#approving-a-submission). The report compares it with
   the last release that is not revoked. Test that the problem is gone.
4. [Publish](#publish-the-next-generation).
5. Check with [8](#8-check-what-clients-do): the repair is offered, and the
   harmful release is still blocked.
6. Publish the private report when users have the repair. Name the reporter
   only if they want that.

## 8. Check what clients do

First the files. `served` is made like `last-good`, from what the host serves
now:

```sh
# The packages that clients block. The harmful one is there, and no other new one.
jq -r '.revocations[] | [.id, .version, .packages[]] | @tsv' served/revocations.json

# The releases that are offered. The harmful one is not there.
jq -r --arg id "$id" '.listings[] | select(.id == $id) | .releases[].version' served/catalog.json

# What a computer is offered.
cargo run -q --bin catalog-client -- served search sky \
  --target x86_64-pc-windows-msvc --deckly 0.0.6 --protocol 1
```

These commands do not check signatures. Then the clients:

| Client | What it has to do | Shown by the drill in step |
| --- | --- | --- |
| Refreshed after the revocation | Blocks copies of that package. Offers another version if one is left. Everything else goes on | 3 |
| Offline after a restart | The same, from its saved copy, also after that expired | 3, 8 |
| Offered an older publication | Refuses it, and goes on blocking | 3, 7 |
| Offline since before the revocation | **Does not know, and blocks nothing** until it refreshes | 4 |
| Plugin only suspended | Copies run. No installs or updates | 2 |
| Saw a thief's catalog | After the new root: only what the registry revoked is blocked | 7 |

This is what the client library `deckly-trust` answers. Deckly itself stops a
running copy at its next refresh: right after it starts, then about every four
hours, also when looking for updates is off. The block is kept with the
installed copy, so it holds without a network and with a damaged
`accepted.json`. Deckly's own tests check that with test keys.

Also do it on a real computer: install the harmful version from a test host,
revoke it, refresh, restart without a network, and see that it does not start
and that its settings are still there.

If a client does something else, keep a copy of its state folder before you
try anything: a refresh replaces it.

## Known gaps

The drill and its second test hold the first five, so a change shows.

1. **A client learns only from the host.** A client that was off, or a new one,
   believes a thief who has the key. New clients follow from the first root,
   and cannot know that there is a newer one if the host hides it.
2. **A package that only the thief listed cannot be revoked.** The registry
   revokes approved releases only. Users have to be told.
3. **A new signer can forget revocations.** Clients and `publish` allow it, as
   they cannot tell a thief's revocations from ours. Only
   `generate --previous`, and the comparison in [5](#5-the-signers-key-is-stolen),
   notice it.
4. **A client whose `accepted.json` is damaged or gone** has no list of
   revocations. It blocks nothing until it refreshes, and then also accepts a
   list from the same signer that lacks one. Deckly still blocks the copies it
   had marked: their install records remember it.
5. **What a thief revoked stays blocked** until a client has refreshed
   completely with the new signer.
6. There is no second private way to reach the maintainers.

## The drill

```sh
cargo test -p deckly-registry --test drill -- --nocapture --test-threads 1
```

It needs no network, account or secret, and takes about a second after the
build. The registry, host and clients are temporary folders that are removed at
the end. The keys are made up on the spot, exist only in memory and
cannot be saved. It runs with all other tests too.

| Step | What happens |
| --- | --- |
| 1 | A good catalog is published. A client is allowed to install 0.0.2 |
| 2 | The plugin is suspended |
| 3 | 0.0.2 is revoked. Clients are checked online, offline after a restart, and with the old publication |
| 4 | A thief drops the revocation, then revokes the good 0.0.1 and lists their own package |
| 5 | The host is restored |
| 6 | A new root names a new signer. The publication stops halfway, and is completed |
| 7 | Four clients agree: one that saw everything, one that was off, one that began with the thief, and a new one. They refuse all old and stolen publications |
| 8 | The repaired 0.0.4 is approved and published. 400 days offline change nothing |

`validate`, `generate`, `publish`, the approval, the signatures and the client
are the real code; `generate` and `publish` run as programs, and clients read
over HTTP. If a step fails, do not follow this page for that step until it is
clear why. Other cases of a new signer are in
[signer-recovery.md](signer-recovery.md#rehearse-it).

### Rehearsals

Add a line after each one.

| Date | Commit | Command | Observed |
| --- | --- | --- | --- |
| 2026-12-25 | `0fab973` | The one above, on Linux | Both tests passed in under a second. The clients did what sections 5 and 8 say. The gaps 1 to 5 are real. The `jq`, `validate`, `generate` and `publish` commands of this page were run by hand on a copy of the drill's folders |

**Not rehearsed for real:**

- Signing with production keys, the offline computer and the way there and
  back. `cargo test -p deckly-signing` does it with the real tool and throwaway
  keys.
- A host, its caches, and restoring it. The drill's host is a folder.
- GitHub: private reports, who gets notified, the environments, the workflows,
  and stopping them. GitHub's answers about the repaired release are made up.
- Any real computer that has a plugin. Deckly's own tests cover its part with
  test keys (deckly-app/Deckly#36).
- People: reaching the owner, and how long all this takes.

## For the owner to decide

- Who leads when the owner cannot be reached, and by what private way the
  maintainers reach each other. Agree on it before the first plugin is listed.
- How fast a report has to be answered, and a revocation published.
- How often to do the drill. At least before the first real key, and after a
  change to the signing, publishing or client code.
- What is open for the keys: [owner-setup.md](owner-setup.md#decide-first).
