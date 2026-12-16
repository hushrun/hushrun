# 0211. `hushrun repeats`: what CI ran again on files that had already passed

- **Status:** proposed; being built
- **Date:** 2026-12-16
- **Rules:** C-211 (new); C-16 changed (init's line comes from C-211's engine when it can)
- **Read with:** [0001](0001-source-digest.md), [0037](0037-any-language-from-cis-own-files.md),
  [0044](0044-one-key-for-runs-that-differ.md), [0210](0210-watch-mode.md)

## Context

hushrun skips a check when the exact files it depends on already passed it. Someone deciding
whether to install it wants to know what that would have saved on their own repository, and today
the only answer is one line of `hushrun init` (C-16): `Last 30 days, CI ran 96 times on code it had
already passed: about 11 h.` That line is counted from GitHub's list of workflow runs alone. It
groups runs by workflow and commit tree, and counts each later run's whole wall time. So it:

- counts a whole run, deploys and setup included, where hushrun would skip only the steps that run
  checks, and still check out, set up toolchains and look the result up;
- can't tell a check from a deploy, a matrix variant from another, or a job that changed from one
  that didn't;
- calls two runs of the same tree the same, though most checks read only part of the tree: a
  change to `README.md` is a new tree and nothing CI should run again;
- says nothing of the checks run before the push, on a laptop or in a coding agent's sandbox,
  which GitHub never sees and hushrun skips too.

GitHub's API has what a better count needs: every run of a window with its workflow file, event,
commit and tree (`GET /repos/{owner}/{repo}/actions/runs`), and every job of every attempt, with
its runner's labels and each step's name and times (`GET …/actions/runs/{id}/jobs?filter=all`).
The workflow file at the run's commit says which steps run checks: init already reads it
(ADR 0037), with the one table of commands that are checks (`cmd/setup/checks.rs`) and the
replay of what CI fills in, matrices included (`cmd/setup/replay.rs`). A blobless clone
(`git clone --filter=blob:none`) has every commit and tree of the repository, and fetches a file
only when it is read.

Two limits shape the design. The runs list returns at most 1,000 runs for a filtered query. And
standard GitHub-hosted runners are free for public repositories, so dollars mean something only
for private ones, larger runners and self-hosted machines.

## Decision

1. **A command, `hushrun repeats`** (C-211), for any GitHub repository: the one its `OWNER/NAME` argument names,
   without a checkout, else the one `origin` names. It reads the last 30 days
   (`--days`, at most 90) and prints text, or with `--format json` the same facts as
   `hushrun-repeats/v1` (`docs/schemas/hushrun-repeats.v1.schema.json`).

2. **The unit is a step, not a run or a job.** Each step of each job is mapped to the workflow
   file as it was at the run's commit (`git show SHA:PATH` in the clone): the API's job to the YAML
   job, by the name GitHub renders from its `name:` or key and its matrix values; the API's step to
   the YAML step, by name, in order; the step's command to a check, by `hushrun run NAME -- …`, or
   else by the same table of checks init uses. Only a step that runs a check is counted. The saving
   is **the step's own time** (`completed_at` − `started_at`), never the job's: checkout, toolchain
   setup and hushrun's own lookup still happen when a check skips, so nothing else is taken off.

3. **What makes two executions the same.** An execution's identity is the workflow file's path,
   the YAML job's key, the variant's matrix values, the check's name, the step's command as CI
   filled it in, and the check's **scope key** at the run's tree (item 6). Two executions with the
   same identity ran the same check, with the same command, in the same job variant, on the same
   files. The command is in it because hushrun's run key holds it (C-9): a step whose command
   changed while its scope's files didn't runs again, and is no repeat.

4. **A repeat** is an execution that started after an earlier execution with the same identity
   had **completed with success**. hushrun would have had that pass and skipped it.
   - One that started before any earlier one had finished passing ran **in parallel**: not a
     repeat, since hushrun would not yet have had the result. This is conservative on purpose.
   - A repeat that failed is a **flaky rerun**: hushrun would have skipped it too, but it says
     something else to the reader (the check fails sometimes on files that pass), so it is counted
     apart.
   - A **re-run attempt** (`run_attempt` above 1) of a job whose check passed in an earlier
     attempt is a repeat, like any other.
   - A repeat in a run whose event is `schedule` or `workflow_dispatch` is counted apart, as
     **scheduled and manual**: such runs are often meant to run again.
   - A step that was skipped or cancelled, or has no start or end time, didn't run: no time.

5. **Never counted, and listed with the reason, so the reader sees the coverage:**
   - a job with an `environment:`, and a job or step that deploys or publishes (one table, with
     tests: actions such as `actions/deploy-pages`, commands such as `npm publish`,
     `cargo publish`, `docker push`);
   - runs of workflows that aren't files of the repository (`dynamic/…` paths: Dependabot,
     CodeQL's default setup);
   - an API job no YAML job matches (exactly, or without its parenthesized suffix when that leaves
     one candidate), and a workflow file that can't be read or parsed at the run's commit;
   - a step whose command the table doesn't know, or knows can't skip safely, and a remote action
     (`uses: owner/repo@ref`), which isn't followed;
   - **commands inside scripts** (`run: ./ci/test.sh`): not recognized for now. Reading the script
     with the same table is a later step. Local reusable workflows and local composite actions
     are followed, one level at a time, with a limit.

6. **A check's scope, and its key at an old tree.**
   - With a `hushrun.yaml`, its scopes, exactly as `hushrun run` reads them: **today's file is
     applied to the old trees**, and the output says `scopes from hushrun.yaml at HEAD`.
   - Without one (a repository that hasn't installed hushrun), the scopes `hushrun init` would
     propose, from init's own detection on the clone at HEAD, writing nothing: `init's proposal at
     HEAD`.
   - A check init can't scope gets the whole tree minus the files that never change a check's
     result: `**/*.md`, `docs/**`, `LICENSE*`, `.github/ISSUE_TEMPLATE/**`, and image files. That
     list is written once, in one place, with a test: `whole tree minus documentation`.

   The **scope key** is computed from the tree's entries at the run's `head_commit.tree_id`, read
   from the clone without a checkout: each path the scope selects (D-7's filter, `digest.exclude`
   included), its kind (D-3's `f`, `x`, `l`, `g`, from git's mode as D-3 canonicalizes it), and its
   git object id. Two trees give the same key exactly when they hold the same paths, of the same
   kinds, with the same object ids. Git's object ids are content hashes (a blob's id is the hash
   of its bytes as stored, the bytes D-3 hashes), so within one repository the same id is the same
   content, and the key is equal exactly when the D-5 digest of that scope would be equal. The key
   is not a D-5 digest and is never compared with one, sent, or recorded: it only tells two
   executions apart. Keys are cached by tree and scope.

7. **Minutes and money.** Runner minutes saved are the repeats' step times, by runner class from
   the job's labels: Linux, Windows, macOS, a larger GitHub-hosted runner, self-hosted, unknown.
   Billed-equivalent minutes are those minutes times the class's multiplier, from one price table
   in the code that names the GitHub page it comes from and the day it was read. Self-hosted
   minutes are reported as minutes, `price unknown`. Dollars are only ever **at list price**: what
   it costs for a private repository; for a public one, labeled `at list price if this were
   private`, since standard GitHub-hosted runners are free for public repositories.

8. **Time to green.** Per push to a pull request (its `head_sha`) whose `pull_request` runs all
   completed with success: the median time from its first run's start to its last run's end,
   and the same with each job's end moved earlier by its repeat steps' time, a run then ending
   with the latest of its jobs. A push is green when every workflow it started is: taken run by
   run, a workflow of 30 seconds (a release plan) would stand for CI's hour, as it did on
   `hushrun/hushrun`, where the median per run was 1 minute and per push 50. The second figure
   ignores jobs that wait for others (`needs:`), whose start would move earlier too, so the
   time it saves is a **lower bound**. It is the developer's wait, apart from the bill.

9. **Two halves, always shown apart, never blended.**
   - **Measured: CI repeats.** Items 2 to 8, from GitHub's data only. This is the number that can be
     defended line by line.
   - **Estimated: runs while developing.** For each **pushed version**, a distinct tree that
     reached CI through `push` or `pull_request`, hushrun looks for evidence that a coding agent
     wrote it in the commits since the branch's previous tested tree: agents' co-author and footer
     lines, agents' bot authors, branch names with agents' prefixes (`claude/`, `codex/`,
     `copilot/`, `cursor/`, `devin/`). The patterns are one table in the code, each with an
     example from a real public repository and a test; an agent it doesn't know isn't detected,
     which keeps the estimate low. **The assumption, written in the output in words:** a version an
     agent wrote had each of its counted checks run once before the push, taking the same time as
     in CI (the shortest of its executions on that tree). One run, at CI's speed: both low, so a
     reader can only argue it up. Two figures: over the agent-written versions (shown first), and
     over every pushed version (if people run the checks before pushing too). It is reported in
     hours, never in dollars: a laptop's or a sandbox's time isn't runner money.
   - **Total:** the measured repeats plus the estimate, a range from the first figure to the
     second. Flaky reruns and scheduled and manual repeats stay apart, outside it.

   A reader who distrusts one invented multiplier distrusts the measured half with it. So the
   estimate never moves into the measured half, is never labeled measured, and every number says
   what it counts; a number with no data says so, and is never printed as 0.

10. **How it reads GitHub.**
    - Through `gh`, the GitHub CLI, signed in as the person: hushrun never asks for, reads, prints
      or stores a token. Without `gh`, or signed out, it says exactly what to run and stops with a
      usage error.
    - **Read-only.** It writes nothing to the repository and talks to no hushrun server. It writes
      only its cache.
    - **The 1,000-results limit.** The window is read in one-day windows (`created=FROM..TO`), and a
      window whose answer reaches 1,000 runs is halved and read again, until none does.
    - **The cache.** Every answer and the blobless clone are kept in a cache folder (`--cache`, by
      default in hushrun's cache directory), each answer written whole (a temporary file, then a
      rename). A completed run's jobs never change, so they are kept by run and attempt and never
      asked again; a run still in progress is counted as such and never cached. `--offline` asks
      GitHub nothing and answers from the cache: a rerun costs no request.
    - **What couldn't be read is counted, never silent:** runs whose jobs couldn't be read
      (deleted, 404), and, when the rate limit runs low, the runs not read and when the limit
      resets. It then stops and answers with what it read.

11. **`hushrun init`'s line** (C-16) comes from this engine when it finishes within init's 10 s
    budget, else from today's run-level count, with the same wording.

## Consequences

- The number a person sees is per check and per step, with a table of how CI's jobs mapped to
  checks first, so they can see what was counted and why before they read a total.
- The measured half is lower than the run-level count: it leaves out setup, deploys, unknown
  commands and parallel runs. It should also be lower than what hushrun really skips once
  installed, never higher. The validation (plan A11) compares it with hushrun's own public CI
  logs, where real skips are known.
- What makes a repeat is the scope key, not the run key (C-9). The command and the job variant
  stand in through the identity's workflow, job, matrix and check name. The key reads the
  committed tree: files an earlier step writes into the checkout, and inputs outside the
  repository (C-9's `external`), are invisible to it.
- Today's `hushrun.yaml` applied to an old tree can call two trees the same that the file as it
  was then would have told apart, or the other way round. The output says so (`scopes from
  hushrun.yaml at HEAD`).
- Scripts are a known gap: a repository whose CI runs `./ci/test.sh` shows its checks as not
  recognized, with their time, until scripts are read.
- The price table goes out of date; it names its source and the day it was read, and the output
  says where its prices came from.
- A first run on a busy repository costs a request per run, within the 5,000 an hour a signed-in
  `gh` has; reruns cost one list request per day of the window, and none with `--offline`.
- `hushrun-repeats/v1` is a contract: fields are only ever added. The study of public repositories
  (plan Phase B) reads it.

## Alternatives considered

- **Count runs, as init does today.** Cheap: one list, no jobs, no clone. But it counts deploys and
  setup, can't tell checks apart, and calls a README change a new tree. Kept only as init's fallback
  when the step-level count doesn't finish in 10 s.
- **Count a job's whole time.** Simpler than steps, but a skipped check still checks out, installs
  its toolchain and asks hushrun: counting those minutes would promise a saving hushrun doesn't give.
- **Compute the real D-5 digest of each scope at each tree.** D-5 hashes each file's bytes, so it
  needs every blob of every scope at every tree: in a blobless clone that is a download of most of
  the repository's history, and D-9 refuses a partial clone outright. Blob ids are already content
  hashes, and give the same equality from the trees alone.
- **Group by tree, as init does.** Any change anywhere is a new tree. Scopes are what make a skip
  happen after a change elsewhere, so the count must use them, or it undercounts exactly where
  hushrun helps most (ADR 0037's monorepos).
- **Count parallel executions as repeats.** Two jobs on the same files that start together both
  run under hushrun too: neither has the other's result yet. Counting them would overstate.
- **One number, measured times an assumed factor for local runs.** The readers are engineers; one
  invented multiplier makes the measured half doubtful too. The two halves stay apart, the
  estimate's assumption in words beside it.
- **A token of hushrun's own, or the anonymous API.** hushrun never handles a person's GitHub
  token, and anonymous access allows 60 requests an hour, too few for one repository. `gh` is
  already signed in where people work.
