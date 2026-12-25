# Reports, and what maintainers do about them

In an emergency, follow the [runbook](runbook.md). This page has the rules
behind it.

## Where a report goes

| It is about | It goes to | Public |
| --- | --- | --- |
| A plugin that does not work | The plugin's own repository | Yes |
| A listing that breaks a rule | An issue here: "Policy complaint" | Yes |
| A security problem or a harmful plugin | [A private report](../SECURITY.md) | No |

If in doubt between the last two, report it privately.

### A plugin does not work

Tell its publisher. Every listing names the plugin's repository, and so does
`repository` in `plugins/<plugin id>/plugin.json` here. Open an issue there,
with the version of the plugin, of Deckly and of your system. The maintainers
of this registry cannot repair a plugin.

If the publisher does not answer and the plugin is of no use to anybody, a
policy complaint can ask to deprecate or unlist it.

## The four answers

| State | Shown | New install | Update | Copies that users have |
| --- | --- | --- | --- | --- |
| Unlisted | No | No | Yes | Keep working |
| Deprecated | Yes, with a reason and maybe another plugin | Yes | Yes | Keep working |
| Suspended | Yes, with a reason | No | No | Keep working |
| Revoked, one exact release | No | No | To another release | **Blocked** |

The first three are about a whole plugin and can be lifted. A revocation is
about one release and is permanent. Only a revocation stops a copy. How each
is written down: [registry.md](registry.md#states).

- **Deprecated**: abandoned, or there is something better.
- **Unlisted**: it should find no new users, but those it has are fine.
  Also when a publisher asks to take a plugin down.
- **Suspended**: something is probably wrong, and nobody should get it until
  that is clear.
- **Revoked**: running this release does harm. A broken rule or a bug is not
  enough, since it takes keys away from users who did nothing wrong.

## Handling each kind

**A plugin bug that lands here.** Point to the plugin's repository and close
the issue.

**A policy complaint.**

1. If it has anything about a security problem, move that to a private report
   (below), and remove it from the issue. GitHub keeps earlier versions of an
   edited text: delete them too, or delete the issue.
2. Check the facts. Ask the publisher, in the issue or their repository.
3. Decide: nothing, or one of the first three states. Suspend first when the
   listing should not wait for an answer, such as for a false name.
4. Link the pull request with the state record from the issue.

**A private report.** Everything stays in the report until the last step. No
issue, branch, commit or pull request may show what it is about: this
repository is public.

1. Confirm it with the exact package: compare the SHA-256 with the release
   record. Look for the same problem in the other releases.
2. If it is likely but not confirmed, suspend the plugin now. Reason: "Under
   review by the maintainers." It stops new installs, not copies.
3. If it is confirmed, prepare a revocation of each harmful release, and only
   of those. Have everything else ready first, since the record is public
   from the moment it is pushed.
4. The reason tells users what to do, not how the problem works: "This version
   has a security problem. Update to 0.0.3 or remove it." No names, no
   details, no link to the private report.
5. Merge it, generate with `--previous`, sign the next generation and publish
   without waiting for other changes. Deckly blocks the release when it
   refreshes the next time.
6. Invite the publisher to the private report, unless they are the problem.
   A plugin with a revoked release can submit a repaired one, but a suspended
   plugin cannot: lift the suspension when the repair is ready, or already with
   the revocation if the other releases were checked and are safe. The repaired
   source is public, so others can guess the problem from then on. Approve and
   publish it soon.
7. Publish the report when users have a repaired version, or when waiting
   protects nobody any more. The reason in a revocation stays as it was.

A wrong revocation cannot be taken back. The publisher releases the plugin
again as a new version with a new package.

If the signer's key may be stolen, start with
[signer-recovery.md](signer-recovery.md) instead: a revocation by a thief's
signer is worth nothing, and a thief can revoke plugins too.

## What the owner has to turn on

Nothing of this is set by the files here:

- **Private vulnerability reporting** in the repository's settings, under
  security. On since 2026-12-25. Without it the private link does not work.
- **Issues**, which are on. The forms count once they are on the default
  branch.
- Notifications: everybody who has to see private reports needs the right to,
  and has to watch the repository for security alerts.
