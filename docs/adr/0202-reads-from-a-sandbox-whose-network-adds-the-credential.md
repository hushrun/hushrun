# 0202. Reads from a sandbox whose network adds the credential

- **Status:** proposed; built (the CLI and, in the private repository, the backend's half)
- **Date:** 2026-12-05
- **Rules:** B-25, B-26, B-24 and B-240 changed; B-34, B-63 read
- **Relies on:** [0193](0193-build-reuse-with-a-credential-the-network-adds.md),
  [0196](0196-a-layer-the-sandbox-cant-fetch-from-storage-comes-through-the-registry.md)
- **Read with:** [0201](0201-a-lookup-that-may-decide-a-skip-waits-as-long-as-an-answer-takes-here.md),
  which lengthens the wait for a lookup that may decide a skip and leaves sharing to decision 1
  here

## Context

ADR 0193 made the build layer use the credential a sandbox's network adds (`HUSHRUN_AUTH=proxy`,
Claude Code on the web), reading only. In that sandbox, on the mdBook fixture with 0.25.1 and the
backend's half deployed, nothing was reused all the same:

- every build said `296 crates built, none reused`: the shared store gave nothing, and no line said
  the store's host couldn't be reached;
- a baked store pulled into `HUSHRUN_BUILD_LOWER` was `ignored: nothing here verifies it (no answer
  from a backend it was baked from, …)`;
- `13 crates stay on this machine: their outputs hold the value of CLOUDSDK_PROXY_ADDRESS,
  DEBIAN_FRONTEND, SHELL, which no key holds`.

The network allows hushrun's API and registry and nothing else: `curl` to the object store's host
(`<account>.r2.cloudflarestorage.com`) fails to connect.

### What vouches for a baked store

Nothing of it goes to the object store. As the run begins, before COMMAND starts, the relay sends
`open` (`POST {base}/v0/build/open`) and then looks the store's rows up, a few hundred addresses a
request and eight requests at once, without fetching (`POST {base}/v0/build/blocks/lookup`, `fetch:
false`), to the API's host. The requests carry no `Authorization`: the network adds it. Each waits
on its server's silence, 30 seconds, and nothing else limits them (ADR 0144). The rows the backend
serves in the repository's trusted scope, with the same outputs, SHA-256 and size, are the run's
evidence (B-63).

That works through such a network. A local backend (this repository's server code), MinIO for the
store, and an HTTP proxy that adds a bearer agent token for the API's host and answers the store's
host with its own 403 reproduce the sandbox; there a store baked from that backend is vouched for
and reused (`2 of 2 crates reused (2 from the baked store)`), the shared store's lookups find every
block, and the downloads are refused at the store's host.

### Why the sandbox never asked

The same setup reproduces the sandbox's lines exactly once the first request is slow. A run that
shares only starts its relay when its results lookup said the org shares (`Hushrun-Build: on`,
B-25). Since ADR 0174 the check doesn't wait for that lookup beyond a budget: under a second for a
check this machine never ran (ADR 0194). A sandbox's first request goes through the network's proxy
(its name, TLS, the proxy itself) and takes longer than that, so the check started while the lookup
was still on the wire. The build session then began with no answer, took the silence for "the org
doesn't share", and started no relay: nothing was looked up (so no download was tried, and no line
named the store's host), and the baked store had nobody to vouch for it, which says the same "no
answer" as a backend that didn't answer. With `hushrun build on` written earlier in that sandbox's
image the session still began, which is why the lines were said at all; without it the run says
nothing.

So the proxy credential wasn't the cause: the coupling of the build layer to a results lookup the
check had stopped waiting for was. It is not proxy-only: any machine whose lookup is slower than the
check's wait (Cursor's sandbox printed no build line at all in the same round) loses the shared
store for that run.

### The store's host out of reach

Downloads, a shared `observe`'s comparisons and `hushrun build fetch` follow `get` links to the
object store. In such a network every one fails, and before this ADR the run said which host to
allow and compiled. ADR 0196 gave the registry's layers a way around (the registry streams them); a
block's pack had none.

An egress proxy can refuse a host two ways. Claude Code on the web's refuses the `CONNECT` itself
(`curl` reports no status: `000`), which reqwest reports as a failure to connect. A proxy that
terminates TLS for every host, or one asked for an `http://` URL, answers the request itself with
an HTTP error, typically 403 with a page of its own, and ADR 0196 took that for the store's answer:
a failure, no fallback.

### Values in outputs

B-24 keeps a block on its machine when an output holds the value (8 bytes or more) of a variable no
key holds. `SHELL=/bin/bash` and `DEBIAN_FRONTEND=noninteractive` are in mdBook's dependencies'
doc comments (`clap_complete`'s `Shell::from_shell_path("/bin/bash")`, `shlex`'s "noninteractive
contexts"), which rustc puts in the crate's metadata: the values are there by coincidence, not read
from the environment. (`CLOUDSDK_PROXY_ADDRESS`'s value wasn't recorded; an address such as a
loopback IP is as common a string.) The search can't tell a coincidence from a value read without
saying (that is what it is for). But the line only says why blocks don't go up, and a run that reads
only uploads nothing anyway.

## Decision

1. **Silence is no answer.** Outside CI, a run whose results lookup gave no answer by the time the
   build session begins, and that can send, lets `open` say whether the org shares, as a GitLab job
   with no lookup does (`BuildAccess::unanswered`, `ShareStart::open_decides`). The relay starts;
   `open` answers as the run begins; an org that doesn't share stops it silently. A lookup that
   answered without `Hushrun-Build: on` is still the org's "no", and no request follows it (B-25's
   "an org that doesn't share pays no request"). In CI nothing changes: the check waits for the
   lookup there. This is the one answer to a lookup given up for its wait: ADR 0201 makes that
   rarer (twice the last first answer here, up to 3 s) and keeps no word on sharing of its own.
2. **The backend sends a pack** (`POST {base}/v0/build/blocks/get`, build-v0 §4, the private
   repository): body `{"kind", "address", "repository"?, "commit"?}`; the answer is the pack's bytes,
   `application/octet-stream`, of the row's size, read by the server from its store. It answers
   only what the caller's `lookup` with `fetch` would link to: the same caller, scopes, use and
   suspensions; 404 `not_served` otherwise, and, like every build route, 404 where the org doesn't
   share. It reads only; it gives no caller anything a link wouldn't.
3. **A store out of reach: packs come through the backend.** The relay's downloads and comparisons
   ask a pack from its link while the store's host can be reached. When the link's connection fails,
   or the network between refuses it (below), the pack is asked of the backend's `get`; when that
   sends it, the run's `Storage` moves to `ThroughBackend` and every later pack goes there at once,
   with one line: `build: the shared store's host, <host>, can't be reached from here: downloading
   through <backend host> instead (allow <host> for faster downloads)`. A backend from before the
   route (404 with another code, or 405) moves it to `Unreachable`: the line that names the host to
   allow, as before, and no download is tried again in the run. A store out of reach is not the
   backend's failure: it rests nothing (B-26). `Storage` is one field of the relay's state with one
   function that moves it (`State::store_out_of_reach`).
4. **The network's refusal is told from the store's answer** (`blocks::refused_by_network`, the one
   definition): a status a proxy refuses with (403, 407, 451, 502, 503, 504, 511) whose body isn't
   the store's own error, the XML `<Error>` with a `<Code>` every store that takes the S3 way of
   signing answers (`blocks::is_store_error`). An expired link's 403, a missing object's 404 and the
   store's own 5xx stay the store's. `hushrun build pull` and `hushrun packages pull` (B-240) take
   such an answer on a redirect's host as the host out of reach too, as ADR 0196 takes a failed
   connection.
5. **A run that uploads nothing says nothing of unkeyed values.** The session's relay records that
   the run reads only (`Share::reads_only`, from `share::reads_only`, the definition
   `what_a_run_does` uses), and the B-24 line is said only by a run that would upload. The search
   and what it records don't change.

## Why this is safe

- **No new reach.** `get` serves what a link from `lookup` already gives the same caller, under the
  same rules, in the same statement (`blocks::lookup`). A bearer agent token still reads only its
  repository's trusted scope (ADR 0193).
- **Nothing is trusted more.** A pack that comes through the backend is checked against its row's
  size and SHA-256, and its files against the outputs, exactly as one from the store.
- **No secret moves.** The request carries the credential every build request carries (here, none:
  the network adds it). A link's signature never reaches a line.
- **Unkeyed values.** Leaving out the line changes no decision: the block stays on the machine as
  before, and a run that reads only couldn't have uploaded it.

## Consequences

- In Claude Code on the web, a run whose first lookup is slow still vouches for its baked store and
  reads the shared store; downloads come through the API. The backend's half must be deployed for
  `get`; until then such a sandbox reuses its baked store (item 1 needs no server change) and says
  which host to allow for the shared store.
- A run outside CI whose backend is out of reach now starts a relay whose `open` fails, in the
  background, as it does when the lookup said the org shares and the backend went quiet after; B-34
  holds through the relay ("no server could be reached in this run"). It costs the run one `open`,
  sent twice, against a server that doesn't answer.
- **Cost of the detour.** Each pack crosses the backend: its bytes are read from the store by the
  server and sent on (Cloud Run egress, and an R2 read that egress doesn't add to). Measured
  locally (debug server, MinIO and the backend on the loopback), mdBook-core's 48 packs, 37.5 MB:
  0.17 s one at a time and 0.13 s eight at once straight from the store, 0.42 s and 0.22 s through
  the backend (warm; cold, 0.46/0.86 s against 2.09/0.33 s). In a sandbox the link to the API, not
  the server, sets the pace; a pack of a few hundred KB costs one request more than a link's GET.
  Allowing the store's host removes the detour.
- `SHELL`, `DEBIAN_FRONTEND` and the like still hold blocks back in a run that uploads (a CI runner
  whose shell is `/bin/bash`). The sound fix there is B-10's: compile once more with the variables
  changed and compare the outputs, as for a variable that names a base; it costs a compile per
  block held back and is left for its own change. Neither keying these variables (every sandbox's
  shell would key its blocks apart) nor ignoring them by name (a build that embeds `SHELL` is
  possible) is sound.

## Alternatives considered

- **Let the server's last lookup answer here say whether the org shares** (ADR 0201's first draft,
  kept 30 days). Dropped there for this decision: `open` is the server's word now, and the first
  run in a new sandbox, the case above, has no earlier answer to read.

- **Wait for the results lookup before the build session.** It would undo ADR 0174's budget, and a
  check could wait seconds on a slow first request; `open` answers as the run begins anyway.
- **A link to the API instead of the store** (`lookup` answering `get` with a URL of the backend's,
  signed by it). The client would change less, but the server would need a key of its own for its
  links, and a token-holding client would need the URL to carry it.
- **Fall back on every answer that isn't a success.** An expired link's 403 would hide behind a
  second request; the store's own errors are the download's.
