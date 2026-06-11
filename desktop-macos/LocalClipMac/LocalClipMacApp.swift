import SwiftUI
import LocalClipKit

@main
struct LocalClipMacApp: App {
    @StateObject private var state: AppState

    init() {
        let provider = MacClipboardProvider()
        let defaultName = Host.current().localizedName ?? "mac"
        _state = StateObject(wrappedValue: AppState(
            clipboard: provider,
            defaultDeviceName: defaultName
        ))
    }

    var body: some Scene {
        // Menu bar extra: stays available even after closing the window. The
        // window itself is opened on demand from "Open LocalClip" — that
        // matches the "no-window-doesn't-mean-quit" expectation of menu-bar
        // utilities. Cmd+Q from anywhere still quits as usual.
        MenuBarExtra("LocalClip", systemImage: "doc.on.clipboard") {
            MenuBarPanel()
                .environmentObject(state)
        }
        .menuBarExtraStyle(.window)
    }
}

/// The panel shown when the user clicks the menu bar icon — same two-pane
/// layout as the standalone window. A separate scene avoids the macOS
/// "popover height is 1 pixel" issue you can hit if you put ContentView
/// directly inside MenuBarExtra.
struct MenuBarPanel: View {
    @EnvironmentObject var state: AppState

    var body: some View {
        ContentView()
            .frame(width: 420, height: 560)
    }
}
