import SwiftUI
import UIKit

/// Launch argument `-mode meta`: query only changeCount, types, hasStrings,
/// hasImages. `-mode read`: read `string` (positive control: this is the
/// call that raises "Allow Paste"). The result goes into a label the UI test
/// reads.
@main
struct PasteProbeApp: App {
    var body: some Scene {
        WindowGroup { ProbeView() }
    }
}

struct ProbeView: View {
    @State private var result = "pending"

    var body: some View {
        Text(result)
            .accessibilityIdentifier("result")
            .padding()
            .onAppear(perform: run)
    }

    private func run() {
        let mode = UserDefaults.standard.string(forKey: "mode") ?? "meta"
        let pb = UIPasteboard.general
        if mode == "read" {
            // Off the main thread: the read waits for the prompt.
            DispatchQueue.global().async {
                let s = pb.string
                DispatchQueue.main.async { result = "read=\(s ?? "nil")" }
            }
            return
        }
        let concealed = pb.types.contains("org.nspasteboard.ConcealedType")
        let transient = pb.types.contains("org.nspasteboard.TransientType")
        result = "meta changeCount=\(pb.changeCount) hasStrings=\(pb.hasStrings) "
            + "hasImages=\(pb.hasImages) concealed=\(concealed) transient=\(transient)"
    }
}
