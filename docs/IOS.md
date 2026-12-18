# Lock-On iPhone app: build, install, field test

## 0. One-time Mac fix (Xcode components)
On this Mac, Xcode 27.3 is installed but its device and simulator support is out of date
(`CoreDevice` plug-in fails to load, "CoreSimulator is out of date"). Without this fix Xcode cannot install to the iPhone.
1. Open **Xcode** once. If it offers to "Install additional required components", click **Install** (admin password).
2. If no prompt appears, run in Terminal: `sudo xcodebuild -runFirstLaunch`
3. Check: `xcrun devicectl list devices` should run without a CoreDevice error.
4. If Xcode also asks for the **iOS 27.x platform / device support**, let it download (Settings > Components).

## 1. Build the Rust core (optional, Xcode does it automatically)
```
cd ~/lockon/core && ./build-ios.sh
```
The Xcode target has a "Build Rust core" script phase that runs `cargo build --release --target aarch64-apple-ios`
on every build (incremental, ~1 s when nothing changed).

## 2. Sign and run on the iPhone 16 Pro (free Apple ID, no paid account)
1. `open ~/lockon/ios/LockOn.xcodeproj`
2. Xcode > Settings > Accounts > **+** > Apple ID > sign in.
3. Select the **LockOn** target > **Signing & Capabilities** > Team: **(Your Name) (Personal Team)**.
   If the bundle id `com.mohithgajjela.lockon` is "not available", change it to something unique, e.g. `com.mohithgajjela.lockon2`.
4. Plug the iPhone in with a cable, unlock it, tap **Trust This Computer**.
5. iPhone: Settings > Privacy & Security > **Developer Mode** > On > restart > confirm.
6. In Xcode's toolbar choose your iPhone as the run destination, press **Run** (Cmd-R).
7. First launch only: iPhone Settings > General > **VPN & Device Management** > your Apple ID > **Trust**. Run again.
8. Allow Camera, Location and Motion when asked.
Free-account installs expire after **7 days**: just press Run again.

## 3. What's in the app
- **Home (passes)**: location, orbit-data age, Sun elevation. Sky mode button. **REASON-1 (Cowboy Space)** pinned with its next pass.
  Visible passes for the next 12 h (toggle "Show all"). Search icon: track any loaded satellite.
- **Tracking screen**: live camera (whole field, aspect-fit) with overlay:
  green circles = stars the core identified; gray dots = raw detections; star names; dashed cyan circle = predicted satellite
  position (radius = search window); white crosshair + yellow line = where the camera actually saw it; edge arrow "Turn 24°"
  when the target is off screen. Top: state pill (SEARCH / ACQUIRE / TRACK / LOST, haptic tap on TRACK), attitude source
  (Compass vs Stars ✓ N), "Compass off by X°". Bottom: big "0.08° off" residual, cross/along split, tracked %, fps,
  exposure/ISO/focus.
- **Camera sheet** (sliders icon): 1x/5x lens, shutter, ISO, focus + **Auto star focus**, record toggle, save frame (PGM),
  rolling-shutter row time, red-light mode, reset star calibration.
- **Pass card** after closing a session: median residual, cross/along, tracked %, stars matched, compass error; share as image
  or share the session data.
- **Sessions**: Files app > On My iPhone > Lock-On > sessions/<timestamp>/ (meta.json, gp.json, frames.jsonl, f_*.pgm,
  summary.json, card.png). AirDrop the folder to the Mac to replay with the core's replay tool.

## 3b. Satellites and groups
- The app bundles **12,891 low-orbit objects** from 24 CelesTrak sources (Dec 17 2026 snapshot, `Resources/gp.json`,
  5.8 MB): visual (brightest ~155), stations, starlink (~11.1k), oneweb, iridium-NEXT, planet, spire, weather, resource,
  science, geodetic, engineering, education, amateur, cubesat, last-30-days, military, radar, sarsat, dmc, tdrss,
  Reason-1 (NAME=REASON), AST SpaceMobile BlueBirds (NAME=SPACEMOBILE) and Hubble. GEO/MEO groups (GPS, Galileo,
  Intelsat...) are left out: they don't make passes or are too faint for a phone.
- On Wi-Fi the app refreshes each group separately (sequential, 2 h cache per group as CelesTrak asks; the header shows
  progress). Caches live in Files > Lock-On > gp/.
- **Filter chips** above the pass list: Bright (default: visual + stations + Reason-1 + Hubble + BlueBirds), Starlink,
  OneWeb, Weather, Science, Amateur/CubeSat, Military, Recent launches, Everything. Passes are computed in the core in
  parallel; the line under the chips shows how many passes/satellites and the compute time. At most 300 are listed.
- **Search** (magnifier) covers every loaded object by name or NORAD id. Typing a number that isn't loaded offers
  "Look up NORAD <id> on CelesTrak", which downloads and loads it, then opens tracking.
- Brightness (mag) on pass rows is a rough category default, not a measurement. Most Starlink/OneWeb satellites are too
  faint for the phone camera at 1x; the Bright chip is the one to use for lock tests.
- Session recordings now store only the target's orbital elements in `gp.json` (enough for `lockon replay`).

## 4. Field-test checklist (tonight)
1. On Wi-Fi, open the app once: orbit data refreshes (header shows "orbits Xh old").
2. Go somewhere dark, 10 min before a pass. Let the app get a GPS fix (header says `gps`).
3. **Sky mode first.** 1x lens, phone braced (car roof, wall, tripod), aim 30°+ up at clear sky away from the Moon.
   Camera sheet > **Auto star focus** (about 10 s). Wait for **Stars ✓ 8+**. Note "Compass off by X°" (expect a few degrees).
4. Close, tap the pass. Follow the arrow until the dashed circle is on screen. Hold still: stars lock, then the satellite;
   state should go SEARCH > ACQUIRE > TRACK.
5. Follow it slowly. Close with ✕ at the end to get the pass card. Recording is on by default.
6. AirDrop the session folder to the Mac afterwards (even failed sessions are useful for replay/debugging).

Good first targets: ISS or any bright pass with max elevation > 30° and "visible". REASON-1's passes are listed, but it is
probably too faint for a phone; treat it as "know where it is" rather than "photograph it".

## 5. Known assumptions / field risks (check these first if something looks wrong)
1. **CMAttitude.rotationMatrix direction** (device->ref vs ref->device) is resolved at runtime from gravity (needs ~20
   samples with the phone tilted, not flat). If the overlay moves the wrong way when you turn, this is the suspect.
2. **Reference frame**: CoreMotion `xTrueNorthZVertical` assumed X=North, Y=West, Z=Up; converted to ENU as (-Y, X, Z).
3. **Buffer orientation**: data-output buffers are left unrotated (sensor-native landscape) and mapped to the screen with
   `layerPointConverted(fromCaptureDevicePoint:)`. The core also self-calibrates the device->camera rotation from the first
   star fix, so a wrong sensor-axis guess in the core is corrected automatically, but the screen mapping is the app's job.
4. **Frame timestamps**: sample-buffer PTS is treated as start of exposure on the host clock; mid-exposure = PTS + exp/2.
   If it is actually end-of-exposure, the satellite's along-track residual gets a constant offset of ~exp/2 x rate
   (visible as a biased `along_deg`, not cross-track).
5. **Intrinsics**: from the per-frame camera intrinsic matrix when delivered (sanity-checked), else from the format's
   field of view. Geometric distortion correction is turned off; the core fits radial distortion.
6. **Exposure**: custom exposure up to the format's max (often ~0.5-1 s), ISO = max by default, frame rate = 1/exposure.
   Low-light boost and HDR are off. Lens choice is a physical camera, so iOS can't silently switch lenses in the dark.
7. **Rolling shutter** correction is off by default (row time 0). It only matters for along-track precision.

## 6. Build notes
- Project is hand-written: regenerate with `python3 ios/tools/gen_pbxproj.py` after adding/removing Swift files.
- CLI build check: `xcodebuild -project ios/LockOn.xcodeproj -scheme LockOn -sdk iphoneos CODE_SIGNING_ALLOWED=NO build`.
  (Inside the agent sandbox this needed `OTHER_SWIFT_FLAGS="-Xfrontend -disable-sandbox"` because SwiftUI's `@State` macro
  plugin can't start a nested sandbox; normal Xcode on the Mac doesn't need it.)
- The bundled `Resources/gp.json` (orbits, Dec 17 2026) and `catalog.bin` (8,818 stars to mag 7, from ESA tetra3's
  Hipparcos table) are snapshots copied from `data/`; the app downloads fresh orbits itself.
