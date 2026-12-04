# 0191. A pull downloads only the layers it lacks

- **Status:** proposed; built
- **Date:** 2026-12-04
- **Rules:** B-240 changed (`hushrun build pull`), K-15 (relies on: B-240's rules and code)
- **Relies on:** [0143](0143-a-baked-store-pulled-into-a-fixed-sandbox.md),
  [0163](0163-a-package-store-pulled-into-a-sandbox.md)

## Context

A sandbox's session start runs `hushrun build pull` and `hushrun packages pull`. When the tag
names a newer store than the one on disk, each downloaded every layer of the new image and
unpacked them into a new folder, even when most of the store was already on disk. A baked store's
image is layered so that it needn't be (B-65): its dependencies' blocks are a layer of their own,
whose digest stays the same while the dependencies do, and a bake carries the previous image's
layers it can. The registry serves each layer by its digest. Only the client threw that away.

## Decision

1. **A record of what a folder came from.** After a pull swaps a store into its folder, it writes
   `<cache dir>/pulled/<the SHA-256 of the folder's absolute path>.json` (`hushrun.pulled/v1`):
   the folder, and each layer of the image by digest with the files and links it unpacked there.
   Written whole, through a temporary file and a rename. It sits in hushrun's cache, not beside the
   folder: nothing is left beside a store but the store.
2. **A layer on disk isn't downloaded.** The next pull into that folder walks the new image's
   layers in order. A layer whose digest the record names, and whose files are all in the folder,
   is linked from the folder into the new one (a hard link; a copy where a link can't be made; a
   symbolic link made again). Any other layer is downloaded and unpacked as before. A file
   unpacked over a linked one is removed first and written anew, never written through the link,
   so the store being replaced is never changed.
3. **The bytes are still checked.** The record is trusted for nothing but which files to link:
   the new folder goes through the same check as a download (every name and byte against
   `baked.json` or `packages.json`, and the signature where `hushrun.yaml` names signers). A
   folder made from layers on disk that fails it is pulled again whole, every layer downloaded,
   before anything is said to fail.
4. **What it says.** `layers_on_disk` in `hushrun.build-pull/v1` and `hushrun.packages-pull/v1`;
   `downloaded_bytes` counts only what was downloaded.
5. **No server change.** Layers are the registry's content-addressed blobs; the client asks for
   the ones it lacks by digest, which any OCI registry serves.

## Consequences

- A new store whose dependencies didn't change downloads its workspace layer alone.
- The links share inodes with the store they replace until that one is removed by the swap, which
  is a rename on the same file system; a copy is made where links can't be.
- A store whose layering changes every bake (a single layer) gains nothing, and costs nothing.
- Granularity is the layer. Finer reuse (a pack at a time, by its address) would need the client
  to fetch a layer's byte ranges or the server to serve packs alone; not done.
