import AVFoundation
import CoreMedia
import QuartzCore
import UIKit
import simd

/// Camera pipeline: manual long exposure, locked focus, unrotated luma frames handed to the Rust core.
final class CameraController: NSObject, ObservableObject, AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable {
    let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "lockon.session")
    private let frameQueue = DispatchQueue(label: "lockon.frames", qos: .userInitiated)
    private let output = AVCaptureVideoDataOutput()
    private var device: AVCaptureDevice?
    private var input: AVCaptureDeviceInput?

    // Published on main
    @Published var available = true
    @Published var message: String?
    @Published var running = false
    @Published var fps: Double = 0
    @Published var exposureActual: Double = 0
    @Published var isoActual: Double = 0
    @Published var lensPosActual: Double = 0
    @Published var formatText = ""
    @Published var exposureRange: ClosedRange<Double> = 0.01...1.0
    @Published var isoRange: ClosedRange<Double> = 50...3200
    @Published var lastResult: FrameResult?
    @Published var frameCount = 0
    @Published var focusSweepStatus: String?

    /// Geometry of the latest buffer (read by the 30 Hz guide loop from the main thread).
    struct Geometry { var width: Int; var height: Int; var intr: Intrinsics; var intrSource: String }
    private let geoLock = NSLock()
    private var _geo: Geometry?
    var geometry: Geometry? { geoLock.lock(); defer { geoLock.unlock() }; return _geo }

    // Frame-thread state
    private var lastFrameHost: Double = 0
    private var fpsEMA: Double = 0
    private var uiThrottle: Double = 0
    var rowTime: Double = 0           // seconds per sensor row (setting)
    var recorder: Recorder?           // set by TrackingView
    private var processedCount = 0    // frame-thread counter
    private let countLock = NSLock()
    var processedFrames: Int { countLock.lock(); defer { countLock.unlock() }; return processedCount }
    private var lastSaveRequest = false
    private let saveLock = NSLock()

    var onStateChange: ((String?) -> Void)?
    private var lastState: String?

    // MARK: - Lifecycle

    func start(lens: Lens, exposure: Double, iso: Double, focus: Double) {
        #if targetEnvironment(simulator)
        DispatchQueue.main.async {
            self.available = false
            self.message = "No camera in the Simulator. Run on your iPhone."
        }
        return
        #else
        AVCaptureDevice.requestAccess(for: .video) { ok in
            guard ok else {
                DispatchQueue.main.async {
                    self.available = false
                    self.message = "Camera access denied. Enable it in Settings > Lock-On."
                }
                return
            }
            self.sessionQueue.async {
                self.configure(lens: lens)
                self.applyExposure(exposure, iso: iso)
                self.applyFocus(focus)
                if !self.session.isRunning { self.session.startRunning() }
                DispatchQueue.main.async { self.running = self.session.isRunning }
            }
        }
        #endif
    }

    func stop() {
        sessionQueue.async {
            if self.session.isRunning { self.session.stopRunning() }
            DispatchQueue.main.async { self.running = false }
        }
    }

    func switchLens(_ lens: Lens, exposure: Double, iso: Double, focus: Double) {
        sessionQueue.async {
            self.configure(lens: lens)
            self.applyExposure(exposure, iso: iso)
            self.applyFocus(focus)
            if !self.session.isRunning { self.session.startRunning() }
        }
        CoreBridge.shared.resetTracking()
    }

    // MARK: - Configuration (session queue)

    private func pickDevice(_ lens: Lens) -> AVCaptureDevice? {
        let type: AVCaptureDevice.DeviceType = lens == .wide ? .builtInWideAngleCamera : .builtInTelephotoCamera
        return AVCaptureDevice.default(type, for: .video, position: .back)
            ?? AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back)
    }

    private func pickFormat(_ dev: AVCaptureDevice) -> AVCaptureDevice.Format? {
        let fmts = dev.formats.filter {
            CMFormatDescriptionGetMediaSubType($0.formatDescription) == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
        }
        func dims(_ f: AVCaptureDevice.Format) -> CMVideoDimensions { CMVideoFormatDescriptionGetDimensions(f.formatDescription) }
        func best(_ c: [AVCaptureDevice.Format]) -> AVCaptureDevice.Format? {
            c.max { a, b in
                let ea = a.maxExposureDuration.seconds, eb = b.maxExposureDuration.seconds
                if ea != eb { return ea < eb }
                return a.maxISO < b.maxISO
            }
        }
        let fourThree = fmts.filter { dims($0).width == 1920 && dims($0).height == 1440 }
        if let f = best(fourThree) { return f }
        let hd = fmts.filter { dims($0).width == 1920 && dims($0).height == 1080 }
        if let f = best(hd) { return f }
        let small = fmts.filter { dims($0).width <= 2016 }
        let maxW = small.map { dims($0).width }.max() ?? 0
        return best(small.filter { dims($0).width == maxW }) ?? fmts.first
    }

    private func configure(lens: Lens) {
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        session.sessionPreset = .inputPriority
        if let input { session.removeInput(input); self.input = nil }
        guard let dev = pickDevice(lens), let inp = try? AVCaptureDeviceInput(device: dev), session.canAddInput(inp) else {
            DispatchQueue.main.async { self.message = "Could not open the \(lens.label) camera." }
            return
        }
        session.addInput(inp)
        input = inp
        device = dev

        if !session.outputs.contains(output), session.canAddOutput(output) {
            output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange]
            output.alwaysDiscardsLateVideoFrames = true
            output.setSampleBufferDelegate(self, queue: frameQueue)
            session.addOutput(output)
        }

        do {
            try dev.lockForConfiguration()
            if let f = pickFormat(dev) { dev.activeFormat = f }
            if dev.isLowLightBoostSupported { dev.automaticallyEnablesLowLightBoostWhenAvailable = false }
            if dev.activeFormat.isVideoHDRSupported {
                dev.automaticallyAdjustsVideoHDREnabled = false
                dev.isVideoHDREnabled = false
            }
            if dev.isGeometricDistortionCorrectionSupported { dev.isGeometricDistortionCorrectionEnabled = false }
            if dev.isSmoothAutoFocusSupported { dev.isSmoothAutoFocusEnabled = false }
            dev.unlockForConfiguration()
        } catch {
            NSLog("[Camera] lockForConfiguration failed: %@", error.localizedDescription)
        }

        if let conn = output.connection(with: .video) {
            if conn.isVideoStabilizationSupported { conn.preferredVideoStabilizationMode = .off }
            if conn.isCameraIntrinsicMatrixDeliverySupported { conn.isCameraIntrinsicMatrixDeliveryEnabled = true }
            // NOTE: deliberately no rotation on the data output: buffers stay sensor-native landscape.
        }

        let f = dev.activeFormat
        let d = CMVideoFormatDescriptionGetDimensions(f.formatDescription)
        let emin = max(0.001, f.minExposureDuration.seconds), emax = max(emin + 0.001, f.maxExposureDuration.seconds)
        let imin = Double(f.minISO), imax = Double(max(f.minISO + 1, f.maxISO))
        DispatchQueue.main.async {
            self.formatText = "\(lens.label) \(d.width)x\(d.height) max \(String(format: "%.2f", emax))s ISO \(Int(imax)) fov \(String(format: "%.1f", f.videoFieldOfView))°"
            self.exposureRange = emin...emax
            self.isoRange = imin...imax
            self.message = nil
        }
        geoLock.lock(); _geo = nil; geoLock.unlock()
    }

    func setExposure(_ seconds: Double, iso: Double) {
        sessionQueue.async { self.applyExposure(seconds, iso: iso) }
    }

    func setFocus(_ pos: Double) {
        sessionQueue.async { self.applyFocus(pos) }
    }

    private func applyExposure(_ seconds: Double, iso: Double) {
        guard let dev = device else { return }
        let f = dev.activeFormat
        let emin = f.minExposureDuration.seconds, emax = f.maxExposureDuration.seconds
        let exp = min(max(seconds, emin), emax)
        let isoV = Float(iso <= 0 ? Double(f.maxISO) : min(max(iso, Double(f.minISO)), Double(f.maxISO)))
        // Frame duration = max(exposure, 1/30), clamped to the format's supported range.
        var minDur = 1.0 / 30.0, maxDur = 1.0 / 30.0
        for r in f.videoSupportedFrameRateRanges {
            minDur = min(minDur, r.minFrameDuration.seconds)
            maxDur = max(maxDur, r.maxFrameDuration.seconds)
        }
        let frameDur = min(max(exp, 1.0 / 30.0, minDur), maxDur)
        do {
            try dev.lockForConfiguration()
            let fd = CMTime(seconds: frameDur, preferredTimescale: 1_000_000)
            // Keep min <= max at every step: widen first in the direction we're moving.
            if fd > dev.activeVideoMaxFrameDuration {
                dev.activeVideoMaxFrameDuration = fd
                dev.activeVideoMinFrameDuration = fd
            } else {
                dev.activeVideoMinFrameDuration = fd
                dev.activeVideoMaxFrameDuration = fd
            }
            let expT = CMTime(seconds: min(exp, frameDur), preferredTimescale: 1_000_000)
            if dev.isExposureModeSupported(.custom) {
                dev.setExposureModeCustom(duration: expT, iso: isoV, completionHandler: nil)
            }
            dev.unlockForConfiguration()
        } catch {
            NSLog("[Camera] exposure config failed: %@", error.localizedDescription)
        }
    }

    private func applyFocus(_ pos: Double) {
        guard let dev = device, dev.isLockingFocusWithCustomLensPositionSupported else { return }
        do {
            try dev.lockForConfiguration()
            dev.setFocusModeLocked(lensPosition: Float(min(max(pos, 0), 1)), completionHandler: nil)
            dev.unlockForConfiguration()
        } catch {
            NSLog("[Camera] focus config failed: %@", error.localizedDescription)
        }
    }

    func requestSaveFrame() {
        saveLock.lock(); lastSaveRequest = true; saveLock.unlock()
    }

    // MARK: - Auto star focus

    /// Sweeps the lens and keeps the position with the most detected stars (tie-break: sharpest).
    @MainActor
    func autoStarFocus(settings: AppSettings) async {
        guard running else { focusSweepStatus = "Camera not running"; return }
        var best: (pos: Double, n: Int, fwhm: Double)?
        let positions = stride(from: 0.70, through: 1.0001, by: 0.02).map { $0 }
        for (i, p) in positions.enumerated() {
            focusSweepStatus = String(format: "Focus sweep %d/%d (lens %.2f)", i + 1, positions.count, p)
            setFocus(p)
            await waitFrames(2)
            let n = lastResult?.focus?.n_stars ?? lastResult?.n_blobs ?? 0
            let fw = lastResult?.focus?.median_fwhm_px ?? 99
            if best == nil || n > best!.n || (n == best!.n && fw < best!.fwhm) { best = (p, n, fw) }
        }
        if let b = best {
            settings.focus = b.pos
            setFocus(b.pos)
            focusSweepStatus = String(format: "Focus locked at %.2f (%d stars, FWHM %.1f px)", b.pos, b.n, b.fwhm)
        }
        try? await Task.sleep(nanoseconds: 4_000_000_000)
        focusSweepStatus = nil
    }

    @MainActor
    private func waitFrames(_ n: Int) async {
        let start = processedFrames
        let deadline = Date().addingTimeInterval(6)
        while processedFrames < start + n + 1 && Date() < deadline {
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
    }

    // MARK: - Frames (frame queue)

    private func intrinsics(_ sb: CMSampleBuffer, width: Int, height: Int) -> (Intrinsics, String) {
        if let att = CMGetAttachment(sb, key: kCMSampleBufferAttachmentKey_CameraIntrinsicMatrix, attachmentModeOut: nil) as? Data,
           att.count >= MemoryLayout<matrix_float3x3>.size {
            let m = att.withUnsafeBytes { $0.loadUnaligned(as: matrix_float3x3.self) }
            let fx = Double(m.columns.0.x), fy = Double(m.columns.1.y)
            let cx = Double(m.columns.2.x), cy = Double(m.columns.2.y)
            // Sanity: principal point near the centre and a plausible focal length, else fall back.
            if fx > 100, fy > 100, abs(cx - Double(width) / 2) < Double(width) * 0.2, abs(cy - Double(height) / 2) < Double(height) * 0.2 {
                return (Intrinsics(fx: fx, fy: fy, cx: cx, cy: cy), "intrinsic matrix")
            }
        }
        let fovDeg = Double(device?.activeFormat.videoFieldOfView ?? 70)
        let fx = (Double(width) / 2) / tan(fovDeg * .pi / 360)
        return (Intrinsics(fx: fx, fy: fx, cx: Double(width) / 2, cy: Double(height) / 2), "fov")
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        guard let pb = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer).seconds   // host clock
        let nowHost = CACurrentMediaTime()
        let unixStart = Date().timeIntervalSince1970 - (nowHost - pts)
        let exp = device?.exposureDuration.seconds ?? 0.1

        CVPixelBufferLockBaseAddress(pb, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pb, .readOnly) }
        guard CVPixelBufferGetPlaneCount(pb) >= 1, let base = CVPixelBufferGetBaseAddressOfPlane(pb, 0) else { return }
        let w = CVPixelBufferGetWidthOfPlane(pb, 0)
        let h = CVPixelBufferGetHeightOfPlane(pb, 0)
        let stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 0)
        let (intr, src) = intrinsics(sampleBuffer, width: w, height: h)
        geoLock.lock(); _geo = Geometry(width: w, height: h, intr: intr, intrSource: src); geoLock.unlock()

        let att = Motion.shared.attitude(at: pts + exp / 2)?.r ?? Motion.fallback
        let meta = FrameMeta(unixTime: unixStart, exposure: exp, width: w, height: h, stride: stride,
                             intr: intr, rEnuDev: att, rowTime: rowTime)
        let luma = base.assumingMemoryBound(to: UInt8.self)
        let (raw, result) = CoreBridge.shared.processFrame(meta, luma: UnsafePointer(luma))

        // Recording
        if let rec = recorder, rec.isRecording {
            saveLock.lock(); let forced = lastSaveRequest; lastSaveRequest = false; saveLock.unlock()
            var pgm: Data?
            if forced || rec.wantsAutoFrame(at: nowHost) {
                pgm = Recorder.copyLuma(luma, width: w, height: h, stride: stride)
            }
            rec.append(meta: meta, rawResult: raw, pgm: pgm, forced: forced)
        } else {
            saveLock.lock(); let forced = lastSaveRequest; lastSaveRequest = false; saveLock.unlock()
            if forced, let rec = recorder {
                rec.saveLoose(Recorder.copyLuma(luma, width: w, height: h, stride: stride), width: w, height: h)
            }
        }

        // FPS
        if lastFrameHost > 0 {
            let dt = pts - lastFrameHost
            if dt > 0 { fpsEMA = fpsEMA == 0 ? 1 / dt : 0.8 * fpsEMA + 0.2 / dt }
        }
        lastFrameHost = pts
        countLock.lock(); processedCount += 1; countLock.unlock()

        let state = result?.state
        if state != lastState {
            lastState = state
            let cb = onStateChange
            DispatchQueue.main.async { cb?(state) }
        }

        // Throttle UI publishing to ~10 Hz.
        if nowHost - uiThrottle >= 0.1 {
            uiThrottle = nowHost
            let fps = fpsEMA
            let iso = Double(device?.iso ?? 0)
            let lp = Double(device?.lensPosition ?? 0)
            let n = processedCount
            DispatchQueue.main.async {
                self.lastResult = result
                self.fps = fps
                self.exposureActual = exp
                self.isoActual = iso
                self.lensPosActual = lp
                self.frameCount = n
            }
        }
    }
}
