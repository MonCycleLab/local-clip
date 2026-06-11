import SwiftUI
import UIKit
import LocalClipKit

@main
struct LocalClipiOSApp: App {
    @Environment(\.scenePhase) private var scenePhase

    @StateObject private var state: AppState
    private let provider: iOSClipboardProvider

    init() {
        let provider = iOSClipboardProvider()
        self.provider = provider
        let deviceName = UIDevice.current.name  // e.g. "John's iPhone"

        // App Group identifier: shared between the main app and the Share
        // Extension so both can read the same group code (Keychain Access
        // Group) and queue file (App Group container).
        let appGroup = "group.com.localclip.shared"
        let sharedDefaults = UserDefaults(suiteName: appGroup) ?? .standard

        _state = StateObject(wrappedValue: AppState(
            clipboard: provider,
            defaultDeviceName: deviceName,
            sharedDefaults: sharedDefaults,
            keychainAccessGroup: appGroup
        ))
    }

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(state)
                .onChange(of: scenePhase) { phase in
                    // iOS-16-compatible single-arg onChange. The user came
                    // back to the app — there may be a clip change we missed
                    // while backgrounded, and there may be Share Extension
                    // entries waiting in the App Group queue to be broadcast.
                    if phase == .active {
                        provider.recheck()
                        state.drainSharedQueue()
                    }
                }
        }
    }
}
