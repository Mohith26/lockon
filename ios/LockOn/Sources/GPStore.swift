import Foundation

/// Orbit data (CelesTrak GP / OMM JSON), organised in groups.
/// Load order: bundled snapshot (all groups, tagged with LOCKON_GROUPS) -> per-group caches -> per-group downloads.
/// CelesTrak asks clients not to refetch the same data more than every 2 hours: each group has its own 2 h cache,
/// and groups are fetched sequentially with a pause between them.
@MainActor
final class GPStore: ObservableObject {
    static let shared = GPStore()

    struct Source { let group: String; let query: String }
    /// Low-orbit groups only (GEO/MEO groups don't make passes or are too faint for a phone).
    static let sources: [Source] = [
        "visual", "stations", "starlink", "oneweb", "iridium-NEXT", "planet", "spire", "weather", "resource",
        "science", "geodetic", "engineering", "education", "amateur", "cubesat", "last-30-days", "military",
        "radar", "sarsat", "dmc", "tdrss",
    ].map { Source(group: $0, query: "GROUP=\($0)") } + [
        Source(group: "reason", query: "NAME=REASON"),
        Source(group: "spacemobile", query: "NAME=SPACEMOBILE"),
        Source(group: "hubble", query: "CATNR=20580"),
    ]

    @Published var satCount = 0
    @Published var groupCounts: [GroupCount] = []
    @Published var allSats: [SatInfo] = []
    @Published var knownNorads: Set<Int> = []
    @Published var newestEpoch: Date?
    @Published var lastFetch: Date?
    @Published var status = "loading…"
    @Published var refreshing = false
    @Published var refreshProgress = ""
    @Published var generation = 0   // bumps when data changes, so views recompute passes

    private let minInterval: TimeInterval = 2 * 3600
    private var docs: URL { FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0] }
    private var cacheDir: URL {
        let d = docs.appendingPathComponent("gp", isDirectory: true)
        try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        return d
    }
    private func cacheURL(_ group: String) -> URL { cacheDir.appendingPathComponent("\(group).json") }

    /// Files whose objects are loaded (bundle first); used to copy the target's elements into session recordings.
    private var sourceFiles: [URL] = []

    func bootstrap() {
        Task {
            let bundle = Bundle.main.url(forResource: "gp", withExtension: "json")
            let caches = ((try? FileManager.default.contentsOfDirectory(at: cacheDir, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [])
                .filter { $0.pathExtension == "json" }
            let n = await Task.detached(priority: .userInitiated) { () -> Int in
                var n = -1
                if let b = bundle, let s = try? String(contentsOf: b, encoding: .utf8) {
                    n = CoreBridge.shared.loadGP(s)
                }
                for u in caches {
                    let g = u.deletingPathExtension().lastPathComponent
                    if let s = try? String(contentsOf: u, encoding: .utf8) {
                        n = CoreBridge.shared.loadGPGroup(s, group: g.hasPrefix("lookup_") ? "lookup" : g)
                    }
                }
                return n
            }.value
            sourceFiles = (bundle.map { [$0] } ?? []) + caches
            let dates = caches.compactMap { (try? $0.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate }
            lastFetch = dates.max()
            status = caches.isEmpty ? "bundled snapshot" : "cached (\(caches.count) groups)"
            await didLoad(n)
            await refresh(force: false)
        }
    }

    private func didLoad(_ n: Int) async {
        if n >= 0 { satCount = n }
        let (sats, groups) = await Task.detached(priority: .utility) {
            (CoreBridge.shared.satellites(), CoreBridge.shared.groups())
        }.value
        allSats = sats.sorted { ($0.name ?? "") < ($1.name ?? "") }
        knownNorads = Set(sats.compactMap { $0.norad })
        groupCounts = groups
        let iso = ISO8601DateFormatter()
        iso.formatOptions = [.withFullDate, .withTime, .withColonSeparatorInTime, .withDashSeparatorInDate]
        // the newest epoch of a few well-tracked objects is a good proxy for data age
        let ref = sats.filter { [25544, 48274, 100903].contains($0.norad ?? 0) }.compactMap { $0.epoch }
        newestEpoch = (ref.isEmpty ? Array(sats.prefix(200)).compactMap { $0.epoch } : ref)
            .compactMap { iso.date(from: String($0.prefix(19)) + "Z") ?? iso.date(from: String($0.prefix(19))) }.max()
        generation += 1
    }

    private func fetch(_ query: String) async -> String? {
        guard let url = URL(string: "https://celestrak.org/NORAD/elements/gp.php?\(query)&FORMAT=json") else { return nil }
        var req = URLRequest(url: url, timeoutInterval: 30)
        req.setValue("LockOn-iOS/0.2", forHTTPHeaderField: "User-Agent")
        guard let (data, resp) = try? await URLSession.shared.data(for: req),
              (resp as? HTTPURLResponse)?.statusCode == 200,
              let s = String(data: data, encoding: .utf8), s.hasPrefix("[") else { return nil }
        return s
    }

    private func cacheAge(_ group: String) -> TimeInterval {
        let u = cacheURL(group)
        guard let d = (try? u.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate else { return .infinity }
        return Date().timeIntervalSince(d)
    }

    /// Sequential, failure-tolerant refresh of every group whose cache is older than 2 h (or all, if forced,
    /// still never more often than every 2 h per group, per CelesTrak's request).
    func refresh(force: Bool) async {
        guard !refreshing else { return }
        refreshing = true
        defer { refreshing = false; refreshProgress = "" }
        var ok = 0, failed: [String] = [], skipped = 0
        var n = -1
        for (i, src) in Self.sources.enumerated() {
            let age = cacheAge(src.group)
            if age < minInterval && !(force && age > 15 * 60) { skipped += 1; continue }
            refreshProgress = "\(i + 1)/\(Self.sources.count) \(src.group)"
            guard let s = await fetch(src.query) else { failed.append(src.group); continue }
            let url = cacheURL(src.group)
            try? s.write(to: url, atomically: true, encoding: .utf8)
            if !sourceFiles.contains(url) { sourceFiles.append(url) }
            n = await Task.detached(priority: .utility) { CoreBridge.shared.loadGPGroup(s, group: src.group) }.value
            ok += 1
            try? await Task.sleep(nanoseconds: 700_000_000)
        }
        if ok > 0 {
            lastFetch = Date()
            await didLoad(n)
        }
        if ok == 0 && skipped == 0 {
            status = lastFetch == nil ? "bundled snapshot (offline)" : "cached (offline)"
        } else {
            status = "updated \(ok), fresh \(skipped)" + (failed.isEmpty ? "" : ", failed \(failed.count)")
        }
        if !failed.isEmpty { NSLog("[GPStore] fetch failed for: %@", failed.joined(separator: ", ")) }
    }

    /// Fetch one object by NORAD catalog number and load it. Returns its name if found.
    func lookup(norad: Int) async -> String? {
        if knownNorads.contains(norad) { return allSats.first { $0.norad == norad }?.name }
        guard let s = await fetch("CATNR=\(norad)") else { return nil }
        let url = cacheDir.appendingPathComponent("lookup_\(norad).json")
        try? s.write(to: url, atomically: true, encoding: .utf8)
        sourceFiles.append(url)
        let n = await Task.detached { CoreBridge.shared.loadGPGroup(s, group: "lookup") }.value
        await didLoad(n)
        guard knownNorads.contains(norad) else { return nil }
        return allSats.first { $0.norad == norad }?.name
    }

    /// JSON array with the newest elements of one object (for session recordings / replay on the Mac).
    /// Extracts the flat OMM object by string search instead of parsing multi-MB files.
    func sessionJSON(norad: Int) -> String {
        guard norad != 0 else { return "[]" }
        var best: (epoch: String, obj: String)?
        for u in sourceFiles {
            guard let s = try? String(contentsOf: u, encoding: .utf8) else { continue }
            var searchRange = s.startIndex..<s.endIndex
            while let r = s.range(of: "\"NORAD_CAT_ID\":\\s*\(norad)[,}\\s]", options: .regularExpression, range: searchRange) {
                searchRange = r.upperBound..<s.endIndex
                guard let open = s.range(of: "{", options: .backwards, range: s.startIndex..<r.lowerBound),
                      let close = s.range(of: "}", range: r.lowerBound..<s.endIndex) else { break }
                let obj = String(s[open.lowerBound..<close.upperBound])
                let epoch = obj.range(of: "\"EPOCH\":\\s*\"[^\"]+\"", options: .regularExpression).map { String(obj[$0]) } ?? ""
                if best == nil || epoch > best!.epoch { best = (epoch, obj) }
            }
        }
        return best.map { "[\($0.obj)]" } ?? "[]"
    }

    var ageText: String {
        guard let e = newestEpoch else { return "orbit data: ?" }
        let h = Date().timeIntervalSince(e) / 3600
        if h < 48 { return String(format: "orbits %.0fh old", h) }
        return String(format: "orbits %.0f days old", h / 24)
    }
}
