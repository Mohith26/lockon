# Satellite finder: results on real sky photos

Backgrounds: 7 real photos with an accepted astrometry.net reference and an agreeing Lock-On star solution.

## Injection-recovery, single frame (nearest-candidate finder)

| level | streak px | pred err <= deg | n | recovered | wrong pick | detected, not picked | not detected |
|-|-|-|-|-|-|-|-|
| bright_p90 | 0 | 1.5 | 28 | 64% | 36% | 0 | 0 |
| bright_p90 | 0 | 3.0 | 25 | 52% | 44% | 1 | 0 |
| bright_p90 | 8 | 1.5 | 28 | 75% | 25% | 0 | 0 |
| bright_p90 | 8 | 3.0 | 24 | 42% | 58% | 0 | 0 |
| bright_p90 | 20 | 1.5 | 28 | 89% | 11% | 0 | 0 |
| bright_p90 | 20 | 3.0 | 24 | 79% | 21% | 0 | 0 |
| bright_p90 | 40 | 1.5 | 28 | 86% | 14% | 0 | 0 |
| bright_p90 | 40 | 3.0 | 26 | 69% | 31% | 0 | 0 |
| faint_p10 | 0 | 1.5 | 28 | 43% | 57% | 0 | 0 |
| faint_p10 | 0 | 3.0 | 21 | 43% | 57% | 0 | 0 |
| faint_p10 | 8 | 1.5 | 28 | 57% | 43% | 0 | 0 |
| faint_p10 | 8 | 3.0 | 27 | 44% | 56% | 0 | 0 |
| faint_p10 | 20 | 1.5 | 28 | 54% | 46% | 0 | 0 |
| faint_p10 | 20 | 3.0 | 24 | 17% | 79% | 0 | 1 |
| faint_p10 | 40 | 1.5 | 28 | 18% | 75% | 0 | 2 |
| faint_p10 | 40 | 3.0 | 23 | 17% | 74% | 0 | 2 |
| median | 0 | 1.5 | 28 | 79% | 21% | 0 | 0 |
| median | 0 | 3.0 | 13 | 46% | 54% | 0 | 0 |
| median | 8 | 1.5 | 28 | 64% | 36% | 0 | 0 |
| median | 8 | 3.0 | 22 | 41% | 59% | 0 | 0 |
| median | 20 | 1.5 | 28 | 61% | 39% | 0 | 0 |
| median | 20 | 3.0 | 22 | 50% | 45% | 0 | 1 |
| median | 40 | 1.5 | 28 | 46% | 50% | 0 | 1 |
| median | 40 | 3.0 | 25 | 52% | 48% | 0 | 0 |

## False-lock test (no satellite, prediction slides past stars / unmatched blobs)

| decoy | n | lock, old 2-hit rule | lock, motion gate |
|-|-|-|-|
| random | 126 | 117 | 0 |
| near_unmatched_blob | 112 | 112 | 0 |
| near_star | 112 | 104 | 0 |
| all | 350 | 333 | 0 |

## True-satellite sequences (4/8/15 fps, 0.3-1.5 deg/s, constant prediction error up to 1.4 deg, fresh noise + 0.02 deg attitude jitter each frame)

- sequences: 126, locked: 113 (89.7%)
- time to lock: median 0.53 s
- frames tracked after lock: 6595/6774 (97.4%)
- median position error while tracked: 0.0187 deg
- frames on the wrong blob (lock or track): 244

| level | n | locked | tracked after lock | wrong frames |
|-|-|-|-|-|
| faint_p10 | 42 | 33 | 2045/2111 | 185 |
| median | 42 | 40 | 2211/2298 | 25 |
| bright_p90 | 42 | 40 | 2339/2365 | 34 |

## Real satellite-trail photos (hand-labelled, eval/labels_sats.json)

Prediction within 1 deg of the labelled trail midpoint, pixel-space camera (60 deg FOV guess), no star solution needed.

| id | title | has star ref | trail px | detections on trail | finder hits /10 |
|-|-|-|-|-|-|
| 090 | Geminid Shoot Satellites (51759568907).jpg | True | 1288 | 9 | 10 |
| 095 | 2011-08-27 22-34-12-iridium-flare.jpg | False | 106 | 1 | 10 |
| 096 | Flara Iridium.jpg | False | 72 | 1 | 10 |
| 099 | ISS006-E-39637 - View of astronomical objects.jpg | False | 187 | 7 | 10 |
| 100 | ISS006-E-39638 - View of astronomical objects.jpg | False | 201 | 1 | 10 |
| 101 | ISS006-E-39643 - View of astronomical objects.jpg | True | 135 | 2 | 3 |
| 102 | Iridiumi satelliidi sähvatus.jpg | False | 188 | 1 | 10 |
| 104 | The Milky Way and an Iridium flare over Virupaksha Temp | False | 71 | 1 | 10 |
| 105 | Ufo^ Super-Grobi - Flickr - TobyBaier.jpg | False | 103 | 1 | 10 |
| 106 | Tiangong space station and Starlink satellites over M.B | False | 1266 | 12 | 10 |
| 107 | Tiangong space station as seen from M.B Gonnet in March | False | 407 | 2 | 10 |
| 108 | Tianhe CSS as seen from M.B Gonnet 02.jpg | False | 291 | 2 | 10 |
