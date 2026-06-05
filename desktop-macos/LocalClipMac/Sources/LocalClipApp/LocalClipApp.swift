import SwiftUI

@main
struct LocalClipApp: App {
    @StateObject private var state = AppState()

    var body: some Scene {
        WindowGroup("LocalClip") {
            ContentView()
                .environmentObject(state)
        }
        .windowResizability(.contentSize)
    }
}
