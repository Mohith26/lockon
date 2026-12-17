import CoreMotion
import Foundation
import QuartzCore

/// 100 Hz device attitude as r_enu_dev (row-major, v_enu = R * v_dev), with a timestamped ring buffer
/// so camera frames can fetch the attitude at their mid-exposure time.
final class Motion: @unchecked Sendable {
    static let shared = Motion()

    struct Sample {
        var t: Double          // host clock seconds (same clock as CACurrentMediaTime)
        var r: [Double]        // r_enu_dev, row-major
    }

    private let mgr = CMMotionManager()
    private let queue: OperationQueue = {
        let q = OperationQueue(); q.name = "lockon.motion"; q.maxConcurrentOperationCount = 1; return q
    }()
    private let lock = NSLock()
    private var ring: [Sample] = []
    private let ringCap = 400

    // Convention resolution: does attitude.rotationMatrix map device->ref (A) or ref->device (B, so use transpose)?
    private var votesA = 0
    private var votesB = 0
    private(set) var convention: String = "resolving"   // "M" | "M^T" | "resolving"
    private(set) var referenceFrame: String = "none"
    private(set) var running = false

    var isAvailable: Bool { mgr.isDeviceMotionAvailable }

    func start() {
        guard mgr.isDeviceMotionAvailable, !mgr.isDeviceMotionActive else { return }
        mgr.deviceMotionUpdateInterval = 1.0 / 100.0
        let frames = CMMotionManager.availableAttitudeReferenceFrames()
        let ref: CMAttitudeReferenceFrame
        if frames.contains(.xTrueNorthZVertical) {
            ref = .xTrueNorthZVertical; referenceFrame = "true north"
        } else {
            ref = .xMagneticNorthZVertical; referenceFrame = "magnetic north"
        }
        running = true
        mgr.startDeviceMotionUpdates(using: ref, to: queue) { [weak self] dm, _ in
            guard let self, let dm else { return }
            self.handle(dm)
        }
    }

    func stop() {
        mgr.stopDeviceMotionUpdates()
        running = false
    }

    private static func mul(_ a: [Double], _ v: [Double]) -> [Double] {
        [a[0] * v[0] + a[1] * v[1] + a[2] * v[2],
         a[3] * v[0] + a[4] * v[1] + a[5] * v[2],
         a[6] * v[0] + a[7] * v[1] + a[8] * v[2]]
    }

    private static func transpose(_ m: [Double]) -> [Double] {
        [m[0], m[3], m[6], m[1], m[4], m[7], m[2], m[5], m[8]]
    }

    private static func matmul(_ a: [Double], _ b: [Double]) -> [Double] {
        var r = [Double](repeating: 0, count: 9)
        for i in 0..<3 { for j in 0..<3 {
            r[i * 3 + j] = a[i * 3] * b[j] + a[i * 3 + 1] * b[3 + j] + a[i * 3 + 2] * b[6 + j]
        } }
        return r
    }

    // CoreMotion reference frame is X=North, Y=West, Z=Up. ENU = (-Y, X, Z).
    private static let enuFromRef: [Double] = [0, -1, 0,
                                               1, 0, 0,
                                               0, 0, 1]

    private func handle(_ dm: CMDeviceMotion) {
        let m = dm.attitude.rotationMatrix
        let M: [Double] = [m.m11, m.m12, m.m13, m.m21, m.m22, m.m23, m.m31, m.m32, m.m33]
        let g = [dm.gravity.x, dm.gravity.y, dm.gravity.z]
        let gn = sqrt(g[0] * g[0] + g[1] * g[1] + g[2] * g[2])

        lock.lock()
        if convention == "resolving", gn > 0.5 {
            let gu = g.map { $0 / gn }
            let a = Motion.mul(M, gu)
            let b = Motion.mul(Motion.transpose(M), gu)
            let ea = hypot(hypot(a[0], a[1]), a[2] + 1)
            let eb = hypot(hypot(b[0], b[1]), b[2] + 1)
            if abs(ea - eb) > 0.2 {   // only decisive samples (phone not lying flat)
                if ea < eb { votesA += 1 } else { votesB += 1 }
                if votesA >= 20 && votesA > 3 * votesB { convention = "M"; NSLog("[Motion] convention: rotationMatrix is device->ref (A=%d B=%d)", votesA, votesB) }
                if votesB >= 20 && votesB > 3 * votesA { convention = "M^T"; NSLog("[Motion] convention: rotationMatrix is ref->device (A=%d B=%d)", votesA, votesB) }
            }
        }
        // Until resolved, use the current majority (default to transpose, Apple's documented ref->device form).
        let useA: Bool
        switch convention {
        case "M": useA = true
        case "M^T": useA = false
        default: useA = votesA > votesB
        }
        let devToRef = useA ? M : Motion.transpose(M)
        let r = Motion.matmul(Motion.enuFromRef, devToRef)
        ring.append(Sample(t: dm.timestamp, r: r))
        if ring.count > ringCap { ring.removeFirst(ring.count - ringCap) }
        lock.unlock()
    }

    /// Attitude nearest to the given host time (seconds, CACurrentMediaTime clock).
    func attitude(at hostTime: Double) -> Sample? {
        lock.lock(); defer { lock.unlock() }
        guard !ring.isEmpty else { return nil }
        // Ring is time-ordered: binary search.
        var lo = 0, hi = ring.count - 1
        while lo < hi {
            let mid = (lo + hi) / 2
            if ring[mid].t < hostTime { lo = mid + 1 } else { hi = mid }
        }
        var best = ring[lo]
        if lo > 0, abs(ring[lo - 1].t - hostTime) < abs(best.t - hostTime) { best = ring[lo - 1] }
        return best
    }

    func latest() -> Sample? {
        lock.lock(); defer { lock.unlock() }
        return ring.last
    }

    /// Identity-ish fallback (phone pointing at the horizon north) used when no motion data exists (simulator).
    static let fallback: [Double] = [1, 0, 0, 0, 0, -1, 0, 1, 0]
}
