# 0193. Build reuse with a credential the network adds

- **Status:** proposed; built (the CLI); the backend's half is a separate change
- **Date:** 2026-12-05
- **Rules:** B-25 changed (a credential the network adds), C-141 read
- **Amends:** [0141](0141-credentials-a-sandboxs-network-adds-and-sessions.md), for build blocks;
  [0078](0078-sharing-build-blocks-through-a-backend.md)

## Context

ADR 0141 let a sandbox hold no secret: with `HUSHRUN_AUTH=proxy` its requests to the backend carry
no token, and the platform's network adds the agent token (one made with `hushrun token create
--bearer`, which has no machine key) to every request for the backend's host. Claude Code on the
web works this way. Results worked: lookups answer, and checks that passed elsewhere skip.

The build layer ignored that credential. `Backend::build_access` answered only for a token held in
the process, so with `HUSHRUN_AUTH=proxy` a run had no access to the shared store at all:

- `B-25`'s one function saw a person who isn't signed in, not an agent in a sandbox. Reuse stayed
  off until someone ran `hushrun build on` (`sharing off: build reuse is off on this machine`),
  where a sandbox with `HUSHRUN_AGENT` follows the org's setting by itself.
- With `hushrun build on`, sharing was still off (`no backend is signed in to`): nothing was looked
  up or downloaded.
- A baked store pulled into the sandbox (B-63, B-64) was ignored as unverified. Its blocks are
  reused only as the backend vouches for them, and that lookup is the relay's, which never started.
  So the pull was wasted, and the build layer only added its own cost to each compile.

What a sandbox with `HUSHRUN_AGENT` has that a proxy sandbox lacks:

- **Not a key to open blocks.** A pack is sealed with its own block's key (B-28): whoever can
  compute the key from the same sources, flags and compiler can open it, and nobody else, the
  backend included. `HUSHRUN_AGENT` carries no key for that, so nothing is missing here.
- **The agent's machine key**, which `HUSHRUN_AGENT` carries. The backend stores a block only from
  a `begin` signed by a machine of the caller (build-v0 §4, `Hushrun-Signature`), and records that
  machine as the writer. A proxy sandbox holds no machine key, and must not register one: an
  agent's machine is made with its token, never registered from a sandbox (ADR 0046).
- **Reads, on the backend's side.** The backend gives a bearer agent token no machine signer, and
  its scopes function read "no signer" as "nobody this server knows": a bearer agent token read
  nothing, not even its repository's trusted scope. So even with the CLI fixed, every lookup found
  nothing and no baked block was vouched for.

## Decision

1. **The credential the network adds is a build credential.** `BuildCredential::Proxy`: with
   `HUSHRUN_AUTH=proxy` and no token held, `build_access` answers it, as an agent token's
   (`agent: true`). Outside CI the run is an agent token's in B-25's table; on a machine where no
   person is signed in to that backend it is a sandbox, and reuse follows the org without `hushrun
   build on`, as with `HUSHRUN_AGENT`. In CI outside GitHub Actions and GitLab CI it takes the agent
   token's row (reading only, `Hushrun-Ci` on every request); in GitHub Actions without an ID token
   it shares nothing, as any token there (B-31).
2. **Its requests carry no `Authorization`.** The relay's credential, `Credential::Proxy`, sends
   none, so the network adds it; it has no token to give anything else (`bearer` answers why, so a
   bake from the backend's registry says it has no credential rather than sending an empty one).
   Its fingerprint, which tells credentials apart in markers, is of the org's URL, never a secret.
3. **It reads and uploads nothing.** `share::Caller::Agent` gains `signs`: whether the agent's
   machine key is here. `what_a_run_does` gives a run without one the same local mode and sharing
   as an agent with its key, and `uploads: false`, as it does an agent token in CI. The relay then
   sends no `begin`, hint or manifest, so a machine-signing token added by the network can't stop
   the run's reads with a 401 `machine_required` halfway through. `hushrun build status` says so:
   sharing as the org's mode decides, uploading nothing from here.
4. **Vouching follows.** With a relay, the run's start-of-run lookup asks the backend about the
   baked store's blocks through the network's credential, as for any agent token, and the blocks
   the backend vouches for are reused unasked (B-63). No new client code: the lookup was there,
   only the credential wasn't.
5. **The backend reads for a bearer agent token** (the private repository's change, its contract
   build-v0 §2): a bearer agent token gets `Scopes::reads_only` of the repository its run names,
   `protected/<id>`, exactly what an agent token without the write setting reads, whatever its
   write setting. It writes nothing: no machine of its signs a `begin`, so nothing could record who
   wrote.

## Why this is safe

- **No new reach.** The network's credential is an agent token of the org. A bearer token already
  records results in the org; reading the trusted scope of the repository its run names is what
  every agent token reads, keyed or not. The trusted scope holds only what the repository's trusted
  CI built (build-v0 §2), and a token scoped to one repository names that one whatever the request
  says.
- **No new writer.** Writing still needs a machine key the backend registered with the token. A
  sandbox's code can use the network's credential as the CLI does (that is true of every request
  through such a network), and gets reads of trusted blocks, never a write. A write by an
  unattributed caller would let anything that runs in the sandbox put blocks where others reuse
  them unasked; that is what the signature prevents, and this keeps it.
- **No secret in the sandbox, as before.** Nothing here stores, logs or sends a token: the CLI never
  holds one.
- **Vouching stays the backend's.** A baked store's blocks are reused only as the backend says it
  holds them in the trusted scope, as before. The image's claim of trust still decides nothing.

## Consequences

- In Claude Code on the web, with `HUSHRUN_AUTH=proxy`, `hushrun run NAME -- COMMAND` reuses what
  CI uploaded and what a pulled baked store holds, once the backend's half is deployed. Before it is,
  the CLI's change alone starts a relay whose lookups find nothing: no reuse, as today, plus the
  relay's requests.
- A proxy sandbox never uploads. What it compiles stays in its own store for the session, as an
  agent token's in CI. Sharing what such sandboxes build would need the backend to accept an
  unsigned writer, which this ADR rejects.
- `HUSHRUN_AUTH=bearer` (`HUSHRUN_TOKEN` sent with no key) is the same kind of credential and still
  maps to a person's row (reuse off until `build on`, and uploads that a machine-signing token gets
  refused). Treating it as `Proxy` is a small follow-up, left out to keep this change to the proxy.
- The registry pull of a baked store (`hushrun build pull`) still takes `HUSHRUN_REGISTRY_TOKEN`; it
  never sent the network's credential, and this changes nothing there.
- A network that adds a person's token instead of an agent token is taken for an agent's sandbox:
  it reads that person's blocks and the trusted scope, and writes none.
