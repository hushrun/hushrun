# 0179. A script npm runs before a wrapped one

- **Status:** accepted; built
- **Date:** 2026-12-03
- **Rules:** C-15 changed (**A script the package manager runs around a check**, new; doctor's
  `scripts` line)

## Context

npm runs `prelint` before `lint`, and `postlint` after it, whatever `lint` runs. A wrapped
`"lint": "hushrun run -- eslint ."` skips ESLint, and npm still runs `prelint` first. In a
repository whose four web checks each had a `pre` script that generates files, a full skip pass
took 8.7 s, 5.9 s of it in those scripts: 1.3 to 1.6 s for each check that skipped, against 0.15
to 0.2 s for the others. Nothing in init, `ready` or `doctor` read `pre<name>` or `post<name>`.

Which package managers run them for a script of the repository's own, as their documentation
says:

- **npm** runs them, unless `ignore-scripts` is set: then `npm run` runs the script it is asked
  for and neither of them.
- **pnpm** runs them when its `enable-pre-post-scripts` setting is on. Its default is on from
  pnpm 9; pnpm 7 and 8 had it off.
- **Yarn 1** runs them. **Yarn from 2 on** never does: its documentation says it intentionally
  doesn't support arbitrary `pre` and `post` hooks for user-defined scripts.
- **Bun** runs them: `bun run clean` runs `preclean` and `postclean`.

A `pre` script may generate what the check reads, so it can't simply go. It can run inside the
check: then a skip runs neither, and a run runs both, in the same order.

## Decision

1. **init moves them into the check.** For each script X that runs through hushrun once init is
   done, a check init wraps now or any script that runs through hushrun already whatever its
   name, with `preX` or `postX` that the repository's package manager runs:

   ```json
   "X:checked": "<preX> && <X's commands> && <postX>",
   "X": "hushrun run X -- npm run X:checked"
   ```

   and `preX` and `postX` go. `X:checked` takes `preX`'s place, else `postX`'s. X's commands are
   its own once each `hushrun run … --` in front of them is taken off; the check keeps the name
   and the `--scope` its runs gave, else takes the script's, made a name (C-9), and the package
   manager in the line is the repository's (`pnpm run`, `yarn run`, `bun run`).
2. **`&&`, never `sh -c`.** Every shell a package manager runs a script with reads `a && b` the
   same way, Windows' `cmd.exe` included. So a script moves only when each of its commands can be
   joined so and mean the same: commands joined by `&&` alone, no `#`, which may start a comment
   that would swallow what follows, and none of the shell's own `exit`, `cd`, `export` and the
   like, which would change what follows. Otherwise it stays, and the plan says why. It stays too
   when package.json has an `X:checked` already.
3. **Only where they run.** The package manager is the one init installs with (C-15). npm moves
   them unless `.npmrc` sets `ignore-scripts=true`; Yarn 1 and Bun always; pnpm when `.npmrc`
   sets `enable-pre-post-scripts=true` or `pnpm-workspace.yaml` sets `enablePrePostScripts: true`,
   or neither turns it off and `packageManager` names pnpm 9 or later. Yarn from 2 on, and a pnpm
   init can't tell runs them, move nothing: moving them would run them where they didn't run.
4. **Shown, and undone by hand.** The plan lists each move under package.json, `"prelint" →
   "lint:checked": "<command>", since npm runs prelint before lint even when hushrun skips it`,
   then `To have the package manager run a pre or post script outside the check again, move it
   back in package.json; hushrun init --keep-pre-scripts leaves them as they are.` A script that
   stays is among those init leaves, with why. The plan's JSON has `preScripts`, only when there
   is one: each script's package.json, name, `pre` and `post`, the package manager, and `into`,
   `command` and `runs` when they move, else `why`.
5. **`--keep-pre-scripts`** leaves them all as they are.
6. **A second init moves nothing:** there is no `pre` or `post` script left, and `X:checked` is
   no check of init's.
7. **doctor** warns for each script that runs through hushrun with a `pre` or `post` script the
   package manager runs, by the same answer: `warn  scripts  web-lint: npm runs preweb-lint before
   hushrun can skip it; hushrun init folds it into the check`, and for a `post` script `… runs
   postX after it, even when hushrun skips it; …`.

## Consequences

- A skip of such a check costs what a skip costs, with nothing run around it.
- A run runs the `pre` script inside the check, as npm ran it before: the check's key now holds
  `npm run X:checked`, so each check runs once more, and its output shows the generator's.
- Something else that relied on `npm run X` writing what `preX` writes after a skip no longer
  gets it. That is the case `--keep-pre-scripts`, or putting `preX` back, is for.
- In a repository already set up, a plain init makes the same move, with its other edits.
