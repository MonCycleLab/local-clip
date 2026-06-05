// swift-tools-version: 5.9
import PackageDescription
import Foundation

// Which Rust build profile to link against. Defaults to debug for normal
// `swift build`; the packaging script sets it to "release".
let rustProfile = ProcessInfo.processInfo.environment["LOCALCLIP_RUST_PROFILE"] ?? "debug"
// Path relative to this Package.swift; `swift build` runs from the package root.
let rustArchive = "../../core/target/\(rustProfile)/liblocalclip_ffi.a"

let package = Package(
    name: "LocalClipMac",
    platforms: [.macOS(.v13)],
    targets: [
        // System library target — exposes the Rust C ABI through a module.map
        // pointing at the hand-written header.
        .systemLibrary(
            name: "CLocalClip",
            path: "Sources/CLocalClip"
        ),
        .executableTarget(
            name: "LocalClipApp",
            dependencies: ["CLocalClip"],
            path: "Sources/LocalClipApp",
            linkerSettings: [
                .unsafeFlags([
                    // Link the static archive explicitly (by path) so the
                    // resulting binary is self-contained — no dylib to bundle
                    // or rpath to fix up.
                    rustArchive,
                    // Frameworks the Rust core's transitive deps reach into:
                    "-framework", "Security",
                    "-framework", "CoreFoundation",
                    "-framework", "SystemConfiguration",
                ]),
            ]
        ),
    ]
)
