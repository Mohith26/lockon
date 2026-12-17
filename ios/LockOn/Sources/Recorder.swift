import Foundation
import UIKit

/// Writes a session folder (docs/API.md "Session recording") that `lockon-replay` can re-run on the Mac.
final class Recorder: @unchecked Sendable {
    static var sessionsDir: URL {
        let d = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].appendingPathComponent("sessions")
        try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        return d
    }

    private let ioQueue = DispatchQueue(label: "lockon.recorder", qos: .utility)
    private let lock = NSLock()
    private var handle: FileHandle?
    private(set) var dir: URL?
    private var _recording = false
    private var lastAutoFrame: Double = 0
    private var pgmCount = 0
    private var frameIndex = 0
    let autoFrameInterval: Double = 5
    let maxPGM = 150

    var isRecording: Bool { lock.lock(); defer { lock.unlock() }; return _recording }
    var savedFrames: Int { lock.lock(); defer { lock.unlock() }; return pgmCount }

    func start(targetNorad: Int, targetName: String?, lens: Lens, lat: Double, lon: Double, alt: Double, gpJSON: String) {
        stop()
        let f = DateFormatter(); f.dateFormat = "yyyyMMdd-HHmmss"
        let d = Recorder.sessionsDir.appendingPathComponent(f.string(from: Date()))
        try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        var sys = utsname(); uname(&sys)
        let model = withUnsafePointer(to: &sys.machine) {
            $0.withMemoryRebound(to: CChar.self, capacity: 1) { String(cString: $0) }
        }
        let meta: [String: Any] = [
            "app_version": Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0",
            "device": model,
            "lens": lens.rawValue,
            "observer": ["lat": lat, "lon": lon, "alt_m": alt],
            "target_norad": targetNorad,
            "target_name": targetName ?? "",
            "gp_json_file": "gp.json",
            "started_unix": Date().timeIntervalSince1970,
        ]
        if let md = try? JSONSerialization.data(withJSONObject: meta, options: [.prettyPrinted, .sortedKeys]) {
            try? md.write(to: d.appendingPathComponent("meta.json"))
        }
        try? gpJSON.write(to: d.appendingPathComponent("gp.json"), atomically: true, encoding: .utf8)
        let fu = d.appendingPathComponent("frames.jsonl")
        FileManager.default.createFile(atPath: fu.path, contents: nil)
        lock.lock()
        handle = try? FileHandle(forWritingTo: fu)
        dir = d
        _recording = true
        pgmCount = 0
        frameIndex = 0
        lastAutoFrame = 0
        lock.unlock()
    }

    func stop() {
        lock.lock()
        let h = handle
        handle = nil
        _recording = false
        lock.unlock()
        ioQueue.sync { try? h?.close() }
    }

    /// Called on the frame queue; decides whether this frame's pixels should be kept.
    func wantsAutoFrame(at host: Double) -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard _recording, pgmCount < maxPGM, host - lastAutoFrame >= autoFrameInterval else { return false }
        lastAutoFrame = host
        return true
    }

    static func copyLuma(_ p: UnsafeMutablePointer<UInt8>, width: Int, height: Int, stride: Int) -> Data {
        var d = Data(count: width * height)
        d.withUnsafeMutableBytes { dst in
            guard let db = dst.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return }
            for y in 0..<height { memcpy(db + y * width, p + y * stride, width) }
        }
        return d
    }

    private static func pgmData(_ luma: Data, width: Int, height: Int) -> Data {
        var d = Data("P5\n\(width) \(height)\n255\n".utf8)
        d.append(luma)
        return d
    }

    func append(meta: FrameMeta, rawResult: String, pgm: Data?, forced: Bool) {
        lock.lock()
        guard _recording, let h = handle, let d = dir else { lock.unlock(); return }
        let idx = frameIndex
        frameIndex += 1
        var pgmName: String?
        if let pgm, forced || pgmCount < maxPGM {
            pgmName = String(format: "f_%06d.pgm", idx)
            pgmCount += 1
            let url = d.appendingPathComponent(pgmName!)
            let w = meta.width, hh = meta.height
            ioQueue.async { try? Recorder.pgmData(pgm, width: w, height: hh).write(to: url) }
        }
        lock.unlock()

        let frameJSON = (try? JSONSerialization.data(withJSONObject: meta.jsonObject)).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        let result = rawResult.isEmpty ? "null" : rawResult
        let pgmField = pgmName.map { "\"\($0)\"" } ?? "null"
        let line = "{\"frame\":\(frameJSON),\"pgm\":\(pgmField),\"result\":\(result)}\n"
        ioQueue.async { try? h.write(contentsOf: Data(line.utf8)) }
    }

    /// "Save frame" when not recording: drop a PGM into sessions/loose/.
    func saveLoose(_ luma: Data, width: Int, height: Int) {
        let d = Recorder.sessionsDir.appendingPathComponent("loose")
        try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        let f = DateFormatter(); f.dateFormat = "yyyyMMdd-HHmmss-SSS"
        let url = d.appendingPathComponent("f_\(f.string(from: Date())).pgm")
        ioQueue.async { try? Recorder.pgmData(luma, width: width, height: height).write(to: url) }
    }

    /// Writes a summary.json at the end of a session (used by the summary card and the sessions list).
    func writeSummary(_ obj: [String: Any]) {
        guard let d = dir, let data = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys]) else { return }
        ioQueue.async { try? data.write(to: d.appendingPathComponent("summary.json")) }
    }
}
