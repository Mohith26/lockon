import AVFoundation
import QuartzCore
import SwiftUI
import UIKit

/// Holds the preview layer so buffer pixels can be mapped to screen points in exactly one place.
final class PreviewMapper {
    weak var layer: AVCaptureVideoPreviewLayer?

    /// Buffer pixel (sensor-native landscape) -> overlay point. Works for off-image points too (affine).
    func toView(_ px: Double, _ py: Double, width: Int, height: Int) -> CGPoint? {
        guard let layer, width > 0, height > 0 else { return nil }
        return layer.layerPointConverted(fromCaptureDevicePoint: CGPoint(x: px / Double(width), y: py / Double(height)))
    }

    /// Screen points per buffer pixel (for drawing search radii).
    func scale(width: Int, height: Int) -> Double {
        guard let a = toView(0, 0, width: width, height: height),
              let b = toView(Double(width), 0, width: width, height: height) else { return 1 }
        return Double(hypot(b.x - a.x, b.y - a.y)) / Double(width)
    }
}

struct SessionSummary {
    var name: String
    var norad: Int
    var date: Date
    var lock: LockStats?
    var medianMatched: Int?
    var compassErr: Double?
    var headingErr: Double?
    var bestSolveRMS: Double?
    var framesProcessed: Int
    var sessionDir: URL?
}

@MainActor
final class TrackingModel: ObservableObject {
    let camera = CameraController()
    let recorder = Recorder()
    let mapper = PreviewMapper()
    let target: TrackTarget

    @Published var guide: GuideResult?
    @Published var summary: SessionSummary?

    private var guideTimer: Timer?
    private let guideQueue = DispatchQueue(label: "lockon.guide", qos: .userInitiated)
    private var guideBusy = false
    private var matchedHistory: [Int] = []
    private var compassErrs: [Double] = []
    private var headingErrs: [Double] = []
    private var bestRMS: Double?
    private var lastLock: LockStats?

    init(target: TrackTarget) {
        self.target = target
    }

    func start(settings: AppSettings, location: LocationStore, gp: GPStore) {
        CoreBridge.shared.setTarget(target.norad)
        CoreBridge.shared.resetTracking()
        location.apply()
        camera.rowTime = settings.rowTimeUs * 1e-6
        camera.recorder = recorder
        camera.onStateChange = { s in
            if s == "TRACK" { UINotificationFeedbackGenerator().notificationOccurred(.success) }
            else if s == "LOST" { UINotificationFeedbackGenerator().notificationOccurred(.warning) }
        }
        if settings.record {
            recorder.start(targetNorad: target.norad, targetName: target.name, lens: settings.lens,
                           lat: location.lat, lon: location.lon, alt: location.altM, gpJSON: gp.sessionJSON(norad: target.norad))
        }
        camera.start(lens: settings.lens, exposure: settings.exposure, iso: settings.iso, focus: settings.focus)
        UIApplication.shared.isIdleTimerDisabled = true
        guideTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.tickGuide() }
        }
    }

    func setRecording(_ on: Bool, settings: AppSettings, location: LocationStore, gp: GPStore) {
        if on && !recorder.isRecording {
            recorder.start(targetNorad: target.norad, targetName: target.name, lens: settings.lens,
                           lat: location.lat, lon: location.lon, alt: location.altM, gpJSON: gp.sessionJSON(norad: target.norad))
        } else if !on && recorder.isRecording {
            recorder.stop()
        }
    }

    private func tickGuide() {
        guard !guideBusy else { return }
        guideBusy = true
        let geo = camera.geometry
        let w = geo?.width ?? 1920, h = geo?.height ?? 1440
        let intr = geo?.intr ?? Intrinsics(fx: 1450, fy: 1450, cx: 960, cy: 720)
        let r = Motion.shared.latest()?.r ?? Motion.fallback
        guideQueue.async { [weak self] in
            let g = CoreBridge.shared.guide(unixTime: Date().timeIntervalSince1970, rEnuDev: r, width: w, height: h, intr: intr)
            DispatchQueue.main.async {
                guard let self else { return }
                self.guide = g
                self.guideBusy = false
            }
        }
    }

    /// Called whenever the camera publishes a new result.
    func ingest(_ r: FrameResult?) {
        guard let r else { return }
        if r.solve?.ok == true, let m = r.solve?.matched { matchedHistory.append(m) }
        if let c = r.compass_err_deg { compassErrs.append(c) }
        if let h = r.heading_err_deg { headingErrs.append(h) }
        if r.solve?.ok == true, let rms = r.solve?.rms_arcsec { bestRMS = min(bestRMS ?? rms, rms) }
        if let l = r.lock { lastLock = l }
    }

    private func median(_ a: [Double]) -> Double? {
        guard !a.isEmpty else { return nil }
        let s = a.sorted(); return s[s.count / 2]
    }

    /// Stops everything; returns a summary if anything was tracked or star-solved.
    func finish() -> SessionSummary? {
        guideTimer?.invalidate(); guideTimer = nil
        camera.stop()
        camera.recorder = nil
        UIApplication.shared.isIdleTimerDisabled = false
        let s = SessionSummary(
            name: target.name, norad: target.norad, date: Date(), lock: lastLock,
            medianMatched: median(matchedHistory.map(Double.init)).map { Int($0) },
            compassErr: median(compassErrs), headingErr: median(headingErrs), bestSolveRMS: bestRMS,
            framesProcessed: camera.processedFrames, sessionDir: recorder.dir)
        var obj: [String: Any] = ["name": s.name, "norad": s.norad, "date_unix": s.date.timeIntervalSince1970,
                                  "frames_processed": s.framesProcessed]
        if let l = s.lock, let d = try? JSONEncoder().encode(l), let o = try? JSONSerialization.jsonObject(with: d) { obj["lock"] = o }
        if let m = s.medianMatched { obj["median_matched_stars"] = m }
        if let c = s.compassErr { obj["median_compass_err_deg"] = c }
        if let h = s.headingErr { obj["median_heading_err_deg"] = h }
        if let b = s.bestSolveRMS { obj["best_solve_rms_arcsec"] = b }
        if recorder.isRecording { recorder.writeSummary(obj); recorder.stop() }
        let tracked = (s.lock?.tracked ?? 0) > 0
        return (tracked || !matchedHistory.isEmpty) ? s : nil
    }
}
