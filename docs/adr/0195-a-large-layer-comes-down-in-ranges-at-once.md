# 0195. A large layer comes down in ranges at once

- **Status:** proposed; built
- **Date:** 2026-12-05
- **Rules:** B-240 changed (`hushrun build pull`), K-15 (relies on: B-240's rules and code)
- **Relies on:** [0143](0143-a-baked-store-pulled-into-a-fixed-sandbox.md),
  [0191](0191-a-pull-downloads-only-the-layers-it-lacks.md)

## Context

A sandbox's session start runs `hushrun build pull`. A baked store of 132 MB (one layer of
137 MB and a small one) took 42 to 52 seconds to pull in every cloud sandbox measured and on a
Mac, about 3 MB/s, which on some clouds costs more than the store saves.

Measured on the Mac against hushrun's registry, the store's layer, through the token flow:

| How the layer was asked for | Time | Rate |
| --- | --- | --- |
| One GET, as `build pull` asks (0.25.0's whole pull: 46 to 52 s) | 40 to 46 s | 3.0 to 3.4 MB/s |
| 2 ranges at once | 23.5 s | 5.8 MB/s |
| 4 ranges at once | 14.5 s | 9.5 MB/s |
| 8 ranges at once | 13.4 s | 10.2 MB/s |
| The Mac's own link (a public object store, 4 ranges at once) | | 11 MB/s |

The client isn't where the time goes: the pull spent 1.3 s of CPU in all, unpacking and checking
included. One GET's bytes came in bursts, with 265 pauses of 30 ms and more, 25 s in all: hushrun's
registry builds a layer as it is read, from one object of its store per pack (328 here, half of
them under 4 KB), asked one after the other, so a single stream is bound by the store's answer
time, not by any link. Two ranges went twice as fast, and four reached the Mac's own link; a
sandbox in a data center has more link than that, so there a pull is bound by how many streams
read at once.

The registry answers byte ranges (`Accept-Ranges: bytes`, 206), as the distribution spec lets any
registry, and so do the object stores other registries redirect a blob's GET to.

## Decision

1. **A large layer is asked as ranges at once.** A layer whose manifest says it is at least
   32 MiB is asked as up to 8 ranges of at least 16 MiB each, all at once (streams of one
   connection over HTTP/2, a connection each over HTTP/1.1). Each range is written at its place in the layer's file as it arrives
   (positioned writes), so no layer is held in memory, as before.
2. **A range that breaks off goes on.** A range whose answer ends early or fails on the network is
   asked again from the byte it reached, three times at most.
3. **The digest decides, as before.** The file is checked whole against the layer's digest once
   every range is in. The manifest's size is trusted for nothing but how to cut the ranges.
4. **When ranges don't give the layer, one GET does.** A registry that answers a range with the
   whole blob (200), a range that keeps breaking off or is refused, or ranges whose bytes aren't
   the digest's: the layer is downloaded again in one request, as before this ADR, and that
   download's verdict is the pull's. Nothing a range wrote is kept.
5. **A smaller layer comes in one request**, as before: under 32 MiB a second request costs more
   than it saves.
6. **What it says doesn't change.** `downloaded_bytes` still counts the layer's bytes once, and
   `hushrun.build-pull/v1` and `hushrun.packages-pull/v1` are unchanged. `hushrun packages pull`
   goes through the same code and gains the same.

## Consequences

- On the Mac the store's pull is bound by its link (about 14 s instead of 46 to 52 s, measured
  with the same requests the client now makes). In a sandbox with more link, by the registry's
  reads: eight streams read eight parts of the layer at once.
- The registry gets up to 8 requests for a large layer instead of one, each authorized and
  located on its own: hushrun's registry checks the layer's blocks for each (one query). Its
  per-credential rate limit counts each.
- A registry that ignores `Range` costs one wasted round of requests, answered 200 and dropped
  unread, before the single GET.
- The server can make each stream faster on its own by reading a layer's objects ahead, which
  helps every client, 0.25.0 and docker included; that is the hosted service's change, not this
  one's. Layers of one image still come one after the other: a small layer costs one more round
  trip, not worth the reordering it would need.
- A range redirected to object storage keeps its `Range` there; where a sandbox can't reach the
  storage host, the ranges are asked of the registry again, streamed:
  [ADR 0196](0196-a-layer-the-sandbox-cant-fetch-from-storage-comes-through-the-registry.md).
