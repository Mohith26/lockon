# lockon-core API (ABI v1)

C header: `core/include/lockon.h`. Static lib: `core/target/aarch64-apple-ios/release/liblockon_core.a`
(build with `core/build-ios.sh`). All JSON keys are snake_case. Angles in degrees unless noted.
Pixel coordinates (`px`, `py`) are always in the **camera buffer** (sensor-native landscape orientation,
origin top-left of the buffer, x right, y down). The app maps them to the screen with
`AVCaptureVideoPreviewLayer.layerPointConverted(fromCaptureDevicePoint: CGPoint(x: px/width, y: py/height))`.
Points can be outside [0,width]x[0,height] (off-screen targets) so the app can draw an edge arrow.

## Frames
- **ENU**: local East, North, Up at the observer.
- **Device** (iOS): x right edge of the phone (portrait), y toward top of the phone, z out of the screen.
  CoreMotion `xTrueNorthZVertical` reference is X=North, Y=West, Z=Up -> ENU = (-Y, X, Z).
  `r_enu_dev` = R_enu_ref * R_ref_dev, row-major, so `v_enu = r_enu_dev * v_dev`.
- **Camera**: x = buffer column direction, y = buffer row direction, z = optical axis (out of the back of the phone).
  The core estimates the fixed device->camera rotation itself from the first star fix (snapped to the nearest
  axis-aligned rotation), so the app does not need to get the sensor orientation right.

## lo_passes_json
```json
{"observer":{"lat":35.99,"lon":-78.9,"alt_m":100},
 "passes":[{"norad":25544,"name":"ISS (ZARYA)",
   "rise_unix":1797, "rise_az":231.2,
   "max_unix":1797, "max_el":64.2, "max_az":310.0,
   "set_unix":1797, "set_az":40.1,
   "visible":true,            // satellite sunlit while the sky is dark (sun < -6 deg) for part of the pass
   "vis_start_unix":1797, "vis_end_unix":1797,
   "est_mag": -2.1            // rough brightness estimate at max elevation (null if unknown)
 }]}
```
Sorted by rise time.

## Satellite groups (ABI v1.1)
- `lo_load_gp_json_group(core, json, group)`: merge a CelesTrak OMM JSON array and tag each object with `group`.
  Objects may also carry `"LOCKON_GROUPS":["visual",...]` (the bundled `gp.json` does; the sgp4 parser ignores the extra
  field). Memberships merge when one NORAD id appears in several groups; the newest epoch's elements win.
  `lo_load_gp_json` = same with no group.
- `lo_groups_json(core)`: `[{"group":"starlink","count":11145}, ...]`, largest first.
- `lo_satellites_json` entries gain `"groups":[...]`.
- `lo_passes_filtered_json(core, unix_start, hours, min_el_deg, filter_json)`:
  ```json
  {"groups":["visual","stations"], "norads":[25544], "visible_only":true, "max_results":300, "max_mag":null}
  ```
  An object matches if it is in any listed group or listed by id; no groups and no norads = all loaded objects.
  `visible_only` keeps passes where the satellite is sunlit while the Sun is below -6 deg, and skips daylight windows
  entirely. `max_mag` keeps only passes with a (rough) `est_mag` at or below it. Result:
  `{"observer":{..},"n_satellites":12891,"total":6543,"compute_ms":206.5,"passes":[...]}`; `passes` is truncated to
  `max_results` (sorted by rise time) while `total` counts all matches. Each pass gains `"groups"`.
  `lo_passes_json(norad)` is now a thin wrapper over this with `visible_only:false`.
- Computation: per-satellite 120 s geometric pre-filter (is the sub-satellite point within horizon range + margin),
  30 s fine scan + bisection inside candidate windows, parallel across satellites (std::thread::scope).
  Regression test `orbit::tests::prefilter_matches_bruteforce`: 1,749 brute-force passes, 0 missed.
- `est_mag` uses ROUGH category defaults (not measurements): ISS -1.8, CSS -0.9, Hubble 2.2, BlueBird/SPACEMOBILE 1.0,
  Starlink 5.0, Iridium 6.0, OneWeb 8.0, rocket bodies ("R/B") 4.0; others null.

## lo_guide_json
```json
{"t":1797.0,
 "attitude_source":"compass" | "stars",
 "compass_err_deg": 3.4 | null,       // total rotation between CoreMotion attitude and star-derived attitude
 "heading_err_deg": -2.9 | null,      // yaw (azimuth) part of that error, + = compass reads clockwise of truth
 "boresight":{"az":123.0,"el":40.0},
 "sun_el": -20.1,
 "state":"NO_TARGET|SEARCH|ACQUIRE|TRACK|LOST",
 "target": null | {"norad":25544,"name":"ISS (ZARYA)","az":200.1,"el":35.2,"range_km":900.0,
            "sunlit":true,"visible":true,"in_front":true,"on_image":false,
            "px":2200.0,"py":-300.0,          // projected buffer position (clamped far point if behind)
            "off_deg":24.5,                   // angle between camera axis and target
            "rate_deg_s":0.9},
 "next_pass": null | {"rise_unix":..., "max_el":..., "max_unix":...},
 "labels":[{"px":100,"py":200,"name":"Vega","mag":0.0}]   // bright named stars projected into the image
}
```

## lo_process_frame_json
```json
{"t":1797.0, "proc_ms":12.3,
 "n_blobs": 57,
 "blobs":[{"px":..,"py":..,"flux":..,"fwhm":..}],           // up to 60 brightest detections
 "focus":{"n_stars":23,"median_fwhm_px":2.4,"background":12.0,"noise":2.1},
 "solve":{"ok":true,"method":"lost_in_space"|"tracking"|"none","matched":14,"rms_arcsec":180.0,
          "boresight_az":200.0,"boresight_el":40.0,"roll_deg":12.0,"fov_x_deg":69.0,"k1":-0.01},
 "matched_stars":[{"px":..,"py":..,"name":"Vega"|null,"mag":0.0,"hip":91262}],
 "compass_err_deg":3.4|null, "heading_err_deg":-2.9|null,
 "dev_cam":"nominal"|"calibrated",
 "state":"NO_TARGET|SEARCH|ACQUIRE|TRACK|LOST",
 "target": null | {"norad":..,"name":..,"az":..,"el":..,"sunlit":true,
            "pred_px":..,"pred_py":..,"on_image":true,
            "found":true,"obs_px":..,"obs_py":..,
            "resid_deg":0.08,"cross_deg":0.02,"along_deg":0.07,
            "search_radius_px":120.0},
 "lock":{"frames":120,"tracked":96,"tracked_pct":80.0,"median_resid_deg":0.07,"median_abs_cross_deg":0.02,
         "median_abs_along_deg":0.06,"track_seconds":31.0}
}
```
`cross_deg` is perpendicular to the satellite's motion (insensitive to timing errors);
`along_deg` is along the motion (absorbs clock/timing and orbit along-track error).

## Session recording (written by the app, read by `lockon-replay`)
`Documents/sessions/<yyyyMMdd-HHmmss>/`
- `meta.json`: `{"app_version","device":"iPhone17,1","lens":"wide|tele","observer":{lat,lon,alt_m},"target_norad":25544,"gp_json_file":"gp.json"}`
- `gp.json`: the GP data used (copy).
- `frames.jsonl`: one line per processed frame: `{"frame":{LoFrame fields, r_enu_dev as array},"pgm":"f_000012.pgm"|null,"result":{...}}`
- `f_*.pgm`: raw luma frames (binary P5, width x height, maxval 255), saved periodically and on demand.
