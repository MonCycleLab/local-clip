import SwiftUI
import UIKit
import LocalClipKit

/// Plan §5.1 / §6: node and sync only while active; on background the node
/// shuts down inside a background task so its service is withdrawn.
@main
struct LocalClipiOSApp: App {
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var controller: PhoneController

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
            PhoneRootView()
                .environmentObject(controller)
                .environmentObject(controller.engine)
        }
        .onChange(of: scenePhase) { _, phase in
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
