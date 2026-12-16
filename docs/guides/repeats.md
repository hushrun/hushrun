# See what CI repeats: `hushrun repeats`

`hushrun repeats` reads a GitHub repository's own CI history and says, per check, how much of
CI's work ran a check again on files that had already passed it: the work hushrun would have
skipped. It works on any repository `gh` can see, installed or not, and changes nothing.

## Run it

You need `gh`, the GitHub CLI, signed in (`gh auth login`). hushrun asks GitHub through it and
never handles a token itself.

```bash
npx hushrun repeats                   # this repository, the last 30 days
npx hushrun repeats acme/shop         # any repository gh can see, without a checkout
npx hushrun repeats --days 90         # further back, at most 90 days
npx hushrun repeats --format json     # the same as data: hushrun-repeats/v1
npx hushrun repeats --offline         # again, from what the last run kept
```

The first run on a busy repository asks GitHub once per workflow run, and keeps every answer and a
blobless clone of the repository in hushrun's cache directory (`--cache DIR` puts them elsewhere).
A completed run's answers are never asked again, so a rerun costs little, and `--offline` asks
nothing at all. It writes nothing to the repository and talks to no hushrun server.

## Read it

```text
hushrun repeats: acme/shop, last 30 days (1,204 runs, 9,881 jobs read; 3 runs not readable)

How CI's jobs map to checks (scopes from hushrun.yaml at HEAD):
  ci.yml  test (ubuntu-latest, stable)   → check test     (scope backend)   counted
  ci.yml  lint                           → check lint     (scope all)       counted
  ci.yml  e2e                            → ./ci/e2e.sh    not recognized    not counted
  deploy.yml  deploy                     → deploys        not counted

Measured, CI repeats: checks that ran again on files that had already passed them
  312 steps, 41 h of runner time (58 h billed-equivalent; $27 at list price if private)
  by check: test 33 h · lint 8 h
  flaky reruns: 14 steps, 2 h · scheduled and manual runs: 6 h (apart)
  pull requests waited a median 9 min; without the repeats, 6 min

Estimated, runs while developing (GitHub can't see these)
  62% of 410 pushed versions came from coding agents. If each had its checks run once before the
  push, at CI's speed: 52 h. If every pushed version did: 84 h.

Total: 93–125 h in 30 days.
```

Start with the table: it says which of CI's jobs and steps were counted as checks, and why the
others weren't. Then the two halves, which are never added into one unlabeled number:

- **Measured** comes from GitHub's data alone. A step counts as a repeat when it ran a check, in
  the same workflow, job and matrix variant, on the same files of the check's scope, after an
  earlier run of it had passed. Its saving is the step's own time: checkout and toolchain setup
  still happen when a check skips, so they aren't counted. A step that started while the earlier
  one was still running isn't a repeat, since hushrun wouldn't have had the result yet. Repeats
  that failed (flaky reruns) and repeats in scheduled or manually started runs are shown apart.
- **Estimated** is the same checks run before the push, on a laptop or in an agent's sandbox,
  which GitHub never sees. It counts the pushed versions whose commits show a coding agent wrote
  them (an agent's co-author line, bot author or branch name), and assumes each had its checks run
  once, at CI's speed. The assumption is low on purpose, and the output says it in words. The
  second figure is the same for every pushed version, if people run the checks before pushing
  too. It is in hours, not dollars: a laptop's time isn't runner money.

The total adds the measured repeats to each estimate, so it is a range. When the measured repeats
come to less than 2 hours (`--min-hours`), the output says plainly that CI rarely repeats work
there, and gives no total.

Dollars are at GitHub's list price. Standard GitHub-hosted runners are free for public
repositories, so for one of those the figure reads `at list price if this were private`; minutes
and the wait for a pull request's checks are what it saves there. Self-hosted minutes have no
price.

Scopes come from `hushrun.yaml` at HEAD, applied to every older commit; without one, from the
scopes `hushrun init` would propose; for a check init can't scope, the whole tree minus Markdown,
`docs/`, licence files, issue templates and images. The first line of the table says which.

## What it doesn't count

- Deploys and publishes: a job with an `environment:`, and steps such as `actions/deploy-pages`,
  `npm publish`, `cargo publish` or `docker push`.
- Commands it doesn't know as checks, or knows can't skip safely; remote actions; and commands
  inside scripts (`run: ./ci/test.sh`), which it doesn't read yet.
- Jobs it can't match to the workflow file as it was at that commit, and workflows that aren't
  files of the repository, such as Dependabot's.
- Setup: checkout, toolchains, caches and the runner's own steps.

Each of these is listed with its steps and time, so you can see how much of CI the count covers.
The rules are spec [C-211](../spec/07-configuration.md) and
[ADR 0211](../adr/0211-hushrun-repeats.md); the JSON is
[`hushrun-repeats.v1.schema.json`](../schemas/hushrun-repeats.v1.schema.json).
