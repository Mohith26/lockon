# What was verified (Dec 17 2026, on the Mac; nothing has run on the iPhone yet)

| Check | How | Result |
|---|---|---|
| Orbit + look angles | `lockon look` vs Skyfield (same CelesTrak OMM), ISS and REASON-1, 5 epochs each | worst 1.5 arcsec, range within 33 m |
| Pass prediction speed | 170 satellites x 12 h | ~100 ms (Mac) |
| Star ID on real night-sky frames | ESA tetra3 sample images (11.4 deg FOV), prior pointing 3-25 deg off | both solved, 0.006-0.008 deg from tetra3's answer, 10-11 arcsec RMS, 0.5-28 ms |
| Star fix, phone wide camera (sim) | `skytest`: 40 random pointings, 69 deg FOV, compass error up to ±25 deg | 40/40 at mag-4 skies, 39/40 at mag-3 (city) skies, no wrong solves, ~5 ms |
| Full pass, fault scenarios (sim) | `sim all`: ISS pass at 4 fps rendered with catalog stars, noise, hot pixels, distortion | all 7 PASS (below) |
| iOS app | `xcodebuild` device + simulator | BUILD SUCCEEDED; Rust JSON decoded by the app's Swift models |

Simulator scenarios (median residual vs published orbit, during TRACK):

| Scenario | Tracked | Median residual | Cross / along | Notes |
|---|---|---|---|---|
| nominal (7 deg compass error) | 99.2% | 0.035 deg | 0.021 / 0.020 | compass error recovered as -6.9 (truth -7.0) |
| unknown camera mount | 99.2% | 0.035 | 0.021 / 0.020 | mount rotation learned from first star fix |
| bad compass 25 deg | 99.2% | 0.035 | 0.021 / 0.020 | recovered -24.7 (truth -25) |
| clock skew 0.3 s | 99.2% | 0.076 | 0.021 / **0.069** | timing error shows up only along-track |
| 60% of stars hidden by cloud | 97.5% | 0.041 | 0.024 / 0.023 | |
| every 3rd frame dropped | 99.3% | 0.036 | 0.022 / 0.021 | |
| sloppy pointing (12 deg wobble) | 98.7% | 0.032 | 0.018 / 0.019 | |

These are simulation results with an idealized camera model; real-sky numbers will come from tonight's sessions
(`lockon replay`).

Not verified: anything on the phone (CoreMotion conventions, sensor orientation/screen overlay mapping, exposure limits of
the 1920x1440 format, frame timestamp convention, real star detection through the iPhone ISP), the 5x telephoto in the
field, and REASON-1 brightness.

## Satellite finder (real-photo eval, Dec 17 2026, Mac only)

Harness: `core/src/bin/eval_sats.rs` (`eval_sats all`, shardable with `SHARD=k/N OUT=...`, merged with
`eval_sats merge f1 f2 ...`), report `eval/report_sats.py` -> `eval/REPORT_sats.md`, raw results
`eval/results_sats.json`, hand labels `eval/labels_sats.json`.

Backgrounds: real Wikimedia Commons night-sky photos with an accepted astrometry.net reference
(self-validated, see eval/ref_build.py) on which Lock-On's own star ID agrees with the reference.
7 photos qualified in the final run (pixel scale 0.0045-0.044 deg/px); 7 more accepted references were
skipped because our lost-in-space solve from a 5 deg prior did not agree (star-ID worker's area).

What changed and why (commit history on loop-sats):
- The old engine locked after 2 consecutive frames with *any* detection near the prediction. On real
  photos with no satellite present this false-locked in 333/350 null sequences (95%).
  SIL `decoy_no_satellite` (planet-bright fixed decoys on the predicted track, no satellite) with the old
  rule (`LO_NOGATE=1`): TRACK on 1390 of 1857 frames, along-track residual 1.0 deg.
- New acquisition (`finder::Acquirer`): every candidate in the 2.5 deg window is a hypothesis "the satellite
  sits at offset (a, c) from its prediction". A hypothesis locks only if detections keep reappearing at that
  offset (within tol = max(3 px, 0.05 deg) of where it started) for >= 4 frames while the prediction
  slides >= max(2 tol, 0.3 deg). Static-sky rejection: a detection that was already at the same sky
  position (within tol) in any of the last 8 frames taken >= 2 tol of prediction travel ago is a fixed
  object and cannot start or support a hypothesis. Without that rule a hypothesis hopped between unrelated
  fixed blobs (25-36% false locks in dense fields).
- Tracking window: 4 x tol (>= 0.2 deg) around prediction + smoothed offset, instead of 0.8 deg.

Results (final run, 7 backgrounds):
| test | bar | measured | n |
|-|-|-|-|
| null false locks, motion gate | <= 0.5% | 0 (0%; 95% upper bound ~0.9%) | 350 sequences (4 s, 4 and 15 fps, fresh noise + 0.02 deg attitude jitter per frame) |
| null false locks, old 2-hit rule | - | 333 (95.1%) | 350 |
| true-satellite sequences locked | >= 98% | 113/126 (89.7%) | 126 (0.3-1.5 deg/s, pred error up to 1.4 deg) |
| ... median / bright | | 40/42, 40/42 | |
| ... faint (p10 star flux) | | 33/42 | |
| time to lock | - | median 0.53 s, p90 1.0 s | 113 |
| frames tracked after lock | - | 6595/6774 (97.4%) | |
| position error while tracked | - | median 0.0187 deg | |
| frames on a wrong blob | - | 244 of ~6800 (3.6%), 185 of them faint | |
| real trail photos, finder hits (pred within 1 deg) | - | 11/12 trails 10/10; 1 low-confidence faint trail (101) 3/10 | 12 photos |

All 13 lock failures are on the two narrow-field backgrounds (101: 0.0115 deg/px dense ISS star field;
011: 4.7 deg telephoto), mostly faint + fast (long, low surface-brightness streaks). On the two
phone-like scales (0.039-0.044 deg/px) every sequence locked. Single-frame "nearest blob" injection
recovery is 18-89% (wrong pick 11-79%): a single frame cannot tell the satellite from a faint
uncatalogued star when the prediction is 1.5-3 deg off; that is why acquisition is now multi-frame.

Limits: backgrounds are static photos with synthetic noise between frames (no real frame-to-frame
seeing, rolling shutter, or hand shake beyond 0.02 deg); a camera-fixed artifact (hot pixel) held at a
constant offset by perfect hand tracking would pass the gate; trail photos are long exposures, far longer
than phone-frame streaks; the 7 backgrounds are a small sample. Nothing has run on the iPhone.
