# 0177. A hushrun.yaml that names no repository

- **Status:** proposed; built; item 2's exception for `hushrun init` amended on 2026-12-03
  (below)
- **Date:** 2026-12-03
- **Rules:** C-2 and C-14 changed; relies on C-9 and C-10

## Context

C-2 made `repository` required in every `hushrun.yaml`. A file a person or a coding agent writes
by hand for `hushrun run` alone, with `version` and `checks`, perhaps to turn `tests: reuse` on,
has no reason to name it, and so it failed to parse. Every run then said `running without
skipping: can't tell which code this is (hushrun.yaml:2:1: missing field repository)`, and nothing
skipped until someone read the line. With no `hushrun.yaml` at all, the same clone skipped: a run
takes the repository from the CI provider, else from the `origin` remote (C-10). Adding the file
turned skipping off. `doctor` failed on it, and `backend:` in such a file was silently dropped,
since the reading that finds it parsed the file the same way.

C-2's reason for the rule is evidence: a pipeline's events and a deploy's evidence name the
repository, and a guess from the CI or the remote can differ in case or form from what the
server holds, which would silently invalidate evidence (E-8). A run's key holds no repository
(C-9): the id a result names decides only where it is recorded and who may read it, never
whether some other code's pass stands for this one.

## Decision

1. **`repository` is required where the file records events:** with `repository_url`, `deploy`
   (or the retired `stages`), `artifacts` or `transparency_log`. Without it the error, at that
   key, is ``repository` is required here: add `repository: <host/owner/name>``.
   `Policy::records_events` says the same of a parsed file.
2. **Elsewhere it may be left out.** `Policy::parse_with(file, bytes, named)` asks `named` only
   when the file names none and records no events; the CLI gives it the CI provider's id, else
   the `origin` remote's, the order C-10 already uses. Every command that reads the file of the
   clone or revision it evaluates does it so: `Content::open` (the worktree's file, `--config`,
   `--config-ref`), the backend a file names, and `policy validate`. `Policy::parse` stays strict:
   `hushrun init`, which writes the file, still reads only a file that names it.
3. **One representation.** `Policy.repository` stays a `String`, and `Policy.repository_from`
   (`File`, `Ci` or `Origin`) says where it came from. Making the id optional everywhere would
   touch some 34 uses in pipeline commands, which need the file's own id and get it by rule 1.
4. **When nothing names one,** the file can't be read, and `hushrun run NAME -- COMMAND` says
   `<NAME> running without skipping: hushrun.yaml names no repository and this clone has no
   origin remote; add repository: <host/owner/name>`, the one line that fixes it.
5. **doctor** names the id with ` (from the origin remote)` or ` (from the CI provider)` after it.

## Consequences

A hand-written file with only checks skips as a clone with no file does. A file that later gains
`repository_url` or `deploy` must gain `repository` too, and says so at that key.

A clone with neither an origin remote nor a CI provider's id, and a file that names no
repository, still runs every check, where the same clone with no file at all skips: such a file
is rare (a fresh `git init` with a hand-written file), and the line says what to add.

## Alternatives considered

- **`repository: Option<String>` everywhere.** The cleanest type, but most uses are a
  pipeline's, which must have the file's own id; each would gain an error path that rule 1
  already rules out.
- **Keep `repository` required and improve the message.** It still turns skipping off for the
  people least likely to read why: an agent adding `tests: reuse` by hand.

## Amendment 1: init reads it too, and writes the line (2026-12-03)

Item 2 kept `hushrun init` strict, so init called a file with only `version` and `checks` one that
doesn't parse: it left the file and CI's files alone, and wrapped nothing there, where
`hushrun run` read the same file and skipped.

1. **init reads the file as `hushrun run` does,** with `Policy::parse_with` and the same id: the
   CI provider's, else the `origin` remote's. So do its plan of `hushrun.yaml` and the repository
   id it shows.
2. **Writing it, init adds the line.** init is a writer, and the file it leaves should say what
   the run took from elsewhere: every write of init's, the scopes' and the backend's, the
   repository's URL and log key, and a move to another org, first adds `repository: <id>` after
   the `version:` line, or first when there is none, every other byte kept. The plan says
   `adds repository: <id>, which hushrun run takes (from the origin remote) until the file names
   it`.

