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

## Design choices

- **Rust core with a thin SwiftUI app.** All the math lives in one library with a C interface. The Mac test tools and the phone run the same code.
- **Pointing comes from the stars.** Phone compasses are off by several degrees. A star fix is accurate to arcseconds, so the app waits for one before it tries to lock.
- **Custom star matcher.** The compass gives a rough starting guess, which keeps the search small (about 5 ms per fix). ESA's tetra3 solver is kept separate and used to check the results.
- **Camera mounting is learned.** The first star fix works out how the camera sits inside the phone, so the app doesn't depend on a hard-coded sensor orientation.
- **Locks require motion.** In one frame, a star near the predicted spot looks the same as the satellite. The app locks only when a dot moves with the orbit for 4+ frames. That cut false locks on real sky photos from 96.6% to 0.26%.
- **1x lens by default.** At 5x the frame has too few stars to identify reliably.
- **Features that tested worse ship turned off.** That includes a faint-streak filter (more false locks) and a stuck-pixel guard (slowed real locks to 9.5 s).
- **Fast pass search.** A coarse horizon check every 120 s, all CPU cores and skipping daylight find every visible pass for 12,891 satellites in about 0.3 s on a Mac.

## Build stages

1. **Feasibility check.** Ran tetra3 in Python on real night-sky images to confirm star ID works at phone field of view.
2. **Rust core.** Orbit prediction (SGP4), sky geometry, star catalog, star detection, star ID and the lock engine, exposed through a C interface.
3. **Simulator.** Rendered synthetic skies with a satellite pass and ran the engine through 7 fault scenarios: bad compass, unknown mounting, clouds, clock error, dropped frames and sloppy aiming.
4. **iPhone app.** SwiftUI app handling the camera, motion sensors and location, with the Rust core linked in.
5. **More satellites.** Grew the catalog to 12,891 satellites in 24 groups and sped up pass search.
6. **Test harnesses.** Built one test suite per part, each checked against an outside tool:
   - Orbits vs Skyfield across 558 satellites at 3 sites
   - Star ID on real Wikimedia sky photos, with references from astrometry.net
   - Satellite finder by inserting fake satellites into real photos, plus runs with no satellite
7. **Improve loops.** Three loops (orbit, stars, satellites) ran in parallel. Each round: test, fix the worst failure, rerun everything, commit with before/after numbers. Tuning used even-numbered photos and scoring used odd ones.
8. **Field test and demo.** Tested star lock live on an iPhone 16 Pro and rendered a simulated pass through the real engine for the demo video.

**Results:** orbit error p99 0.036″ with 0 missed passes; star ID 108/117 correct and 0 wrong; 36/36 satellite locks at phone resolution. Bugs the tests caught include a wrong gravity model in the orbit library (12-111 m off) and lens distortion that tracking never corrected. Full numbers are in `docs/TESTING.md`.

**Status:** star lock and compass correction work live. A sustained lock on a real satellite isn't verified yet.
