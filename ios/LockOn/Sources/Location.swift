import CoreLocation
import Foundation

/// When-in-use GPS fix, persisted so the app still works with no signal. Manual override in Settings.
@MainActor
final class LocationStore: NSObject, ObservableObject, CLLocationManagerDelegate {
    static let shared = LocationStore()

    @Published var lat: Double
    @Published var lon: Double
    @Published var altM: Double
    @Published var accuracyM: Double?
    @Published var source: String      // "gps" | "saved" | "manual" | "default"
    @Published var authorized = false
    @Published var useManual: Bool { didSet { UserDefaults.standard.set(useManual, forKey: "loc.manual"); apply() } }

    private let mgr = CLLocationManager()
    private let ud = UserDefaults.standard

    override init() {
        if ud.object(forKey: "loc.lat") != nil {
            lat = ud.double(forKey: "loc.lat"); lon = ud.double(forKey: "loc.lon"); altM = ud.double(forKey: "loc.alt")
            source = "saved"
        } else {
            // Durham, NC until the first fix arrives.
            lat = 36.0014; lon = -78.9382; altM = 100; source = "default"
        }
        useManual = ud.bool(forKey: "loc.manual")
        super.init()
        mgr.delegate = self
        mgr.desiredAccuracy = kCLLocationAccuracyBest
        mgr.distanceFilter = 50
        if useManual { source = "manual" }
        apply()
    }

    func start() {
        mgr.requestWhenInUseAuthorization()
        mgr.startUpdatingLocation()
    }

    func setManual(lat: Double, lon: Double, alt: Double) {
        self.lat = lat; self.lon = lon; self.altM = alt
        useManual = true
        source = "manual"
        save()
        apply()
    }

    private func save() {
        ud.set(lat, forKey: "loc.lat"); ud.set(lon, forKey: "loc.lon"); ud.set(altM, forKey: "loc.alt")
    }

    func apply() {
        CoreBridge.shared.setObserver(lat: lat, lon: lon, altM: altM)
    }

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        let st = manager.authorizationStatus
        Task { @MainActor in
            self.authorized = (st == .authorizedWhenInUse || st == .authorizedAlways)
            if self.authorized { self.mgr.startUpdatingLocation() }
        }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        guard let l = locations.last, l.horizontalAccuracy >= 0 else { return }
        Task { @MainActor in
            guard !self.useManual else { return }
            self.lat = l.coordinate.latitude
            self.lon = l.coordinate.longitude
            self.altM = l.verticalAccuracy >= 0 ? l.altitude : self.altM
            self.accuracyM = l.horizontalAccuracy
            self.source = "gps"
            self.save()
            self.apply()
        }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
        NSLog("[Location] %@", error.localizedDescription)
    }

    var label: String {
        String(format: "%.3f, %.3f", lat, lon) + " · " + source + (accuracyM.map { String(format: " ±%.0fm", $0) } ?? "")
    }
}
