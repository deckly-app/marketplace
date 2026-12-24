<!-- deckly-submission-report -->
## Submission check: <code>com&#46;example&#46;sky</code> <code>0&#46;0&#46;4</code>

**No blockers**: 0 blockers, 1 warning. This is not an approval: a maintainer decides about exactly this candidate.

Candidate <code>3276c2926f980126c95abbc5852f44da41f2af8642681861fdb99757b9e1e253</code>

Head <code>3333333333333333333333333333333333333333</code> of pull request 12, pushed by GitHub account 201

An approval names both numbers. Any change to the submission needs a new check and a new approval.

### Warnings

- Declared access: <code>new access&#58; Network&#58; alerts&#46;example&#46;com</code>

### Checks

| Check | Result |
| --- | --- |
| Registry record | passed |
| Publisher and ID | passed |
| License | passed |
| GitHub release and source commit | passed |
| Package address, size and SHA-256 | passed |
| Built by an approved workflow | passed |
| Archive structure and limits | passed |
| Manifest and programs | passed |
| Images | passed |
| Declared access | passed with warnings |
| Dependencies and advisories | passed |

### Source

| | |
| --- | --- |
| Name | <code>Sample Sky</code> |
| Summary | <code>Fixture listing&#58; shows made&#45;up sky conditions&#46;</code> |
| Publisher | <code>example&#45;sky&#45;labs</code> <code>Example Sky Labs</code> |
| Submitted by | GitHub account 201 |
| Repository | <code>https&#58;&#47;&#47;github&#46;com&#47;deckly&#45;fixtures&#47;sample&#45;sky</code> (number 7001) |
| To review | [all changes since 0.0.2](https://github.com/deckly-fixtures/sample-sky/compare/8c531ed469edbd05268156533b3ccefb8e11ef89...4444444444444444444444444444444444444444) (`8c531ed469ed` to `444444444444`) |
| License | <code>MIT</code> |
| Deckly | <code>0&#46;0&#46;6 or newer</code> |
| Plugin protocol | 1 |

### Targets

| Target | Sessions | Change |
| --- | --- | --- |
| <code>aarch64&#45;apple&#45;darwin</code> |  | same |
| <code>x86&#95;64&#45;pc&#45;windows&#45;msvc</code> |  | same |
| <code>x86&#95;64&#45;unknown&#45;linux&#45;gnu</code> | Wayland | same |

### Declared access

| What | Why | Change |
| --- | --- | --- |
| <code>Network&#58; alerts&#46;example&#46;com</code> | <code>Loads made&#45;up alerts&#46;</code> | **new** |
| <code>Network&#58; sky&#46;example&#46;com</code> | <code>Loads the made&#45;up conditions&#46;</code> | same |

Deckly services in the manifest: <code>example&#46;weather</code>

Paid services: none

### Dependencies

- <code>Cargo&#46;lock</code>: 3 packages
- Advisories: RustSec database <code>dddddddddddddddddddddddddddddddddddddddd</code>
- Since the last published release: 3 changes
  - <code>changed deckly&#45;sdk 0&#46;0&#46;1 to 0&#46;0&#46;2</code>
  - <code>removed moonrise 0&#46;3&#46;0</code>
  - <code>added sunrise 1&#46;1&#46;0</code>

### Packages

- <code>https&#58;&#47;&#47;github&#46;com&#47;deckly&#45;fixtures&#47;sample&#45;sky&#47;releases&#47;download&#47;v0&#46;0&#46;4&#47;com&#46;example&#46;sky&#45;0&#46;0&#46;4&#46;decklyPlugin</code>
  - 1264 bytes, SHA-256 <code>233e7294b72721f974cc3767ccd8b927ee83113986c4295dfe98a40caac435dd</code>
  - 5 files, 548 bytes unpacked
  - built by <code>deckly&#45;fixtures&#47;workflows&#47;&#46;github&#47;workflows&#47;build&#45;plugin&#46;yml&#64;bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb</code>
  - in <code>https&#58;&#47;&#47;github&#46;com&#47;deckly&#45;fixtures&#47;sample&#45;sky&#47;actions&#47;runs&#47;1&#47;attempts&#47;1</code>

### For the reviewer

No submitted code was built or started. These checks cannot show that a plugin is harmless. Read the source for code that updates itself, downloads programs, runs logic from a server or is obfuscated, and compare what it does with the access above. Look at the images and the texts.
