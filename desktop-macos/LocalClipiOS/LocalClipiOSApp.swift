import SwiftUI
import UIKit
import LocalClipKit

/// Plan §5.1 / §6: node and sync only while active; on background the node
/// shuts down inside a background task so its service is withdrawn.
@main
struct LocalClipiOSApp: App {
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var controller: PhoneController

    /// UI tests drive fixed state instead of the controller (debug builds only).
    private static var uiTest: Bool {
        #if DEBUG
        return UITestFixture.scenario != nil
        #else
        return false
        #endif
    }

    @ViewBuilder private var root: some View {
        #if DEBUG
        if let scenario = UITestFixture.scenario {
            FixtureRoot(model: FixtureModel(scenario))
        } else {
            live
        }
        #else
        live
        #endif
    }

    private var live: some View {
        PhoneRootView()
            .environmentObject(controller)
            .environmentObject(controller.engine)
    }

    init() {
        LocalClipCore.initLogging()
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        _controller = StateObject(wrappedValue: PhoneController(
            pasteboard: SystemPasteboard(),
            deviceName: UIDevice.current.name,
            appVersion: version
        ))
    }

    var body: some Scene {
        WindowGroup {
            root
        }
        .onChange(of: scenePhase) { _, phase in
            guard !Self.uiTest else { return }
            switch phase {
            case .active:
                controller.enterForeground()
            case .background:
                var task = UIBackgroundTaskIdentifier.invalid
                task = UIApplication.shared.beginBackgroundTask(withName: "localclip.shutdown") {
                    UIApplication.shared.endBackgroundTask(task)
                }
                controller.enterBackground {
                    DispatchQueue.main.async { UIApplication.shared.endBackgroundTask(task) }
                }
            default:
                break
            }
        }
    }
}
