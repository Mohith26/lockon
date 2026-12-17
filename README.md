# Lock-On

Turn an iPhone into a satellite tracking station. The phone does what an optical terminal has to do:

1. **Acquire (coarse):** predict where the satellite is (SGP4 on live CelesTrak orbits) and guide you there with CoreMotion.
2. **Star tracker:** plate-solve each camera frame against an 8,818-star Hipparcos catalog to get the camera's true attitude.
   The first fix also learns the compass error and the phone's camera-mounting rotation.
3. **Fine lock:** find the satellite among the non-star detections near its predicted pixel, then measure where it actually
   was against where the published orbit says it should be, split into cross-track and along-track.

```
core/   Rust: orbit + astro + star ID + detection + lock engine, C ABI (core/include/lockon.h), CLI (src/bin/lockon.rs)
ios/    SwiftUI app (iPhone 16 Pro), links core as a static library
data/   catalog.bin (stars), gp.json (orbit snapshot), testimg/ (real night-sky frames for regression)
docs/   API.md (ABI + JSON contract), IOS.md (install + field test), TESTING.md (what was verified)
startest/  Day-0 Python check with ESA tetra3
```

## Quick start
- Phone: see `docs/IOS.md` (one-time Xcode fix, then sign with your free Apple ID and Run).
- Core CLI (Mac):
  ```
  cd core
  cargo +nightly-2026-07-05 build --release
  ./target/release/lockon passes 35.99 -78.90 12          # visible passes tonight
  ./target/release/lockon sim all                         # software-in-the-loop fault scenarios
  ./target/release/lockon skytest 3.5 40 69 25            # star-fix Monte Carlo (mag-3.5 sky, ±25° compass)
  ./target/release/lockon replay <session dir from phone> # re-run a recorded pass
  ```
