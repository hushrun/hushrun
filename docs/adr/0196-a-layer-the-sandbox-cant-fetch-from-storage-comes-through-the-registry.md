# 0196. A layer the sandbox can't fetch from storage comes through the registry

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** B-240 changed (`hushrun build pull`), K-15 (relies on: B-240's rules and code)
- **Relies on:** [0195](0195-a-large-layer-comes-down-in-ranges-at-once.md)

## Context

hushrun's registry is about to answer a blob's GET for a large layer with a `307` whose
`Location` is a presigned URL of its object store, valid five minutes, on another host
(`<account>.r2.cloudflarestorage.com`). Where that host is reachable, the layer comes straight
from storage, faster than the registry streams it, ranges included ([ADR 0195]).

Some coding agents' sandboxes reach only hosts on an allowlist: hushrun's registry is on it, its
object store isn't. There, following the redirect fails to connect, and `hushrun build pull` and
`hushrun packages pull` would fail outright where they worked before. The registry honors an
opt-out: a blob GET with `Hushrun-Layer-Stream: 1` is never redirected and gets the streamed
answer it gave before, ranges included.

Until now the client followed redirects inside `oci-client`'s HTTP client. That client drops the
`Authorization` header when a redirect leaves the host and keeps `Range`, but a failure to connect
to the redirect's host comes back as an error about the registry's URL: the client can't tell "the
registry is down" from "storage is out of reach".

## Decision

1. **Blob downloads follow their redirects themselves.** `hushrun build pull` and `hushrun
   packages pull` (a layer whole, a range of it, the config) ask the registry with redirects off,
   and follow each `3xx` `Location` one hop at a time, ten at most: to the registry's own origin
   (scheme, host and port) with its credential, to any other host without it. Each hop carries
   the same `Range`. Authentication is the registry's challenge answered as hushrun's other
   requests answer it, remembered per host and scope, so a later request sends it at once.
2. **Storage out of reach: the registry sends the layer.** When connecting to a redirect's host
   fails (its name doesn't resolve, nothing answers on its port, TLS fails), that request is asked
   of the registry again with `Hushrun-Layer-Stream: 1`. A layer coming as ranges asks each of
   them so; the bytes already written stay where they are, and the whole file is checked against
   the digest as before.
3. **Remembered for the rest of the process.** The registry is recorded as one whose redirects
   lead out of reach, once, and every later blob of that registry is asked with the header right
   away: no layer after the first pays for a connection that can't be made.
4. **Said once.** The request that records it prints one line on stderr, naming the host and the
   registry: `hushrun: can't reach <host>, where <registry> sends downloads: pulling through
   <registry> instead (allow <host> for a faster pull)`, so a person can allow the host for speed.
   It prints with `-q` too: it says why the pull is slower and how to fix it.
5. **Nothing else falls back.** The registry's own failure (refused, an error status, out of
   reach), an answer from storage that isn't a success (an expired URL's 403, a 404), a body that
   breaks off, and a digest mismatch are the errors they were, with [ADR 0195]'s retries: none
   asks for the stream or records anything.
6. **What it says doesn't change.** `hushrun.build-pull/v1` and `hushrun.packages-pull/v1` are
   unchanged; `downloaded_bytes` counts each layer once whichever way it came.

## Consequences

- Where storage is reachable, a large layer comes from it, as ranges at once, and the registry
  answers only redirects. In an allowlisted sandbox the first layer costs one failed connection
  per range, and the pull goes on as fast as the registry streams. Allowing the storage host makes
  it fast.
- A sandbox whose egress proxy answers a host it refuses with an HTTP error after accepting the
  connection, rather than refusing it, isn't seen as out of reach: storage's error is the pull's.
- A registry that ignores the header and redirects all the same fails the layer with the
  connection error, naming the host that couldn't be reached.
- Every other blob a registry client of hushrun's reads (a bake's earlier image, a config, a
  label) comes the same way. A copy from one registry to another (`hushrun artifact`) still goes
  through `oci-client`, which follows redirects itself: it runs where CI reaches both registries,
  not in a sandbox.
- A registry that challenges with Basic now gets the credential at once on later requests of
  hushrun's own, instead of an unauthenticated request answered 401 first.
