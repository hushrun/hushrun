# 0197. A token sent with no key is a build credential too

- **Status:** proposed; built (the CLI)
- **Date:** 2026-12-05
- **Rules:** B-25 changed (a token sent with no key), C-141 read
- **Amends:** [0193](0193-build-reuse-with-a-credential-the-network-adds.md)

## Context

`HUSHRUN_AUTH=bearer` (C-141) sends `HUSHRUN_TOKEN`, a bearer agent token, with no machine key; so
is a placeholder a hosted sandbox's network replaces. Results lookups honoured it: they carry the
token and sign nothing. The build layer didn't. [ADR 0193] made the credential the network adds
(`HUSHRUN_AUTH=proxy`) an agent token's that reads only, and left `bearer` out: `build_access`
handed its token on as a person's. So reuse stayed off until `hushrun build on`, and with it on the
relay sent a `begin` no machine signed, which a backend that wants a machine refuses.

The two modes differ only in what a request carries. Deciding them in two places is how `proxy`
got fixed and `bearer` didn't.

## Decision

1. **One function decides.** `Server::keyless` says whether the server's credential is an agent
   token with no machine key here, and what its requests carry: `Keyless::Bearer(token)`, sent as
   it is, or `Keyless::Proxy`, nothing, where the network adds it. The results client's signer
   reads it (nobody signs), and `build_access` reads it for every build client: the relay, `build
   pull`'s and a bake's requests of the backend.
2. **Both are one build credential.** `BuildCredential::Keyless` replaces `BuildCredential::Proxy`:
   an agent token's (`agent: true`) that reads only (`share::Caller::Agent`'s `signs: false`), in
   B-25's table and in CI outside GitHub Actions and GitLab CI, exactly as [ADR 0193] says of
   `proxy`. Each place that matched `Proxy` now matches the pair, so a third keyless mode can't be
   missed by one of them.
3. **What the relay sends follows the mode.** `Bearer` becomes the relay's `Credential::Token`, sent
   in `Authorization` as the results requests send it; `Proxy` stays `Credential::Proxy`, which
   sends none.

## Consequences

- With `HUSHRUN_AUTH=bearer`, `hushrun run NAME -- COMMAND` in a sandbox follows the org's sharing
  with no `hushrun build on`, reuses what the shared store and a pulled baked store hold, and sends
  no `begin`, hint or manifest. `hushrun build status` says it uploads nothing.
- It rests on the backend's half of [ADR 0193]: a bearer agent token reads its repository's
  trusted scope. Its reads already arrive as the token itself, so nothing else changes there.
- A session token (C-142) is also sent with no key, and stays a person's row: it is a person's
  credential, not an agent's.

[ADR 0193]: 0193-build-reuse-with-a-credential-the-network-adds.md
