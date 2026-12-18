import SwiftUI
import UIKit

struct SummaryCard: View {
    let summary: SessionSummary
    let theme: Theme

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Image(systemName: "scope").foregroundStyle(theme.accent)
                Text("LOCK-ON").font(.caption.bold()).foregroundStyle(theme.accent)
                Spacer()
                Text(summary.date.formatted(date: .abbreviated, time: .shortened)).font(.caption).foregroundStyle(theme.dim)
            }
            Text(summary.norad == 0 ? "Sky mode" : summary.name).font(.title2.bold()).foregroundStyle(theme.text)
            if let m = summary.lock?.median_resid_deg, (summary.lock?.tracked ?? 0) > 0 {
                HStack(alignment: .lastTextBaseline) {
                    Text(String(format: "%.2f°", m)).font(.system(size: 64, weight: .heavy, design: .rounded)).foregroundStyle(theme.text)
                    Text("median off").foregroundStyle(theme.dim)
                }
                Text("Measured satellite position vs. its published orbit").font(.caption).foregroundStyle(theme.dim)
            } else {
                Text("No satellite lock this session").font(.headline).foregroundStyle(theme.dim)
            }
            Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 6) {
                if let l = summary.lock {
                    GridRow { stat("Cross-track", l.median_abs_cross_deg.map { String(format: "%.3f°", $0) }); stat("Along-track", l.median_abs_along_deg.map { String(format: "%.3f°", $0) }) }
                    GridRow { stat("Tracked", l.tracked_pct.map { String(format: "%.0f%%", $0) }); stat("Track time", l.track_seconds.map { String(format: "%.0f s", $0) }) }
                }
                GridRow { stat("Stars matched", summary.medianMatched.map { "\($0)" }); stat("Compass error", summary.compassErr.map { String(format: "%.1f°", $0) }) }
                GridRow { stat("Star fit", summary.bestSolveRMS.map { String(format: "%.0f″", $0) }); stat("Frames", "\(summary.framesProcessed)") }
            }
        }
        .padding(20)
        .background(LinearGradient(colors: [Color(white: 0.08), Color.black], startPoint: .top, endPoint: .bottom))
        .clipShape(RoundedRectangle(cornerRadius: 20))
        .overlay(RoundedRectangle(cornerRadius: 20).stroke(theme.accent.opacity(0.4), lineWidth: 1))
    }

    @ViewBuilder private func stat(_ k: String, _ v: String?) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(k).font(.caption2).foregroundStyle(theme.dim)
            Text(v ?? "--").font(.callout.monospaced().bold()).foregroundStyle(theme.text)
        }
    }
}

struct PassSummaryView: View {
    let summary: SessionSummary
    var onDone: () -> Void
    @EnvironmentObject var settings: AppSettings
    @State private var cardImage: Image?
    @State private var cardURL: URL?

    var theme: Theme { Theme(red: settings.redMode) }

    var shareFiles: [URL] {
        guard let d = summary.sessionDir else { return [] }
        return ["meta.json", "frames.jsonl", "summary.json"].map { d.appendingPathComponent($0) }
            .filter { FileManager.default.fileExists(atPath: $0.path) }
    }

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            ScrollView {
                VStack(spacing: 18) {
                    SummaryCard(summary: summary, theme: theme)
                    if let cardURL {
                        ShareLink(item: cardURL) { Label("Share card", systemImage: "square.and.arrow.up") }
                            .buttonStyle(.borderedProminent)
                    }
                    if !shareFiles.isEmpty {
                        ShareLink(items: shareFiles) { Label("Share session data", systemImage: "doc.on.doc") }
                            .buttonStyle(.bordered)
                        Text(summary.sessionDir?.lastPathComponent ?? "").font(.caption.monospaced()).foregroundStyle(theme.dim)
                    }
                    Button("Done") { onDone() }.buttonStyle(.bordered).padding(.top)
                }
                .padding()
            }
        }
        .onAppear(perform: render)
    }

    @MainActor private func render() {
        let r = ImageRenderer(content: SummaryCard(summary: summary, theme: theme).frame(width: 380).padding(10).background(Color.black))
        r.scale = 3
        guard let ui = r.uiImage, let png = ui.pngData() else { return }
        let url = (summary.sessionDir ?? FileManager.default.temporaryDirectory).appendingPathComponent("card.png")
        try? png.write(to: url)
        cardURL = url
    }
}

struct SessionsView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var items: [URL] = []

    var body: some View {
        NavigationStack {
            List {
                if items.isEmpty { Text("No sessions yet.").foregroundStyle(.secondary) }
                ForEach(items, id: \.self) { d in
                    let files = ((try? FileManager.default.contentsOfDirectory(at: d, includingPropertiesForKeys: nil)) ?? [])
                    let pgms = files.filter { $0.pathExtension == "pgm" }.count
                    let summary = (try? Data(contentsOf: d.appendingPathComponent("summary.json")))
                        .flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
                    HStack {
                        VStack(alignment: .leading) {
                            Text(d.lastPathComponent).font(.body.monospaced())
                            Text("\(summary?["name"] as? String ?? "?") · \(pgms) frames saved" +
                                 (((summary?["lock"] as? [String: Any])?["median_resid_deg"] as? Double).map { String(format: " · %.3f°", $0) } ?? ""))
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        ShareLink(items: files.filter { $0.pathExtension != "pgm" }) { Image(systemName: "square.and.arrow.up") }
                    }
                }
                .onDelete { idx in
                    for i in idx { try? FileManager.default.removeItem(at: items[i]) }
                    load()
                }
                Section {
                    Text("Full sessions, including raw .pgm frames, are in the Files app: On My iPhone > Lock-On > sessions. Or connect to the Mac and use Finder > iPhone > Files > Lock-On.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Sessions")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
            .onAppear(perform: load)
        }
    }

    private func load() {
        let d = Recorder.sessionsDir
        items = ((try? FileManager.default.contentsOfDirectory(at: d, includingPropertiesForKeys: nil)) ?? [])
            .filter { $0.hasDirectoryPath }
            .sorted { $0.lastPathComponent > $1.lastPathComponent }
    }
}

struct SettingsView: View {
    @EnvironmentObject var location: LocationStore
    @EnvironmentObject var settings: AppSettings
    @EnvironmentObject var gp: GPStore
    @Environment(\.dismiss) private var dismiss
    @State private var lat = ""
    @State private var lon = ""
    @State private var alt = ""

    var body: some View {
        NavigationStack {
            Form {
                Section("Location") {
                    Text(location.label).font(.caption.monospaced())
                    Toggle("Use manual location", isOn: $location.useManual)
                    TextField("Latitude (e.g. 36.0014)", text: $lat).keyboardType(.numbersAndPunctuation)
                    TextField("Longitude (e.g. -78.9382)", text: $lon).keyboardType(.numbersAndPunctuation)
                    TextField("Altitude m", text: $alt).keyboardType(.numbersAndPunctuation)
                    Button("Save manual location") {
                        if let a = Double(lat), let b = Double(lon) { location.setManual(lat: a, lon: b, alt: Double(alt) ?? 0) }
                    }
                }
                Section("Orbit data") {
                    Text("\(gp.satCount) satellites · \(gp.ageText)")
                    Text(gp.status).font(.caption)
                    Button("Download fresh orbits now") { Task { await gp.refresh(force: true) } }
                    Text("Orbits older than ~3 days drift by kilometres; refresh on Wi-Fi before going out.").font(.caption).foregroundStyle(.secondary)
                }
                Section("Display") {
                    Toggle("Red light mode", isOn: $settings.redMode)
                }
            }
            .navigationTitle("Settings")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
            .onAppear {
                lat = String(format: "%.5f", location.lat); lon = String(format: "%.5f", location.lon); alt = String(format: "%.0f", location.altM)
            }
        }
    }
}

struct HelpView: View {
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        NavigationStack {
            List {
                Section("Before you go") {
                    Text("Open the app on Wi-Fi once so it downloads fresh orbit data.")
                    Text("Check the pass list: pick a visible pass, ideally max elevation above 30°.")
                    Text("Arrive 10 minutes early somewhere dark, away from streetlights.")
                }
                Section("Star lock (do this first)") {
                    Text("Open Sky mode. Use the 1x lens. Brace the phone (car roof, wall, tripod).")
                    Text("Aim at a clear patch of sky 30°+ above the horizon, away from the Moon.")
                    Text("Run Camera > Auto star focus once. Wait for \"Stars ✓\" with 8+ matches.")
                    Text("Note \"Compass off by X°\": that is the error the star tracker removes.")
                }
                Section("Tracking a pass") {
                    Text("Tap the pass. Follow the edge arrow until the dashed circle is on screen.")
                    Text("Hold steady. Stars lock first, then the app confirms a dot is moving with the orbit (about 1 s, CONFIRMING MOTION) before TRACK (you feel a tap).")
                    Text("Keep the satellite inside the frame; move slowly to follow it.")
                    Text("Close with ✕ to see the pass card. Sessions are saved for replay on the Mac.")
                }
                Section("If it isn't working") {
                    Text("No stars matched: lower the shutter to 0.2 s if the phone is moving, raise it to 0.5 s if braced; re-run focus.")
                    Text("Wrong overlay direction: Camera > Reset star calibration, then hold on stars for a few seconds.")
                    Text("Satellite not seen: it may be in Earth's shadow (\"in shadow\" in the header) or too faint for the phone.")
                }
            }
            .navigationTitle("Field test")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
        }
    }
}
