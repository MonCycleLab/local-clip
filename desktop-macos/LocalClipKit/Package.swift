// swift-tools-version: 5.9
import PackageDescription

// Shared LocalClipKit Swift package — used by both LocalClip-macOS and
// LocalClip-iOS (and indirectly by LocalClip-Share). Contains the Rust core
// FFI wrapper, the AppState state machine, models, and SwiftUI views — the
// pieces that don't depend on platform-specific pasteboard APIs.
//
// Platform-specific bits (NSPasteboard on macOS, UIPasteboard on iOS) live in
// each app target and conform to LocalClipKit's `ClipboardProvider` protocol.
let package = Package(
    name: "LocalClipKit",
    platforms: [
        .macOS(.v13),
        .iOS(.v17),
    ],
    products: [
        .library(name: "LocalClipKit", targets: ["LocalClipKit"]),
    ],
    targets: [
        // The Rust core, shipped as a precompiled xcframework with three
        // slices (macOS universal / iOS arm64 / iOS Simulator universal).
        .binaryTarget(
            name: "CLocalClip",
            path: "../vendor/LocalClipCore.xcframework"
        ),
        .target(
            name: "LocalClipKit",
            dependencies: ["CLocalClip"],
            path: "Sources/LocalClipKit"
        ),
        // Phone sync logic over fakes and two in-process core nodes
        // (scripts/run_ios_tests.sh runs them on an iOS simulator).
        .testTarget(
            name: "LocalClipKitTests",
            dependencies: ["LocalClipKit"],
            path: "Tests/LocalClipKitTests"
        ),
    ]
)
