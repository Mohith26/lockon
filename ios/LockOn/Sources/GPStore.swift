import Foundation

/// Orbit data (CelesTrak GP / OMM JSON). Bundled snapshot first, then a cached or fresh download.
/// CelesTrak asks clients not to refetch the same data more than every 2 hours; we honour that.
@MainActor
final class GPStore: ObservableObject {
    static let shared = GPStore()

    @Published var satCount = 0
    @Published var newestEpoch: Date?
    @Published var lastFetch: Date?
    @Published var status = "bundled snapshot"
    @Published var refreshing = false
    @Published var generation = 0   // bumps when data changes, so views recompute passes

    private let groups = [
        "https://celestrak.org/NORAD/elements/gp.php?GROUP=visual&FORMAT=json",
        "https://celestrak.org/NORAD/elements/gp.php?GROUP=stations&FORMAT=json",
        "https://celestrak.org/NORAD/elements/gp.php?NAME=REASON&FORMAT=json",
    ]
    private let minInterval: TimeInterval = 2 * 3600

    private var docs: URL { FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0] }
    private var cacheURL: URL { docs.appendingPathComponent("gp_cache.json") }

    /// The merged JSON array currently loaded (copied into each recorded session).
    private(set) var mergedJSON = "[]"
    private var merged: [Int: [String: Any]] = [:]

    func bootstrap() {
        if let url = Bundle.main.url(forResource: "gp", withExtension: "json"),
           let s = try? String(contentsOf: url, encoding: .utf8) {
            ingest(s)
        }
        if let s = try? String(contentsOf: cacheURL, encoding: .utf8) {
            ingest(s)
            if let attrs = try? FileManager.default.attributesOfItem(atPath: cacheURL.path),
               let d = attrs[.modificationDate] as? Date {
                lastFetch = d
                status = "cached download"
            }
        }
        Task { await refresh(force: false) }
    }

    private func ingest(_ json: String) {
        let n = CoreBridge.shared.loadGP(json)
        if n >= 0 { satCount = n }
        if let data = json.data(using: .utf8),
           let arr = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]] {
            for o in arr {
                guard let id = o["NORAD_CAT_ID"] as? Int else { continue }
                if let old = merged[id], let e0 = old["EPOCH"] as? String, let e1 = o["EPOCH"] as? String, e0 > e1 { continue }
                merged[id] = o
            }
            if let d = try? JSONSerialization.data(withJSONObject: Array(merged.values)),
               let s = String(data: d, encoding: .utf8) { mergedJSON = s }
            let iso = ISO8601DateFormatter()
            iso.formatOptions = [.withFullDate, .withTime, .withColonSeparatorInTime, .withDashSeparatorInDate]
            let epochs = merged.values.compactMap { ($0["EPOCH"] as? String).flatMap { iso.date(from: String($0.prefix(19))) } }
            newestEpoch = epochs.max()
        }
        generation += 1
    }

    func refresh(force: Bool) async {
        if !force, let lf = lastFetch, Date().timeIntervalSince(lf) < minInterval { return }
        refreshing = true
        defer { refreshing = false }
        var payloads: [String] = []
        for g in groups {
            guard let url = URL(string: g) else { continue }
            var req = URLRequest(url: url, timeoutInterval: 20)
            req.setValue("LockOn-iOS/0.1", forHTTPHeaderField: "User-Agent")
            if let (data, resp) = try? await URLSession.shared.data(for: req),
               (resp as? HTTPURLResponse)?.statusCode == 200,
               let s = String(data: data, encoding: .utf8), s.hasPrefix("[") {
                payloads.append(s)
            }
        }
        guard !payloads.isEmpty else {
            status = lastFetch == nil ? "bundled snapshot (offline)" : "cached (offline)"
            return
        }
        for p in payloads { ingest(p) }
        try? mergedJSON.write(to: cacheURL, atomically: true, encoding: .utf8)
        lastFetch = Date()
        status = "downloaded \(payloads.count)/\(groups.count) groups"
    }

    var ageText: String {
        guard let e = newestEpoch else { return "orbit data: ?" }
        let h = Date().timeIntervalSince(e) / 3600
        if h < 48 { return String(format: "orbits %.0fh old", h) }
        return String(format: "orbits %.0f days old", h / 24)
    }
}
