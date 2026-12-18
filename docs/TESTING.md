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

## Current main: combined results after two test-and-improve rounds (Dec 17 2026, Mac only)

Real-photo corpus: 121 Wikimedia Commons sky photos (pinned list `eval/commons_candidates.json`, fetched by `eval/fetch_corpus.py`).
Truth comes from astrometry.net with SIP distortion, hinted by tetra3, and is accepted only if >= 8 catalog stars land within 3 px of
independently extracted centroids (median <= 2 px). 19 photos pass that bar today; most rejects are twilight/landscape shots with too few
stars or solves that timed out. Composites and annotated images are excluded from scoring.

| Component | Test | Result on merged main |
|---|---|---|
| Orbit look angles | 558 sats x 3 sites vs Skyfield | p99 0.036 arcsec, range p99 0.42 m |
| Pass events | 7,412 passes vs Skyfield find_events | 0 missed (max el >= 10 deg), rise/set p99 0.34 s |
| Star ID from compass-grade prior | 13 single-camera photos, 9 trials each | 108/117 correct, 0 wrong (all 9 misses are photo 118, 14 mostly faint stars) |
| Bright-star detection | held-out photos, mag < 3.5 | 98% |
| Whole-field fit | median of per-photo median residuals | 1.0-1.2 px; p90 up to 6 px on wide lenses (one-term radial model) |
| Satellite lock, phone pixel scale (0.03-0.06 deg/px) | 36 sequences at 4/8/15 fps on real backgrounds | 36/36 locked, time to lock median 0.62-0.75 s |
| Satellite lock, all scales | 78 sequences | 70/78 (89.7%); misses are faint satellites on narrow-field photos |
| False lock, no satellite | 1,560 null sequences (random, near star, near unmatched blob) | 4 (0.26%, 95% upper bound 0.64%); old 2-frame rule: 96.6% |
| SIL scenarios | `lockon sim all` (12) | pixel-motion hold disabled for the phone build (it delayed real locks to 9.5 s and still false-locked after 206 s). With it off: steady_tracking 98.5% tracked, lock 4.9 s; hot_spot_handheld never locks; hot_spot_steady (camera-fixed spot under perfect tracking) is a known residual risk |

Streak matched filter: tested on and off on the same 1,560 null / 78 true sequences. On: false locks 1.15%, locks 93.6%. Off: 0.26%, 89.7%.
At phone pixel scale both locked 36/36, so it ships OFF (`Config.streak_filter = false`).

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
## Orbit and passes (independent reference: Skyfield 1.55 + JPL DE421)

Run: `cd core && cargo +nightly-2026-07-05 run --release --bin eval_orbit && cd ../eval/orbit && python compare.py`
(`eval_orbit` dumps Lock-On's outputs; `compare.py` recomputes everything with Skyfield's own SGP4, TEME->ITRS,
`find_events`, `is_sunlit` and DE421 Sun, then writes `eval/orbit/results.json`.)

Sample: 558 satellites stratified over all 24 CelesTrak groups (200 Starlink, up to 30 per other group, plus ISS 25544,
Tianhe 48274, HST 20580, Reason-1 100903 and every object with e > 0.05); 3 sites (Durham NC, Sydney, Tromso 69.65 N);
look angles at random times within +/-3 days of each element epoch; passes over 24 h from 2026-12-18 00:00 UTC.

| Component | Bar | Measured (Dec 17 2026) | |
|---|---|---|---|
| Look angle | p99 < 5" | p99 0.036", max 0.14" (6,696 looks) | pass |
| Range | < 100 m | p99 0.42 m, max 0.54 m | pass |
| Pass search, max el >= 10 deg | no misses | 0 missed / 7,412 (all-passes path), 0 / 4,478 (dark-window path), 0 extra | pass |
| Pass search, any pass | info | 2 missed / 10,610, both 0.0 deg grazers lasting 7-11 s | n/a |
| Rise / set time | < 2 s | p99 0.34 s / 0.34 s, max 0.58 s | pass |
| Culmination time | < 1 s | p99 0.12 s, max 0.26 s | pass |
| Max elevation | < 0.05 deg | p99 0.0007 deg, max 0.034 deg | pass |
| Sunlit flag | agree outside +/-5 s of transitions | 0 / 6,677 disagree (19 excluded near transitions) | pass |
| Visible flag (sunlit, sun < -6, el >= 10) | same | 0 / 7,412 disagree; 3 boundary cases with < 5 s windows | pass |
| Sun direction | < 0.01 deg | max 0.0085 deg (40 dates, +/-400 d) | pass |
| Sun elevation (at observer) | info | max 0.0055 deg vs DE421 apparent | |
| GMST (UT1) | info | max 0.92" | |
| Star apparent alt/az (no refraction) | < 10" above 10 deg | p99 0.98", max 1.12" (312 star/site/time samples) | pass |
| Refraction delta vs Skyfield (10 C, 1010 mbar) | info | p99 3.8" (different formulas) | |
| Robustness | no panic, clean error | stale (-400 d .. +10 y) and decaying elements, empty/invalid/garbage JSON: no panics, errors returned | pass |
| Full-catalog pass search, 12,891 sats, 12 h | < 2 s (Mac) | visible-only 73-246 ms, all passes 221-274 ms (3 sites) | pass |

These are Mac (M-series) timings. iPhone timings have not been measured.

Bugs found and fixed by this suite:
1. **Wrong SGP4 gravity model**: `sgp4::Constants::from_elements` uses WGS84, but NORAD element sets are fit with WGS72.
   Positions were 12-111 m off; look-angle p99 8.8" (max 31-43") at short range. Now WGS72: p99 0.036".
2. **Culmination not refined**: the max-elevation scan used a 5 s step with no refinement. Culmination time was up to 2.6 s
   off and max elevation up to 2.5 deg off on overhead passes. Now golden-section to 0.02 s.
3. **UT1 ignored**: Earth rotation used UTC; added DUT1 (default +0.089 s, Dec 2026, settable via `astro::set_dut1`).
4. **Star frame**: mean-of-date + GMST with no nutation or aberration was 28" from apparent. Added IAU-1980 nutation
   (4 terms), GAST and annual aberration (`astro::r_ecef_j2000`, `astro::star_enu`, used by `Catalog::enu_vectors`).
5. **Short visibility windows skipped**: the 10 s visibility sampler missed windows of 1-14 s (23 / 7,412 passes). It now
   rescans at 1 s wherever a condition flips between samples.

Not covered: brightness. The category magnitudes are rough guesses and were not checked against observed magnitudes.

## Star pipeline on real photos

Harness: `core/src/bin/lockon-eval.rs` (run `LOCKON_EVAL=~/lockon/eval ./target/release/lockon-eval`, optional `LOCKON_VARIANT=half|noise|gamma|crop43`), report `eval/report_stars.py` -> `eval/REPORT_stars.md` + `eval/overlays/NNN.jpg`.

- Corpus: Wikimedia Commons night-sky photos (CC/PD), 1600 px. Reference per photo from astrometry.net (4100 index, SIP-3) on centroids from tetra3's extractor; accepted only if >= 8 catalog stars land within 3 px of extracted centroids with median <= 2 px; tetra3 wide-DB solve as cross-check. Photos whose reference cannot be represented by one pinhole+radial camera (mosaics, insets) are excluded and listed.
- Intrinsics: each photo's camera (focal, principal point, k1) is calibrated from its reference star list, standing in for the phone's known intrinsics; every solve trial perturbs the focal length by up to +/-2%.
- Split: even ids = DEV (tuning), odd ids = HELD-OUT (report only).
- Verdicts: correct (IDs agree with the reference, boresight within 3 px), imprecise (IDs agree, boresight off), WRONG (any ID contradicted by the reference or > 1 deg off), unsolved.

Measured (11 single-camera photos as of this commit; small corpus, see REPORT_stars.md for per-image rows):

| component | bar | DEV (2 imgs) | HELD-OUT (9 imgs) |
|---|---|---|---|
| LIS, compass prior 5/15/25 deg, +/-2% focal | >= 95% correct, 0 wrong | 18/18, 0 wrong | 72/81 (89%), 0 wrong |
| LIS, wrong FOV assumed (70 deg) | report | 0/4 solved, 0 wrong | 0/16 solved, 0 wrong |
| detection recall mag < 3.5 | >= 90% | 13/14 | 52/66 (79%) |
| detection recall mag 3.5-5 | >= 75% | 34/35 | 119/133 (89%) |
| field residual (median of per-image medians) | <= 1.5 px | 1.43 px | 1.21 px |
| field residual p90 (median over images) | <= 3 px | 6.0 px | 3.1 px |
| tracking re-solve from 0.5 deg | >= 99%, < 10 ms | 10/10, max 4.5 ms | 30/40, max 3.2 ms |
| detect time 1600 px (Mac) | < 30 ms | 5 ms | 5-9 ms |

Degraded variants (HELD-OUT LIS correct / WRONG): half-resolution 72/81 / 0, +4 DN noise 81/81 / 0, gamma 1.8 79/81 / 0, centred 4:3 crop 61/81 / 0.

## Lens-distortion fix (Dec 17 2026, found while building the demo video)

Tracking solves never fitted radial distortion (k1), and the engine only updated its k1 estimate from lost-in-space
solves, which match only central stars. With the simulated iPhone lens (k1 = -0.03) k1 stuck at -0.009 and the star
fit RMS was ~450 arcsec. Tracking now fits k1 and feeds it back (weight 0.15 when >= 15 stars match).
- Demo sim (true k1 -0.03): star-fit RMS 452" -> 33", fitted k1 -0.009 -> -0.030, cross-track 0.010 deg -> 0.001 deg.
- `lockon sim all`: nominal median residual 0.0349 deg -> 0.0019 deg (98.9% tracked); 11/12 pass. hot_spot_steady_no_sat
  still fails (known residual risk, unchanged).
- Real photos (lockon-eval): unchanged, 108/117 correct, 0 wrong. skytest 49/50, no wrong solves.
- Real-phone effect unverified: iOS may already correct lens distortion in video frames.

Demo video: `core/src/bin/lockon-demo.rs` (synthetic sky + real engine) and `demo/compose.py` (app-styled overlay).
