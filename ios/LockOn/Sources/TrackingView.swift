import Combine
import AVFoundation
import SwiftUI
import UIKit

final class PreviewUIView: UIView {
    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
    var previewLayer: AVCaptureVideoPreviewLayer { layer as! AVCaptureVideoPreviewLayer }
}

struct CameraPreview: UIViewRepresentable {
    let session: AVCaptureSession
    let mapper: PreviewMapper

    func makeUIView(context: Context) -> PreviewUIView {
        let v = PreviewUIView()
        v.backgroundColor = .black
        v.previewLayer.session = session
        v.previewLayer.videoGravity = .resizeAspect   // whole field visible; overlay mapping stays exact
        mapper.layer = v.previewLayer
        rotate(v)
        return v
    }

    func updateUIView(_ v: PreviewUIView, context: Context) {
        mapper.layer = v.previewLayer
        rotate(v)
    }

    private func rotate(_ v: PreviewUIView) {
        guard let c = v.previewLayer.connection else {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { if v.previewLayer.connection != nil { rotate(v) } }
            return
        }
        if c.isVideoRotationAngleSupported(90) { c.videoRotationAngle = 90 }
    }
}

struct TrackingView: View {
    let target: TrackTarget
    @EnvironmentObject var settings: AppSettings
    @EnvironmentObject var location: LocationStore
    @EnvironmentObject var gp: GPStore
    @Environment(\.dismiss) private var dismiss
    @StateObject private var model: TrackingModel
    @State private var showControls = false
    @State private var summary: SessionSummary?
    @State private var now = Date()
    private let clock = Timer.publish(every: 1, on: .main, in: .common).autoconnect()

    init(target: TrackTarget) {
        self.target = target
        _model = StateObject(wrappedValue: TrackingModel(target: target))
    }

    var theme: Theme { Theme(red: settings.redMode) }

    var body: some View {
        Group {
            if let summary {
                PassSummaryView(summary: summary) { dismiss() }
            } else {
                live
            }
        }
        .statusBarHidden(true)
    }

    private var live: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            CameraPreview(session: model.camera.session, mapper: model.mapper)
                .ignoresSafeArea()
                .opacity(settings.redMode ? 0.6 : 1)
            OverlayView(model: model, camera: model.camera, theme: theme, showBlobs: settings.showBlobs)
                .ignoresSafeArea()
                .allowsHitTesting(false)
            if settings.redMode {
                Color.red.opacity(0.18).blendMode(.multiply).ignoresSafeArea().allowsHitTesting(false)
            }
            VStack(spacing: 8) {
                topHUD
                Spacer()
                if let m = model.camera.message {
                    Text(m).padding().background(theme.panel).clipShape(RoundedRectangle(cornerRadius: 10)).foregroundStyle(theme.text)
                }
                if let f = model.camera.focusSweepStatus {
                    Text(f).font(.caption).padding(8).background(theme.panel).clipShape(Capsule()).foregroundStyle(theme.text)
                }
                bottomHUD
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
        }
        .onAppear { model.start(settings: settings, location: location, gp: gp) }
        .onDisappear { _ = model.finish() }
        .onReceive(model.camera.$lastResult) { model.ingest($0) }
        .onReceive(clock) { now = $0 }
        .sheet(isPresented: $showControls) {
            ControlsSheet(model: model, camera: model.camera)
                .withStores(settings, location, gp)
                .presentationDetents([.medium, .large])
                .presentationBackground(.ultraThinMaterial)
        }
    }

    // MARK: HUD

    private var stateText: String { model.camera.lastResult?.state ?? model.guide?.state ?? "NO_TARGET" }

    /// ACQUIRE with candidates in the window = the multi-frame motion check is running ("Confirming motion").
    private var stateLabel: String {
        let t = model.camera.lastResult?.target
        if stateText == "ACQUIRE", let h = t?.acq_hits, h > 0 {
            if t?.acq_held_pixel == true { return "CONFIRMING MOTION · LET IT DRIFT" }
            return "CONFIRMING MOTION \(min(h, 4))/4"
        }
        return stateText.replacingOccurrences(of: "_", with: " ")
    }

    private var topHUD: some View {
        VStack(spacing: 6) {
            HStack {
                Button {
                    if let s = model.finish() { summary = s } else { dismiss() }
                } label: {
                    Image(systemName: "xmark").font(.headline).padding(10).background(theme.panel).clipShape(Circle())
                }
                Text(stateLabel)
                    .font(.caption.bold().monospaced())
                    .padding(.horizontal, 10).padding(.vertical, 6)
                    .background(theme.stateColor(stateText).opacity(0.3))
                    .overlay(Capsule().stroke(theme.stateColor(stateText), lineWidth: 1))
                    .clipShape(Capsule())
                attitudePill
                Spacer()
                if model.recorder.isRecording {
                    Circle().fill(Color.red).frame(width: 10, height: 10)
                }
                Button { showControls = true } label: {
                    Image(systemName: "slider.horizontal.3").font(.headline).padding(10).background(theme.panel).clipShape(Circle())
                }
            }
            targetLine
            if let c = model.camera.lastResult?.compass_err_deg ?? model.guide?.compass_err_deg {
                HStack {
                    Text(String(format: "Compass off by %.1f°", c)).font(.caption.bold())
                    if let h = model.camera.lastResult?.heading_err_deg ?? model.guide?.heading_err_deg {
                        Text(String(format: "(heading %+.1f°)", h)).font(.caption)
                    }
                    Spacer()
                }
            }
        }
        .foregroundStyle(theme.text)
    }

    private var attitudePill: some View {
        let r = model.camera.lastResult
        let src = model.guide?.attitude_source ?? "compass"
        let solved = r?.solve?.ok == true
        let txt = solved ? "Stars ✓ \(r?.solve?.matched ?? 0)" : (src == "stars" ? "Stars (held)" : "Compass")
        return Text(txt)
            .font(.caption.bold())
            .padding(.horizontal, 10).padding(.vertical, 6)
            .background((solved ? theme.star : Color.gray).opacity(0.25))
            .clipShape(Capsule())
    }

    private var targetLine: some View {
        HStack(alignment: .top) {
            if target.norad == 0 {
                Text("Sky mode · aim at stars, hold steady").font(.caption)
            } else if let t = model.guide?.target {
                VStack(alignment: .leading, spacing: 2) {
                    Text(t.name ?? target.name).font(.subheadline.bold())
                    Text("az \(Fmt.deg(t.az)) el \(Fmt.deg(t.el)) · \(t.range_km.map { String(format: "%.0f km", $0) } ?? "--") · \(t.sunlit == true ? "sunlit" : "in shadow")")
                        .font(.caption.monospaced())
                }
                Spacer()
                VStack(alignment: .trailing, spacing: 2) {
                    passCountdown
                }
            } else {
                Text(target.name).font(.subheadline.bold())
                Spacer()
                passCountdown
            }
            Spacer(minLength: 0)
        }
        .padding(8)
        .background(theme.panel)
        .clipShape(RoundedRectangle(cornerRadius: 10))
    }

    @ViewBuilder private var passCountdown: some View {
        let t = now.timeIntervalSince1970
        if let el = model.guide?.target?.el, el > 0 {
            Text("Above horizon").font(.caption.bold())
        } else if let np = model.guide?.next_pass, let rise = np.rise_unix {
            Text("Rises in \(Fmt.dur(rise - t))").font(.caption.bold())
            Text("max \(Fmt.deg(np.max_el, 0)) at \(Fmt.clock(np.max_unix))").font(.caption2)
        } else {
            Text("Below horizon").font(.caption)
        }
    }

    private var bottomHUD: some View {
        let r = model.camera.lastResult
        let tgt = r?.target
        return VStack(spacing: 6) {
            if target.norad != 0 {
                HStack(alignment: .lastTextBaseline) {
                    if let res = tgt?.resid_deg, tgt?.found == true {
                        Text(String(format: "%.2f°", res)).font(.system(size: 44, weight: .bold, design: .rounded))
                        Text("off").font(.title3)
                    } else if let off = model.guide?.target?.off_deg {
                        Text(String(format: "%.1f°", off)).font(.system(size: 34, weight: .bold, design: .rounded))
                        Text("from centre").font(.callout)
                    }
                    Spacer()
                    VStack(alignment: .trailing, spacing: 2) {
                        if let c = tgt?.cross_deg, let a = tgt?.along_deg {
                            Text(String(format: "cross %+.3f°  along %+.3f°", c, a)).font(.caption.monospaced())
                        }
                        if let l = r?.lock, (l.frames ?? 0) > 0 {
                            Text(String(format: "tracked %.0f%% · %.0fs · med %.3f°", l.tracked_pct ?? 0, l.track_seconds ?? 0, l.median_resid_deg ?? 0))
                                .font(.caption.monospaced())
                        }
                    }
                }
            }
            HStack {
                Text(String(format: "%.1f fps", model.camera.fps))
                Text(String(format: "%.2fs", model.camera.exposureActual))
                Text("ISO \(Int(model.camera.isoActual))")
                Text(String(format: "focus %.2f", model.camera.lensPosActual))
                Spacer()
                Text("\(r?.n_blobs ?? 0) blobs")
                if let ms = r?.proc_ms { Text(String(format: "%.0f ms", ms)) }
            }
            .font(.caption2.monospaced())
            .foregroundStyle(theme.dim)
        }
        .padding(10)
        .background(theme.panel)
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .foregroundStyle(theme.text)
    }
}

// MARK: - Overlay

struct OverlayView: View {
    @ObservedObject var model: TrackingModel
    @ObservedObject var camera: CameraController
    let theme: Theme
    let showBlobs: Bool

    var body: some View {
        Canvas { ctx, size in
            let geo = camera.geometry
            let w = geo?.width ?? 1920, h = geo?.height ?? 1440
            let mapper = model.mapper
            func pt(_ x: Double?, _ y: Double?) -> CGPoint? {
                guard let x, let y, x.isFinite, y.isFinite else { return nil }
                return mapper.toView(x, y, width: w, height: h)
            }
            let center = CGPoint(x: size.width / 2, y: size.height / 2)
            let r = camera.lastResult

            // Centre reticle
            var ret = Path()
            ret.move(to: CGPoint(x: center.x - 18, y: center.y)); ret.addLine(to: CGPoint(x: center.x - 6, y: center.y))
            ret.move(to: CGPoint(x: center.x + 6, y: center.y)); ret.addLine(to: CGPoint(x: center.x + 18, y: center.y))
            ret.move(to: CGPoint(x: center.x, y: center.y - 18)); ret.addLine(to: CGPoint(x: center.x, y: center.y - 6))
            ret.move(to: CGPoint(x: center.x, y: center.y + 6)); ret.addLine(to: CGPoint(x: center.x, y: center.y + 18))
            ctx.stroke(ret, with: .color(theme.dim), lineWidth: 1)

            // Raw detections
            if showBlobs, let blobs = r?.blobs {
                for b in blobs {
                    if let p = pt(b.px, b.py) {
                        ctx.fill(Path(ellipseIn: CGRect(x: p.x - 1.5, y: p.y - 1.5, width: 3, height: 3)), with: .color(.gray.opacity(0.8)))
                    }
                }
            }
            // Matched stars
            if let ms = r?.matched_stars {
                for s in ms {
                    guard let p = pt(s.px, s.py) else { continue }
                    ctx.stroke(Path(ellipseIn: CGRect(x: p.x - 7, y: p.y - 7, width: 14, height: 14)), with: .color(theme.star), lineWidth: 1.2)
                }
            }
            // Bright star labels (from guide)
            if let labels = model.guide?.labels {
                for l in labels {
                    guard let p = pt(l.px, l.py), let name = l.name else { continue }
                    guard p.x > -50, p.y > -50, p.x < size.width + 50, p.y < size.height + 50 else { continue }
                    ctx.draw(Text(name).font(.caption2).foregroundColor(theme.star.opacity(0.9)), at: CGPoint(x: p.x + 10, y: p.y - 10), anchor: .leading)
                }
            }

            // Target
            let ft = r?.target
            let gt = model.guide?.target
            // Prefer the frame's prediction (consistent with the observation), else the 30 Hz guide prediction.
            let predPt: CGPoint? = (ft?.on_image == true ? pt(ft?.pred_px, ft?.pred_py) : nil) ?? pt(gt?.px, gt?.py)
            let onScreen: Bool = {
                guard let p = predPt, gt?.in_front != false else { return false }
                return p.x >= 0 && p.y >= 0 && p.x <= size.width && p.y <= size.height
            }()
            let name = gt?.name ?? ft?.name ?? model.target.name
            if let p = predPt, onScreen {
                let rad: Double = {
                    if let sr = ft?.search_radius_px, ft?.on_image == true { return max(14, sr * mapper.scale(width: w, height: h)) }
                    return 18
                }()
                ctx.stroke(Path(ellipseIn: CGRect(x: p.x - rad, y: p.y - rad, width: 2 * rad, height: 2 * rad)),
                           with: .color(theme.target), style: StrokeStyle(lineWidth: 1.5, dash: [5, 4]))
                ctx.draw(Text(name).font(.caption.bold()).foregroundColor(theme.target), at: CGPoint(x: p.x + rad + 4, y: p.y), anchor: .leading)
                if let o = pt(ft?.obs_px, ft?.obs_py), ft?.found == true {
                    var line = Path(); line.move(to: p); line.addLine(to: o)
                    ctx.stroke(line, with: .color(.yellow), lineWidth: 1.5)
                    var cross = Path()
                    cross.move(to: CGPoint(x: o.x - 14, y: o.y)); cross.addLine(to: CGPoint(x: o.x + 14, y: o.y))
                    cross.move(to: CGPoint(x: o.x, y: o.y - 14)); cross.addLine(to: CGPoint(x: o.x, y: o.y + 14))
                    ctx.stroke(cross, with: .color(theme.red ? theme.accent : .white), lineWidth: 2)
                    ctx.stroke(Path(ellipseIn: CGRect(x: o.x - 9, y: o.y - 9, width: 18, height: 18)), with: .color(theme.red ? theme.accent : .white), lineWidth: 1)
                }
            } else if model.target.norad != 0, let gt {
                // Edge arrow toward the target.
                var dir = CGVector(dx: 0, dy: -1)
                if let p = predPt {
                    var dx = p.x - center.x, dy = p.y - center.y
                    if gt.in_front == false { dx = -dx; dy = -dy }   // projected point behind: flip
                    let n = max(1e-6, hypot(dx, dy))
                    dir = CGVector(dx: dx / n, dy: dy / n)
                }
                let margin: CGFloat = 60
                let tx = dir.dx == 0 ? CGFloat.infinity : (size.width / 2 - margin) / abs(dir.dx)
                let ty = dir.dy == 0 ? CGFloat.infinity : (size.height / 2 - margin - 80) / abs(dir.dy)
                let t = min(tx, ty)
                let tip = CGPoint(x: center.x + dir.dx * t, y: center.y + dir.dy * t)
                let ang = atan2(dir.dy, dir.dx)
                var arrow = Path()
                arrow.move(to: CGPoint(x: tip.x + cos(ang) * 16, y: tip.y + sin(ang) * 16))
                arrow.addLine(to: CGPoint(x: tip.x + cos(ang + 2.5) * 16, y: tip.y + sin(ang + 2.5) * 16))
                arrow.addLine(to: CGPoint(x: tip.x + cos(ang - 2.5) * 16, y: tip.y + sin(ang - 2.5) * 16))
                arrow.closeSubpath()
                ctx.fill(arrow, with: .color(theme.target))
                let off = gt.off_deg.map { String(format: "Turn %.0f°", $0) } ?? "Turn"
                let below = (gt.el ?? 0) < 0 ? " (below horizon)" : ""
                ctx.draw(Text("\(name)\n\(off)\(below)").font(.caption.bold()).foregroundColor(theme.target),
                         at: CGPoint(x: tip.x - cos(ang) * 40, y: tip.y - sin(ang) * 40))
            }
        }
    }
}
