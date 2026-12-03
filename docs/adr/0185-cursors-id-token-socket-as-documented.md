# 0185. Cursor's ID token socket, as Cursor documents it and as it answered

- **Status:** proposed; built
- **Date:** 2026-12-03
- **Rules:** C-142 changed; C-140 and C-141 read
- **Supersedes:** in [0141](0141-credentials-a-sandboxs-network-adds-and-sessions.md), the
  consequence that Cursor's socket protocol was "taken from what Cursor documents, as we read it,
  and not tried against Cursor", for the socket; the server's side of it is unchanged

## Context

ADR 0141 gave a Cursor cloud agent a session for Cursor's ID token, minted over the unix socket
`CURSOR_AGENT_SOCKET` with `POST /v1/tokens/oidc`. The body hushrun sent, `{"audience": …}`, was
read from Cursor's documentation and never tried there. It is wrong: the documentation names the
field `aud`. In a Cursor cloud agent on 2026-12-03, with curl over the socket, `{"aud": …}`
answered 200 with `token` and `expires_at`, and `{"audience": …}` answered 400 with
`{"error": "invalid_json", …}`. hushrun dropped that body and said only `Cursor's socket answered
400 for an ID token`, and both of its fakes took any request, so no test could see it.

What else was seen and is documented:

- The token is an RS256 JWT, issued by `https://api.cursor.com`, valid 300 s; `expires_at` is its
  `exp`, in seconds.
- An agent may mint 30 tokens a minute, in bursts of 5, and the socket takes 8 connections at
  once. 429 (`rate_limited`) and 503 (`saturated`) carry `Retry-After`; 500, 502 and 504 may be
  asked again; 403 means this agent may not mint, and is final. Right after the agent boots the
  socket may not be there yet. Error bodies are `{"error": "<code>"}`, a fixed word, and for a
  bad request a `usage` string.
- `team_id` is a claim only when the agent has a team. The token minted for a personal account
  had none: `agent_runtime`, `aud`, `cloud_agent_id`, `environment_id`, `exp`, `iat`, `iss`,
  `jti`, `nbf`, `owner_email`, `owner_user_id`, `repo_count`, `repo_url`, `repo_urls`, `source`,
  `sub`, `turn_id`, `turn_start`. A session is had for a team an org linked (ADR 0141 item 6), so
  such a token can't buy one.
- A repository whose checks start as a dozen `hushrun run` at once in a fresh agent minted a dozen
  tokens, past the burst of 5, and made a dozen sessions, since each run found no session and
  asked.

## Decision

1. **The documented request.** `POST /v1/tokens/oidc` with `{"aud": "<backend's origin>"}`,
   `Content-Type: application/json`. The answer's `token` is the ID token (the other names hushrun
   also read are gone). The cache keeps it until the answer's `expires_at` (seconds, milliseconds
   or an RFC 3339 time), less a minute; only an answer without one falls back to the token's `exp`.
2. **The error's code.** An answer that isn't a 2xx is said with its `error` when that is one word
   of letters, digits, `_`, `-` and `.`, at most 64: `Cursor's socket answered 400 (invalid_json)
   for an ID token`. Without one, the line is as before. Nothing else of the body is shown: it may
   echo what was sent.
3. **Retries.** 429, 503, 500, 502 and 504, and a socket that isn't there or that nothing listens
   on, are asked again, twice at most, after `Retry-After` in seconds (half a second without one),
   all within the 10 s the socket already had. A wait that would end past those 10 s isn't waited:
   the last answer is said. 403 is said at once: `Cursor refused to mint an ID token (403)`.
4. **One at a time.** `<cache dir>/cursor-oidc.lock` is held from reading `cursor-oidc.json` to
   writing it, so processes that need a token at once mint one, and the others read it. A run in a
   Cursor cloud agent that finds no session takes `sessions.json`'s lock (the one its saves
   already take) before reading the file, reads it again under it, and holds it through the mint,
   the request for a session and the save: 12 runs started together make one request to the
   socket and one `POST /v0/sessions`, and 11 of them read the session the first saved. The cache
   and the sessions are written whole, through a temporary file and a rename. The order is always
   the sessions' lock, then the token's, never the other way.
5. **A token that names no team.** When the minted token's payload, read without verifying it,
   is a JSON object with no `team_id` (or an empty one), no server is asked. It is said as
   `Cursor's ID token names no team, so a personal Cursor account can't be linked: a person stores
   the string `hushrun token create --agent cursor` prints as the secret HUSHRUN_AGENT in the
   Cursor environment's settings`, by `login --session` and wherever C-142 shows why a Cursor agent
   has no session: `whoami`, doctor's `credential` line and a refusal for want of a token. A
   payload that doesn't read is sent as before, and the server judges it. A server that refuses a
   session still has its own words shown (ADR 0141). No line holds the token or any claim's
   value.
6. **What is known of Cursor's row.** The marker and the socket are documented by Cursor. The
   socket's protocol was probed with curl in a Cursor cloud agent, not yet with a hushrun that has
   this change, so C-140's row keeps `Documented` until a run of this hushrun there makes a
   session.

## Consequences

- A Cursor cloud agent in a team whose owner or admin linked it gets its session, as ADR 0141
  meant; a personal account is told, before any request, what to set instead.
- Runs that start together wait for the first to get its session: at most the socket's 10 s and
  the server's 15 s, once, instead of each paying both and spending the agent's mints.
- The fakes are strict now: 400 `invalid_json` unless the request is a POST with a JSON content
  type and a body that names `aud`, as the socket answered.
- If a team's token stops carrying `team_id`, or a server comes to take personal accounts, item 5
  is what to change.
- A server's refusal of a session isn't remembered: each run that finds none asks again, with the
  cached ID token.

## Alternatives considered

- **Keep sending `audience` too.** The socket answered `invalid_json` to it; one body, the
  documented one.
- **Let the server refuse a token with no team.** It would cost a request each run, and today the
  server can't decode such a token and answers a bare 401; the CLI can see it before asking.
- **A lock of its own for the session.** `sessions.json`'s lock already orders every save; taking
  it for the read too puts the check and the write under one lock.
- **Retry without a limit, or past the 10 s.** A run must not wait on a socket that keeps
  refusing; Cursor's limits are per minute, and a retry later than 10 s helps no run that started
  now.
