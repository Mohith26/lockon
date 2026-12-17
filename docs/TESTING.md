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
