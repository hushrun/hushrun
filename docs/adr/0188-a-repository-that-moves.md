# 0188. A repository that moves

- **Status:** proposed; the CLI built, the server's endpoint to come
- **Date:** 2026-12-03
- **Rules:** C-179 new; L-10 read
- **Amended:** 2026-12-05, decision 5 (a clone that points at a fork the server holds)

## Context

hushrun's server holds a repository's events, results and signers under its id, such as
`github.com/jdoe/shop`. A repository moved to `github.com/acme/shop`, with `hushrun.yaml` edited
to the new id, left the server holding the old one. `hushrun doctor` then failed twice:
`server protocol` with `one URL holds one repository`, and `signers`, whose answer was for the
other id. `hushrun ready` said every check had passed. Nothing said what had happened, or how to
move the repository on the server, since nothing could.

Three ids can disagree after a move: `hushrun.yaml`'s, the clone's remotes', and the server's.
Which two agree says what happened:

- the file and `origin` agree, and the server holds another: the repository moved, and the server
  didn't follow;
- `origin` and the server agree, and the file names another: the server followed the move, as it
  can by itself for a connected repository, since GitHub's numeric id survives a rename; only the
  file's line is left;
- the file (and the server) agree, and `origin` names another: renamed on the forge, and nobody
  edited the file. A fork looks the same, unless another remote, such as `upstream`, names the
  file's id;
- the server holds an id that can't be the same repository before and after a move (another host,
  and neither the owner nor the name in common): the URL is another repository's.

## Decision

1. **One function.** `moved::standing` decides which of these holds, from the three ids, when it
   is asked; doctor, `ready` and `init` call it and say the words its `Standing` gives. Nothing is
   stored, so a move on the forge or on the server shows at the next command.
2. **doctor.** Moved and Followed are one failure, `server protocol`, whose words say what to do;
   `signers` becomes a warning that points at it. Renamed is a `repository` warning with the line
   to change. Another repository's URL is the failure it was.
3. **ready and init.** `hushrun ready` adds one note, asking the server which repository it holds
   (one request, 3 s at most) only when `hushrun.yaml` names a server for events; the pre-push hook
   doesn't. `hushrun init` says the same note first, and, where the file still names the old id,
   offers to change that one line: `--yes` changes it, a terminal asks, `--dry-run` shows it. It
   writes the file whole, over the text it read, and leaves a file someone changed meanwhile.
4. **The move.** `hushrun repository move OLD [NEW]`, `NEW` this repository's id by default,
   asks the org's backend: `POST {base}/v0/repositories:move` with `{"from": "<OLD>", "to":
   "<NEW>"}` and the personal login `hushrun login` saved. The contract the server is written to:
   only an owner or an admin of the org moves a repository (403 for anyone else, an agent token
   included); the server renames the id in one transaction, guarded in the statement (`… WHERE
   repository = <OLD>`), audited, and keeps `OLD` leading to `NEW` until a time it chooses; 200
   `{"moved": true, "alias_until": "<RFC 3339>"}`; 409 when `NEW` is held already; 404 when `OLD`
   isn't held; the same move asked again, as a retry after a lost answer sends it, answers 200
   again. The CLI exits 0 on 200, 6 on 401 or 403 (access denied, §10.3) and on 5xx, 2 on 400, 404
   and 409, and refuses ids that aren't `host/owner/name` or are the same before sending anything.
5. **A fork the server holds** (amended, 2026-12-05). A repository set up under its upstream's
   id, whose clone then pointed at a fork with a server of its own, had `origin` and the server
   name the fork and `hushrun.yaml` the upstream: two ids no move joins, so doctor failed with
   `one URL holds one repository`, which said neither what was wrong nor what to change. When
   `origin` names what the server holds, the clone and the server agree, and the file's one line
   is wrong: `Forked`, a `server protocol` warning that says the line to change, `signers` the
   warning it is for Moved, the same note in `ready` and `init`, and init's offer to change the
   line. A server that holds what `origin` doesn't name either is still the failure.

## Consequences

- A moved repository fails doctor once, with the command that fixes it, and `ready` says so.
- The server's side, the endpoint, its transaction and the alias, is written separately; until a
  server answers it, `repository move` gets that server's 404 for a route it doesn't know, which it
  says in the server's words and exits 2.
- Whether a repository's old results follow its move, and what becomes of sessions made for the
  old id, are the server's to decide; the CLI says only what the server answered.
- A fork with no remote that names the upstream id reads as a rename; init then offers the edit,
  which a person can decline.
