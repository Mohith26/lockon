import SwiftUI

@main
struct LockOnApp: App {
    @StateObject private var settings = AppSettings.shared
    @StateObject private var location = LocationStore.shared
    @StateObject private var gp = GPStore.shared

    init() {
        _ = CoreBridge.shared
        Motion.shared.start()
    }

    var body: some Scene {
        WindowGroup {
            PassesView()
                .environmentObject(settings)
                .environmentObject(location)
                .environmentObject(gp)
                .preferredColorScheme(.dark)
                .tint(Theme(red: settings.redMode).accent)
                .onAppear {
                    location.apply()
                    location.start()
                    gp.bootstrap()
                }
        }
    }
}
