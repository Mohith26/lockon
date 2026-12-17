import Foundation
import SwiftUI

enum Lens: String, CaseIterable, Identifiable {
    case wide, tele
    var id: String { rawValue }
    var label: String { self == .wide ? "1x" : "5x" }
}

/// Persisted user settings shared by camera, overlay and recorder.
@MainActor
final class AppSettings: ObservableObject {
    static let shared = AppSettings()
    private let ud = UserDefaults.standard

    @Published var lens: Lens { didSet { ud.set(lens.rawValue, forKey: "cam.lens") } }
    @Published var exposure: Double { didSet { ud.set(exposure, forKey: "cam.exposure") } }
    /// 0 = use the format's maximum ISO.
    @Published var iso: Double { didSet { ud.set(iso, forKey: "cam.iso") } }
    @Published var focusWide: Double { didSet { ud.set(focusWide, forKey: "cam.focus.wide") } }
    @Published var focusTele: Double { didSet { ud.set(focusTele, forKey: "cam.focus.tele") } }
    @Published var rowTimeUs: Double { didSet { ud.set(rowTimeUs, forKey: "cam.rowtime_us") } }
    @Published var record: Bool { didSet { ud.set(record, forKey: "rec.on") } }
    @Published var redMode: Bool { didSet { ud.set(redMode, forKey: "ui.red") } }
    @Published var showAllPasses: Bool { didSet { ud.set(showAllPasses, forKey: "ui.allpasses") } }
    @Published var showBlobs: Bool { didSet { ud.set(showBlobs, forKey: "ui.blobs") } }

    init() {
        lens = Lens(rawValue: ud.string(forKey: "cam.lens") ?? "") ?? .wide
        exposure = ud.object(forKey: "cam.exposure") as? Double ?? 0.25
        iso = ud.object(forKey: "cam.iso") as? Double ?? 0
        focusWide = ud.object(forKey: "cam.focus.wide") as? Double ?? 1.0
        focusTele = ud.object(forKey: "cam.focus.tele") as? Double ?? 1.0
        rowTimeUs = ud.object(forKey: "cam.rowtime_us") as? Double ?? 0
        record = ud.object(forKey: "rec.on") as? Bool ?? true
        redMode = ud.bool(forKey: "ui.red")
        showAllPasses = ud.bool(forKey: "ui.allpasses")
        showBlobs = ud.object(forKey: "ui.blobs") as? Bool ?? true
    }

    var focus: Double {
        get { lens == .wide ? focusWide : focusTele }
        set { if lens == .wide { focusWide = newValue } else { focusTele = newValue } }
    }
}

/// Colour palette; "red light mode" keeps night-adapted eyes dark-adapted.
struct Theme {
    let red: Bool
    var accent: Color { red ? Color(red: 1, green: 0.15, blue: 0.1) : Color(red: 1, green: 0.55, blue: 0.1) }
    var target: Color { red ? Color(red: 1, green: 0.3, blue: 0.2) : Color(red: 0.2, green: 0.9, blue: 1) }
    var star: Color { red ? Color(red: 0.8, green: 0.1, blue: 0.1) : Color(red: 0.3, green: 1, blue: 0.4) }
    var text: Color { red ? Color(red: 1, green: 0.3, blue: 0.25) : .white }
    var dim: Color { red ? Color(red: 0.6, green: 0.12, blue: 0.1) : Color.white.opacity(0.6) }
    var panel: Color { Color.black.opacity(0.55) }

    func stateColor(_ s: String?) -> Color {
        if red { return accent }
        switch s ?? "" {
        case "TRACK": return .green
        case "ACQUIRE": return .yellow
        case "SEARCH": return Color(red: 0.2, green: 0.8, blue: 1)
        case "LOST": return .red
        default: return .gray
        }
    }
}
