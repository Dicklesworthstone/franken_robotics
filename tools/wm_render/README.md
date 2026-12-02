# Offline capture of labelled synthetic clip pairs

The Node capture driver accepts a preplanned base clip and up to 16 variants. Each clip archive contains a PNG per frame, the original frame poses and labels in `clip.json`, and the frame hashes, timestamps and Three.js identity in `manifest.json`. The driver renders the entire base again in a fresh Chromium process and verifies the encoded PNG bytes. `capture.json` lists the archives and records which frame indices changed in each pair.

Use a local Three.js r186 build directory (the `build/` directory of `three@0.186.0` works), a compatible Chromium executable with SwiftShader installed, and Playwright on Node's module search path. `RENDERSET_PLAYWRIGHT` can point at the absolute path to Playwright's `index.mjs`. Supply the expected SHA-256 of the Chromium executable from your independently verified installation.

```sh
node tools/wm_render/capture.mjs \
  --plan fixtures/wm/renderset/hazard.pairs.json \
  --three "$THREE_R186_DIR" --binary "$RENDERSET_CHROMIUM" \
  --sha256 "$CHROMIUM_SHA256" --out /tmp/hazard-pairs
tar -xOf /tmp/hazard-pairs/base.tar clip.json
```

The output directory must be new. Open `capture.json` after publication. The archive members listed there are complete. Reusing an existing output name fails.

- **Physics.** `hazard.pairs.json` supplies two preplanned straight constant-speed crossings. At 15 m/s the ego passes the actor's initial crossing location at 30 m in the base clip and at 15 m in the variant. Per-frame `ttc_s` is time until the ego and actor reference points coincide, zero at coincidence, and null afterward. The driver checks the intersection, time alignment, per-frame speed, constant velocity, actor identity, identical ego labels, and the single changed frozen `ttc` factor. These are kinematic labels; vehicle extents and contact dynamics are outside this fixture.
- **Nuisance.** `crossing.pairs.json` changes fog density and actor colour in separate variants. A nuisance intervention copies all frames and changes one appearance field. `surface_look` and `sun_elevation_deg` are also supported.
- **Reproducibility.** The diagnostic driver verifies the user-supplied executable hash at launch, uses SwiftShader, and puts each page in an offline browser context. The record covers PNG repeatability of the sampled base on one host. Project browser admission, host-level network isolation, the FrankenThreeD route, degradation, dataset import and cross-platform reproducibility are still outstanding.

To run the browser tests, export `THREE_R186_DIR` and `RENDERSET_CHROMIUM`, then run `node --test tools/wm_render/tests/*.test.mjs` in the repository root.
