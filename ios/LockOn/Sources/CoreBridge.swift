import Foundation

/// Swift wrapper over the Rust core (lockon.h). The core holds its own mutex, so calls are safe from any thread.
final class CoreBridge: @unchecked Sendable {
    static let shared = CoreBridge()

    private let core: OpaquePointer?
    private let catalog: Data  // kept alive for the life of the core

    var isValid: Bool { core != nil }

    private init() {
        var data = Data()
        if let url = Bundle.main.url(forResource: "catalog", withExtension: "bin"),
           let d = try? Data(contentsOf: url) {
            data = d
        }
        catalog = data
        core = catalog.withUnsafeBytes { raw -> OpaquePointer? in
            let p = raw.bindMemory(to: UInt8.self).baseAddress
            return lo_core_new(p, raw.count)
        }
    }

    deinit { if let core { lo_core_free(core) } }

    private func take(_ p: UnsafeMutablePointer<CChar>?) -> String {
        guard let p else { return "" }
        let s = String(cString: p)
        lo_string_free(p)
        return s
    }

    func setObserver(lat: Double, lon: Double, altM: Double) {
        guard let core else { return }
        lo_set_observer(core, lat, lon, altM)
    }

    @discardableResult
    func loadGP(_ json: String) -> Int {
        guard let core else { return -1 }
        return Int(json.withCString { lo_load_gp_json(core, $0) })
    }

    func satellites() -> [SatInfo] {
        guard let core else { return [] }
        return JSON.decode([SatInfo].self, take(lo_satellites_json(core))) ?? []
    }

    func passes(start: Double, hours: Double, minEl: Double, norad: Int = 0) -> PassesResult? {
        guard let core else { return nil }
        return JSON.decode(PassesResult.self, take(lo_passes_json(core, start, hours, minEl, Int32(norad))))
    }

    @discardableResult
    /// Load a CelesTrak payload, tagging every object with `group`. Returns total satellites loaded (-1 on error).
    func loadGPGroup(_ json: String, group: String) -> Int {
        guard let core else { return -1 }
        return Int(json.withCString { j in group.withCString { g in lo_load_gp_json_group(core, j, g) } })
    }

    func groups() -> [GroupCount] {
        guard let core else { return [] }
        return JSON.decode([GroupCount].self, take(lo_groups_json(core))) ?? []
    }

    /// filter: {"groups":[..],"norads":[..],"visible_only":bool,"max_results":n}
    func passesFiltered(start: Double, hours: Double, minEl: Double, filter: [String: Any]) -> PassesResult? {
        guard let core else { return nil }
        let data = (try? JSONSerialization.data(withJSONObject: filter)) ?? Data("{}".utf8)
        let f = String(data: data, encoding: .utf8) ?? "{}"
        return JSON.decode(PassesResult.self, f.withCString { take(lo_passes_filtered_json(core, start, hours, minEl, $0)) })
    }

    func setTarget(_ norad: Int) -> Bool {
        guard let core else { return false }
        return lo_set_target(core, Int32(norad)) == 0
    }

    func resetTracking() {
        guard let core else { return }
        lo_reset_tracking(core)
    }

    @discardableResult
    func configure(_ json: String) -> String {
        guard let core else { return "{}" }
        return json.withCString { take(lo_configure(core, $0)) }
    }

    func guide(unixTime: Double, rEnuDev: [Double], width: Int, height: Int, intr: Intrinsics) -> GuideResult? {
        guard let core, rEnuDev.count == 9 else { return nil }
        let s = rEnuDev.withUnsafeBufferPointer { buf in
            take(lo_guide_json(core, unixTime, buf.baseAddress, UInt32(width), UInt32(height),
                               intr.fx, intr.fy, intr.cx, intr.cy))
        }
        return JSON.decode(GuideResult.self, s)
    }

    /// Returns the raw JSON string (for the recorder) plus its decoded form.
    func processFrame(_ f: FrameMeta, luma: UnsafePointer<UInt8>) -> (raw: String, result: FrameResult?) {
        guard let core else { return ("{}", nil) }
        let r = f.rEnuDev
        var lf = LoFrame()
        lf.unix_time = f.unixTime
        lf.exposure_s = f.exposure
        lf.width = UInt32(f.width)
        lf.height = UInt32(f.height)
        lf.stride = UInt32(f.stride)
        lf.fx = f.intr.fx
        lf.fy = f.intr.fy
        lf.cx = f.intr.cx
        lf.cy = f.intr.cy
        lf.r_enu_dev = (r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], r[8])
        lf.row_time_s = f.rowTime
        let raw = withUnsafePointer(to: &lf) { take(lo_process_frame_json(core, $0, luma)) }
        return (raw, JSON.decode(FrameResult.self, raw))
    }
}

struct Intrinsics: Equatable {
    var fx: Double
    var fy: Double
    var cx: Double
    var cy: Double
}

/// Everything the core needs about one frame except the pixels.
struct FrameMeta {
    var unixTime: Double
    var exposure: Double
    var width: Int
    var height: Int
    var stride: Int
    var intr: Intrinsics
    var rEnuDev: [Double]
    var rowTime: Double

    var jsonObject: [String: Any] {
        [
            "unix_time": unixTime, "exposure_s": exposure,
            "width": width, "height": height, "stride": stride,
            "fx": intr.fx, "fy": intr.fy, "cx": intr.cx, "cy": intr.cy,
            "r_enu_dev": rEnuDev, "row_time_s": rowTime,
        ]
    }
}
