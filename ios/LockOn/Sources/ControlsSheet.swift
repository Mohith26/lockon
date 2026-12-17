import SwiftUI

struct ControlsSheet: View {
    @ObservedObject var model: TrackingModel
    @ObservedObject var camera: CameraController
    @EnvironmentObject var settings: AppSettings
    @EnvironmentObject var location: LocationStore
    @EnvironmentObject var gp: GPStore

    var body: some View {
        NavigationStack {
            Form {
                Section("Lens") {
                    Picker("Lens", selection: $settings.lens) {
                        ForEach(Lens.allCases) { Text($0.label).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .onChange(of: settings.lens) { _, l in
                        camera.switchLens(l, exposure: settings.exposure, iso: settings.iso, focus: settings.focus)
                    }
                    Text(camera.formatText).font(.caption.monospaced()).foregroundStyle(.secondary)
                    Text("1x is the default: wide field, many stars, easy to find the satellite. 5x is for a tighter lock once you know where to point.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Section("Exposure") {
                    let lo = max(0.05, camera.exposureRange.lowerBound), hi = max(lo + 0.01, min(1.0, camera.exposureRange.upperBound))
                    LabeledContent("Shutter", value: String(format: "%.2f s (actual %.2f)", settings.exposure, camera.exposureActual))
                    Slider(value: $settings.exposure, in: lo...hi) { editing in
                        if !editing { camera.setExposure(settings.exposure, iso: settings.iso) }
                    }
                    LabeledContent("ISO", value: settings.iso <= 0 ? "max (\(Int(camera.isoRange.upperBound)))" : "\(Int(settings.iso))")
                    Slider(value: Binding(get: { settings.iso <= 0 ? camera.isoRange.upperBound : settings.iso },
                                          set: { settings.iso = $0 >= camera.isoRange.upperBound - 1 ? 0 : $0 }),
                           in: camera.isoRange) { editing in
                        if !editing { camera.setExposure(settings.exposure, iso: settings.iso) }
                    }
                    Text("Shorter shutter = sharper satellite streaks and more frames per second. 0.2-0.3 s is a good start.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Section("Focus") {
                    LabeledContent("Lens position", value: String(format: "%.2f (actual %.2f)", settings.focus, camera.lensPosActual))
                    Slider(value: Binding(get: { settings.focus }, set: { settings.focus = $0 }), in: 0.5...1.0) { editing in
                        if !editing { camera.setFocus(settings.focus) }
                    }
                    Button("Auto star focus (sweep, ~10 s)") {
                        Task { await camera.autoStarFocus(settings: settings) }
                    }
                    if let s = camera.focusSweepStatus { Text(s).font(.caption) }
                }
                Section("Recording") {
                    Toggle("Record session", isOn: Binding(get: { settings.record }, set: { v in
                        settings.record = v
                        model.setRecording(v, settings: settings, location: location, gp: gp)
                    }))
                    Button("Save this frame (PGM)") { camera.requestSaveFrame() }
                    Text("Sessions save to Files > On My iPhone > Lock-On > sessions. Raw frames every 5 s while recording.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Section("Advanced") {
                    Stepper(value: $settings.rowTimeUs, in: 0...40, step: 1) {
                        LabeledContent("Rolling-shutter row time", value: settings.rowTimeUs == 0 ? "off" : String(format: "%.0f µs", settings.rowTimeUs))
                    }
                    .onChange(of: settings.rowTimeUs) { _, v in camera.rowTime = v * 1e-6 }
                    Toggle("Show raw detections", isOn: $settings.showBlobs)
                    Toggle("Red light mode", isOn: $settings.redMode)
                    Button("Reset star calibration") { CoreBridge.shared.resetTracking() }
                }
            }
            .navigationTitle("Camera")
            .navigationBarTitleDisplayMode(.inline)
        }
    }
}
