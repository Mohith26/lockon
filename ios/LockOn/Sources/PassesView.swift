import Combine
import SwiftUI

struct TrackTarget: Identifiable, Hashable {
    var norad: Int
    var name: String
    var id: Int { norad }
}

let reason1Norad = 100903

/// Pass-list filters (CelesTrak groups behind each chip).
enum PassFilter: String, CaseIterable, Identifiable {
    case bright, starlink, oneweb, weather, science, amateur, military, recent, everything
    var id: String { rawValue }
    var label: String {
        switch self {
        case .bright: return "Bright"
        case .starlink: return "Starlink"
        case .oneweb: return "OneWeb"
        case .weather: return "Weather"
        case .science: return "Science"
        case .amateur: return "Amateur/CubeSat"
        case .military: return "Military"
        case .recent: return "Recent launches"
        case .everything: return "Everything"
        }
    }
    var groups: [String] {
        switch self {
        case .bright: return ["visual", "stations", "reason", "hubble", "spacemobile"]
        case .starlink: return ["starlink"]
        case .oneweb: return ["oneweb"]
        case .weather: return ["weather", "sarsat"]
        case .science: return ["science", "geodetic", "engineering", "resource", "planet", "spire", "dmc"]
        case .amateur: return ["amateur", "cubesat", "education"]
        case .military: return ["military", "radar"]
        case .recent: return ["last-30-days"]
        case .everything: return []
        }
    }
}

struct PassesView: View {
    @EnvironmentObject var settings: AppSettings
    @EnvironmentObject var location: LocationStore
    @EnvironmentObject var gp: GPStore

    @State private var passes: [Pass] = []
    @State private var reasonPass: Pass?
    @State private var sunEl: Double?
    @State private var loading = false
    @State private var tracking: TrackTarget?
    @State private var showSearch = false
    @State private var showSettings = false
    @State private var showSessions = false
    @State private var showHelp = false
    @State private var now = Date()
    @State private var computedAt = Date.distantPast
    @AppStorage("passFilter") private var filterRaw = PassFilter.bright.rawValue
    @State private var passTotal = 0
    @State private var computeMs: Double?
    @State private var nSats = 0
    @State private var recomputeID = 0
    private var filter: PassFilter { PassFilter(rawValue: filterRaw) ?? .bright }

    private let tick = Timer.publish(every: 30, on: .main, in: .common).autoconnect()
    var theme: Theme { Theme(red: settings.redMode) }

    var shownPasses: [Pass] {
        passes.filter { ($0.set_unix ?? 0) > now.timeIntervalSince1970 }
    }

    private var chips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(PassFilter.allCases) { f in
                    Button { filterRaw = f.rawValue; recompute() } label: {
                        Text(f.label).font(.caption.bold())
                            .padding(.horizontal, 10).padding(.vertical, 6)
                            .background(f == filter ? theme.accent.opacity(0.35) : Color.white.opacity(0.08))
                            .foregroundStyle(f == filter ? theme.accent : theme.text)
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    header
                }
                .listRowBackground(Color.white.opacity(0.04))

                Section {
                    Button { tracking = TrackTarget(norad: 0, name: "Sky mode") } label: {
                        HStack {
                            Image(systemName: "sparkles").foregroundStyle(theme.accent)
                            VStack(alignment: .leading) {
                                Text("Sky mode (star test)").font(.headline).foregroundStyle(theme.text)
                                Text("Point at stars, check the star lock and the compass error").font(.caption).foregroundStyle(theme.dim)
                            }
                            Spacer()
                            Image(systemName: "chevron.right").foregroundStyle(theme.dim)
                        }
                    }
                }
                .listRowBackground(Color.white.opacity(0.04))

                Section("Cowboy Space") {
                    reasonRow
                }
                .listRowBackground(Color.white.opacity(0.04))

                Section {
                    chips
                    if loading {
                        HStack { ProgressView(); Text("Predicting passes for \(filter == .everything ? gp.satCount : nSats) satellites…").font(.caption).foregroundStyle(theme.dim) }
                    } else if passTotal > 0 {
                        Text("\(passTotal) passes from \(nSats) satellites" + (passTotal > passes.count ? " (first \(passes.count) shown)" : "") + (computeMs.map { String(format: " · %.0f ms", $0) } ?? ""))
                            .font(.caption2).foregroundStyle(theme.dim)
                    }
                    if loading && passes.isEmpty {
                        HStack { ProgressView(); Text("Predicting passes…").foregroundStyle(theme.dim) }
                    } else if shownPasses.isEmpty {
                        Text(settings.showAllPasses ? "No passes above 10° in the next 12 h." :
                                "No visible passes in the next 12 h. Visible passes happen in the hours after dusk and before dawn. Toggle \"Show all\" to see every pass.")
                            .font(.callout).foregroundStyle(theme.dim)
                    }
                    ForEach(shownPasses) { p in
                        Button { tracking = TrackTarget(norad: p.norad ?? 0, name: p.name ?? "?") } label: {
                            PassRow(p: p, now: now, theme: theme)
                        }
                    }
                } header: {
                    HStack {
                        Text(settings.showAllPasses ? "All passes (12 h)" : "Visible passes (12 h)")
                        Spacer()
                        Toggle("Show all", isOn: $settings.showAllPasses).labelsHidden()
                        Text("Show all").font(.caption)
                    }
                }
                .listRowBackground(Color.white.opacity(0.04))
            }
            .scrollContentBackground(.hidden)
            .background(Color.black)
            .navigationTitle("Lock-On")
            .toolbar {
                ToolbarItemGroup(placement: .topBarTrailing) {
                    Button { showSearch = true } label: { Image(systemName: "magnifyingglass") }
                    Menu {
                        Button("Sessions", systemImage: "folder") { showSessions = true }
                        Button("Location & settings", systemImage: "gearshape") { showSettings = true }
                        Button("Field-test checklist", systemImage: "checklist") { showHelp = true }
                        Button("Refresh orbit data", systemImage: "arrow.clockwise") { Task { await gp.refresh(force: true) } }
                        Toggle("Red light mode", isOn: $settings.redMode)
                    } label: { Image(systemName: "ellipsis.circle") }
                }
            }
            .refreshable { await gp.refresh(force: false); recompute() }
            .sheet(isPresented: $showSearch) {
                SatelliteSearchView { t in showSearch = false; tracking = t }.withStores(settings, location, gp)
            }
            .sheet(isPresented: $showSettings) { SettingsView().withStores(settings, location, gp) }
            .sheet(isPresented: $showSessions) { SessionsView() }
            .sheet(isPresented: $showHelp) { HelpView() }
            .fullScreenCover(item: $tracking, onDismiss: { recompute() }) { t in
                TrackingView(target: t).withStores(settings, location, gp)
            }
        }
        .onAppear { recompute() }
        .onChange(of: gp.generation) { _, _ in recompute() }
        .onChange(of: settings.showAllPasses) { _, _ in recompute() }
        .onChange(of: location.lat) { _, _ in recompute() }
        .onReceive(tick) { d in
            now = d
            if d.timeIntervalSince(computedAt) > 600 && tracking == nil { recompute() }
            updateSun()
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Image(systemName: "location.fill").font(.caption)
                Text(location.label).font(.caption.monospaced())
            }
            HStack {
                Image(systemName: "globe").font(.caption)
                Text("\(gp.satCount) satellites · \(gp.ageText) · \(gp.status)").font(.caption)
                if gp.refreshing { ProgressView().scaleEffect(0.6); Text(gp.refreshProgress).font(.caption2) }
            }
            HStack {
                Image(systemName: "sun.max").font(.caption)
                if let s = sunEl {
                    Text(String(format: "Sun %.0f° · %@", s, s < -12 ? "dark sky" : s < -6 ? "twilight (bright stars only)" : s < 0 ? "dusk/dawn" : "daytime")).font(.caption)
                } else { Text("Sun: --").font(.caption) }
            }
        }
        .foregroundStyle(theme.dim)
    }

    private var reasonRow: some View {
        Button { tracking = TrackTarget(norad: reason1Norad, name: "REASON-1") } label: {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack {
                        Text("REASON-1").font(.headline).foregroundStyle(theme.text)
                        Text("COWBOY SPACE").font(.caption2.bold()).padding(.horizontal, 6).padding(.vertical, 2)
                            .background(theme.accent.opacity(0.25)).clipShape(Capsule()).foregroundStyle(theme.accent)
                    }
                    if let p = reasonPass {
                        Text("Next pass \(Fmt.dayClock(p.rise_unix)) · max \(Fmt.deg(p.max_el, 0)) · \(Fmt.compass(p.rise_az))→\(Fmt.compass(p.set_az))")
                            .font(.caption).foregroundStyle(theme.dim)
                        Text(p.visible == true ? "Sunlit against a dark sky: try to see it" : "Not sunlit in a dark sky: position only")
                            .font(.caption2).foregroundStyle(p.visible == true ? .green : theme.dim)
                    } else {
                        Text(gp.knownNorads.contains(reason1Norad) ? "No pass above 0° in the next 48 h" : "Not in the orbit data yet (refresh)")
                            .font(.caption).foregroundStyle(theme.dim)
                    }
                }
                Spacer()
                Image(systemName: "scope").foregroundStyle(theme.accent)
            }
        }
    }

    private func updateSun() {
        let g = CoreBridge.shared.guide(unixTime: Date().timeIntervalSince1970, rEnuDev: Motion.fallback,
                                        width: 1920, height: 1440, intr: Intrinsics(fx: 1500, fy: 1500, cx: 960, cy: 720))
        sunEl = g?.sun_el
    }

    private func recompute() {
        // Never compute while tracking: the core is shared and the camera loop needs it.
        guard tracking == nil else { return }
        computedAt = Date()
        loading = true
        recomputeID += 1
        let myID = recomputeID
        let start = Date().timeIntervalSince1970 - 600
        var f: [String: Any] = ["visible_only": !settings.showAllPasses, "max_results": 300]
        if !filter.groups.isEmpty { f["groups"] = filter.groups }
        let filterDict = f
        Task.detached(priority: .userInitiated) {
            let res = CoreBridge.shared.passesFiltered(start: start, hours: 12, minEl: 10, filter: filterDict)
            let r1 = CoreBridge.shared.passesFiltered(start: start, hours: 48, minEl: 0, filter: ["norads": [reason1Norad]])?.passes ?? []
            let nowT = Date().timeIntervalSince1970
            await MainActor.run {
                guard myID == recomputeID else { return }   // a newer request superseded this one
                passes = (res?.passes ?? []).sorted { ($0.rise_unix ?? 0) < ($1.rise_unix ?? 0) }
                passTotal = res?.total ?? passes.count
                nSats = res?.n_satellites ?? 0
                computeMs = res?.compute_ms
                reasonPass = r1.first { ($0.set_unix ?? 0) > nowT }
                loading = false
                updateSun()
            }
        }
    }
}

struct PassRow: View {
    let p: Pass
    let now: Date
    let theme: Theme

    var body: some View {
        let t = now.timeIntervalSince1970
        let inProgress = (p.rise_unix ?? 0) <= t && t <= (p.set_unix ?? 0)
        HStack {
            VStack(alignment: .leading, spacing: 3) {
                HStack {
                    Text(p.name ?? "?").font(.headline).foregroundStyle(theme.text).lineLimit(1)
                    if inProgress {
                        Text("NOW").font(.caption2.bold()).padding(.horizontal, 5).background(Color.green.opacity(0.3)).clipShape(Capsule())
                    }
                }
                Text("\(Fmt.clock(p.rise_unix)) · max \(Fmt.deg(p.max_el, 0)) · \(Fmt.dur(p.duration)) · \(Fmt.compass(p.rise_az))→\(Fmt.compass(p.set_az))")
                    .font(.caption).foregroundStyle(theme.dim)
            }
            Spacer()
            VStack(alignment: .trailing) {
                if let m = p.est_mag { Text(String(format: "mag %.1f", m)).font(.caption.monospaced()).foregroundStyle(theme.text) }
                Text(inProgress ? "in progress" : "in " + Fmt.dur((p.rise_unix ?? t) - t)).font(.caption2).foregroundStyle(theme.dim)
            }
        }
    }
}

struct SatelliteSearchView: View {
    var onPick: (TrackTarget) -> Void
    @EnvironmentObject var gp: GPStore
    @State private var q = ""
    @State private var lookingUp = false
    @State private var lookupError: String?
    @Environment(\.dismiss) private var dismiss

    private var results: [SatInfo] {
        let t = q.trimmingCharacters(in: .whitespaces)
        if t.isEmpty {
            // default view: the bright, well-known objects
            return gp.allSats.filter { ($0.groups ?? []).contains { ["stations", "reason", "hubble", "spacemobile"].contains($0) } }
        }
        return Array(gp.allSats.lazy.filter { ($0.name ?? "").localizedCaseInsensitiveContains(t) || "\($0.norad ?? 0)" == t || "\($0.norad ?? 0)".hasPrefix(t) }.prefix(300))
    }

    private var numericQuery: Int? {
        let t = q.trimmingCharacters(in: .whitespaces)
        guard !t.isEmpty, t.allSatisfy(\.isNumber) else { return nil }
        return Int(t)
    }

    var body: some View {
        NavigationStack {
            List {
                if let id = numericQuery, !gp.knownNorads.contains(id) {
                    Section {
                        Button {
                            lookingUp = true; lookupError = nil
                            Task {
                                let name = await gp.lookup(norad: id)
                                lookingUp = false
                                if let name { onPick(TrackTarget(norad: id, name: name)) }
                                else { lookupError = "NORAD \(id) not found on CelesTrak (or offline)." }
                            }
                        } label: {
                            HStack {
                                Image(systemName: "icloud.and.arrow.down")
                                Text("Look up NORAD \(id) on CelesTrak")
                                if lookingUp { Spacer(); ProgressView() }
                            }
                        }
                        if let e = lookupError { Text(e).font(.caption).foregroundStyle(.secondary) }
                    }
                }
                Section(q.isEmpty ? "Stations & highlights · \(gp.allSats.count) loaded" : "Matches") {
                    ForEach(results) { s in
                        Button { onPick(TrackTarget(norad: s.norad ?? 0, name: s.name ?? "?")) } label: {
                            HStack {
                                VStack(alignment: .leading) {
                                    Text(s.name ?? "?")
                                    if let g = s.groups, !g.isEmpty { Text(g.joined(separator: " · ")).font(.caption2).foregroundStyle(.secondary) }
                                }
                                Spacer()
                                Text("\(s.norad ?? 0)").font(.caption.monospaced()).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
            .searchable(text: $q, prompt: "Name or NORAD id")
            .navigationTitle("Satellites")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
        }
    }
}

extension View {
    /// Sheets and covers get the shared stores explicitly (don't rely on environment inheritance).
    func withStores(_ s: AppSettings, _ l: LocationStore, _ g: GPStore) -> some View {
        self.environmentObject(s).environmentObject(l).environmentObject(g)
    }
}
