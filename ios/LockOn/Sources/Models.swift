import Foundation

// Codable mirrors of docs/API.md. Every field is optional so a missing/renamed key never crashes the app.

struct AzEl: Codable, Hashable {
    var az: Double?
    var el: Double?
}

struct Observer: Codable, Hashable {
    var lat: Double?
    var lon: Double?
    var alt_m: Double?
}

struct Pass: Codable, Identifiable, Hashable {
    var norad: Int?
    var name: String?
    var rise_unix: Double?
    var rise_az: Double?
    var max_unix: Double?
    var max_el: Double?
    var max_az: Double?
    var set_unix: Double?
    var set_az: Double?
    var visible: Bool?
    var vis_start_unix: Double?
    var vis_end_unix: Double?
    var est_mag: Double?
    var groups: [String]?

    var id: String { "\(norad ?? 0)-\(Int(rise_unix ?? 0))" }
    var duration: Double { max(0, (set_unix ?? 0) - (rise_unix ?? 0)) }
}

struct PassesResult: Codable {
    var observer: Observer?
    var passes: [Pass]?
    var error: String?
    var total: Int?
    var n_satellites: Int?
    var compute_ms: Double?
}

struct GroupCount: Codable, Hashable {
    var group: String?
    var count: Int?
}

struct SatInfo: Codable, Identifiable, Hashable {
    var norad: Int?
    var name: String?
    var epoch: String?
    var groups: [String]?
    var id: Int { norad ?? 0 }
}

struct NextPass: Codable, Hashable {
    var rise_unix: Double?
    var max_el: Double?
    var max_unix: Double?
}

struct GuideTarget: Codable, Hashable {
    var norad: Int?
    var name: String?
    var az: Double?
    var el: Double?
    var range_km: Double?
    var sunlit: Bool?
    var visible: Bool?
    var in_front: Bool?
    var on_image: Bool?
    var px: Double?
    var py: Double?
    var off_deg: Double?
    var rate_deg_s: Double?
}

struct StarLabel: Codable, Hashable {
    var px: Double?
    var py: Double?
    var name: String?
    var mag: Double?
}

struct GuideResult: Codable {
    var t: Double?
    var attitude_source: String?
    var compass_err_deg: Double?
    var heading_err_deg: Double?
    var boresight: AzEl?
    var sun_el: Double?
    var state: String?
    var target: GuideTarget?
    var next_pass: NextPass?
    var labels: [StarLabel]?
    var error: String?
}

struct Blob: Codable, Hashable {
    var px: Double?
    var py: Double?
    var flux: Double?
    var fwhm: Double?
}

struct FocusInfo: Codable, Hashable {
    var n_stars: Int?
    var median_fwhm_px: Double?
    var background: Double?
    var noise: Double?
}

struct SolveInfo: Codable, Hashable {
    var ok: Bool?
    var method: String?
    var matched: Int?
    var rms_arcsec: Double?
    var boresight_az: Double?
    var boresight_el: Double?
    var roll_deg: Double?
    var fov_x_deg: Double?
    var k1: Double?
}

struct MatchedStar: Codable, Hashable {
    var px: Double?
    var py: Double?
    var name: String?
    var mag: Double?
    var hip: Int?
}

struct FrameTarget: Codable, Hashable {
    var norad: Int?
    var name: String?
    var az: Double?
    var el: Double?
    var sunlit: Bool?
    var pred_px: Double?
    var pred_py: Double?
    var on_image: Bool?
    var found: Bool?
    var obs_px: Double?
    var obs_py: Double?
    var resid_deg: Double?
    var cross_deg: Double?
    var along_deg: Double?
    var search_radius_px: Double?
    /// acquisition progress (multi-frame motion gate): candidates in the window, best hypothesis' consistent
    /// detections (lock needs >= 4), and whether a candidate is held because it has not moved in the image
    var candidates: Int?
    var acq_hits: Int?
    var acq_held_pixel: Bool?
}

struct LockStats: Codable, Hashable {
    var frames: Int?
    var tracked: Int?
    var tracked_pct: Double?
    var median_resid_deg: Double?
    var median_abs_cross_deg: Double?
    var median_abs_along_deg: Double?
    var track_seconds: Double?
}

struct FrameResult: Codable {
    var t: Double?
    var proc_ms: Double?
    var n_blobs: Int?
    var blobs: [Blob]?
    var focus: FocusInfo?
    var solve: SolveInfo?
    var matched_stars: [MatchedStar]?
    var compass_err_deg: Double?
    var heading_err_deg: Double?
    var dev_cam: String?
    var state: String?
    var target: FrameTarget?
    var lock: LockStats?
    var error: String?
}

enum JSON {
    static let decoder = JSONDecoder()
    static func decode<T: Decodable>(_ type: T.Type, _ s: String) -> T? {
        guard let d = s.data(using: .utf8) else { return nil }
        return try? decoder.decode(type, from: d)
    }
}

enum Fmt {
    static func compass(_ az: Double?) -> String {
        guard let az else { return "?" }
        let dirs = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"]
        let i = Int(((az.truncatingRemainder(dividingBy: 360) + 360 + 22.5).truncatingRemainder(dividingBy: 360)) / 45)
        return dirs[max(0, min(7, i))]
    }
    static let time: DateFormatter = {
        let f = DateFormatter(); f.dateFormat = "h:mm:ss a"; return f
    }()
    static let shortTime: DateFormatter = {
        let f = DateFormatter(); f.dateFormat = "EEE h:mm a"; return f
    }()
    static func clock(_ unix: Double?) -> String {
        guard let unix else { return "--" }
        return time.string(from: Date(timeIntervalSince1970: unix))
    }
    static func dayClock(_ unix: Double?) -> String {
        guard let unix else { return "--" }
        return shortTime.string(from: Date(timeIntervalSince1970: unix))
    }
    static func dur(_ s: Double) -> String {
        let s = Int(max(0, s))
        if s >= 3600 { return "\(s / 3600)h \((s % 3600) / 60)m" }
        return String(format: "%d:%02d", s / 60, s % 60)
    }
    static func deg(_ d: Double?, _ digits: Int = 1) -> String {
        guard let d, d.isFinite else { return "--" }
        return String(format: "%.\(digits)f°", d)
    }
}
