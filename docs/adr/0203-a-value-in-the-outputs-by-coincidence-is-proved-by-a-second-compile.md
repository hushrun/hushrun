# 0203. A value in the outputs by coincidence is proved by a second compile

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** B-24 changed; B-10, B-16 read
- **Relies on:** [0202](0202-reads-from-a-sandbox-whose-network-adds-the-credential.md), whose
  last consequence names this change

## Context

B-24 keeps a block on its machine when an output holds, as it is, the value (8 bytes or more) of
an environment variable neither key holds (`unkeyed-value`): a proc macro that reads the
environment without telling rustc would otherwise put one machine's value in a block another
machine reuses, and a secret in a block anyone with the store can open.

The search can't tell where a value came from. In Claude Code on the web's sandbox, a build of
mdBook said `13 crates stay on this machine: their outputs hold the value of
CLOUDSDK_PROXY_ADDRESS, DEBIAN_FRONTEND, SHELL, which no key holds`. `/bin/bash` and
`noninteractive` are in the doc comments of mdBook's dependencies (`clap_complete`'s
`Shell::from_shell_path("/bin/bash")`, `shlex`'s "noninteractive contexts"), and rustc writes a
crate's doc comments into its metadata: the values are there by coincidence. ADR 0202 stopped the
line in runs that upload nothing; in a run that uploads (a CI runner whose `SHELL` is
`/bin/bash`, which is most Linux runners) those blocks still never reach the shared store, so
every other machine compiles them again.

Neither keying these variables nor ignoring them by name is sound: keyed, every runner's and
sandbox's shell would key its blocks apart; ignored, a build that does embed `SHELL` would travel
with one machine's value. B-10 already has the sound test for a variable that names a base:
compile once more with the variable changed and compare the bytes.

## Decision

1. **The proof.** A block that holds such values is compiled once more, into a scratch folder,
   exactly as the first time (the same arguments and B-9's additions) but with every variable
   whose value holds one of the values found set to another value (`hushrun-proof-<n>`). Every
   one, whatever its name: the shell's `_`, a CI system's own, a build tool's, so that no variable
   the search passes over can be where the value came from. Not those either key holds (the
   first key's variables, and those the dep-info names): another value of theirs is another key
   anyway, and changed they would change the compile's real inputs.
2. **The verdict.** The same bytes in every output: the values are in the outputs by
   coincidence, and `unkeyed-value` doesn't hold. Other bytes, or a second compile that fails or
   can't be made: it holds, exactly as before. The block records the verdict
   (`portable::ValueProof`, one enum: `not-tried`, `same`, `differed`, `through-extern`) in its description beside
   the variables' names (`"variables": ["SHELL"], "proof": "same"`); a value is never written.
   `portable::portable` is still the one function that decides, from the verdict.
3. **When.** Only where the proof could change where the block goes (`portable::worth_proving`,
   the one definition):
   - a value was found and nothing changed while compiling (B-11);
   - the run would upload: it has a relay that isn't `reads_only` (ADR 0202). A run that doesn't
     share, or reads only, uploads nothing, so it pays nothing;
   - no variable found reads like a secret (E-12's definition). A secret's value in a block is a
     secret shared, however it got there (a file in the checkout that holds a token is read by
     content and keyed, and a coincidence proof would let it travel);
   - with the values proved coincidental the block would be portable, or bound only to folders
     its keys hold (`bound_only`, which may leave from CI). A block that stays for another reason
     (a read outside every root, an unknown link environment) stays whatever the proof says.
   - no library or proc macro the block was built against (`--extern`) holds one of the values
     while it may not leave its machine itself (it isn't named portably; its record is read, and
     its file searched only then). The value may have come in through it: a program that prints
     a constant of a library whose proc macro read `GREETING` holds the value, but its own compile
     reads nothing of `GREETING`, so a second compile of it gives the same bytes on Linux. Its key
     names the library by its bytes, so no machine with another value reuses it, but the value
     would leave the machine inside it, which is what keeps the library here. Such a block stays,
     with the verdict `through-extern`, and costs no compile. An extern that may leave (its own
     values proved coincidental) lets its dependents be proved as any block is.
4. **How often: once per block.** A compile whose block the store already holds with the same key
   (an audit's, B-16) takes the verdict recorded with it when it was made for exactly these
   variables (`ValueProof::stored`). The key looked up holds the block's folders as the verdict
   `same` would bind them, which are the same whatever the verdict (`unkeyed-value` binds none). A
   block that went up is downloaded by the next machine, which compiles nothing; so in practice
   the shared store pays one extra compile per such crate and key, on the first machine that
   builds it.
5. **What's printed.** Nothing new. A proved block goes up like any portable one; the line
   `build: N crates stay on this machine: their outputs hold the value of …` counts only the
   blocks still held back.

## Why this is safe

- **The rule stays strict.** A block leaves only if a compile with every variable that could have
  carried the value set to something else wrote the same bytes: then the bytes don't depend on
  those variables, and another machine with other values would have written the same block. That
  is B-10's argument for a variable that names a base.
- **Secrets are never proved.** A name that reads like a secret holds its block back as before,
  whether or not its value came from the environment.
- **What it can't see** is what B-10's proof can't: a compile that writes something of the value
  only for some values (a proc macro that writes `/bin/bash` when `SHELL` ends in `bash`, and the
  other value doesn't) gives the same bytes and lets the block leave with the first machine's
  choice. Only the audit (B-16) and shared `observe` (B-33) catch it, as before for a value
  shorter than 8 bytes.

## Consequences

- In CI, mdBook's 13 crates held back by `SHELL`, `DEBIAN_FRONTEND` and the like go up after one
  more compile each, the first time each key is built; other machines download them.
- A block whose value really comes from the environment costs one more compile on every machine
  that builds it fresh, since its block never goes up for the next one to download. That is the
  case B-24 exists for, and rare; its verdict is kept with the block here.
- Descriptions gain `proof`, additive: a record from before reads as `not-tried`.

- **Found on Linux CI.** `build_share`'s greeting fixture (a proc macro reads `GREETING` without
  saying; `app` holds the value, the program `show` prints it) released `show` on Linux: its
  second compile, which only links `app`, gave the same bytes (`"proof":"same"`), and it went up
  with the value inside. On macOS a program's second link, into the scratch folder, gives other
  bytes whatever the value, so its proof differed there and hid it. The extern rule above holds
  both back on both systems, and a flow test without a linker (`flow_tests`) covers it.

## Alternatives considered

- **A list of harmless names** (`SHELL`, `DEBIAN_FRONTEND`, `TERM`, …). A build that embeds
  `SHELL` exists; the list would let its block travel with one machine's shell.
- **Prove in every run, uploading or not.** The verdict would be ready for a later run that
  uploads, but a block stored here is reused here, never uploaded later, and runs that read only
  (sandboxes) would pay a compile per such crate for nothing.
- **Unset the variables instead of changing them.** A compile that reads a variable only to test
  that it is set would give the same bytes either way; another value is the closer analogue of
  another machine.
- **Change only the variables the search named.** `_` or a CI system's variable with the same
  value could be what the compile read: the proof would pass and the block travel with it.
