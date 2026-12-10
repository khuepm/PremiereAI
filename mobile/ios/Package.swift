// swift-tools-version: 5.9
//
// SKELETON: not compiled in CI (needs macOS + Xcode). See docs/mobile.md.
//
// Prerequisites (both are git-ignored build products):
//   scripts/gen-bindings.sh                -> Generated/premiere_ffi.swift (+ header, modulemap)
//   docs/mobile.md "Build the XCFramework" -> PremiereFFI.xcframework
import PackageDescription

let package = Package(
    name: "PremiereAI",
    platforms: [.iOS(.v16), .macOS(.v13)],
    products: [
        .library(name: "PremiereAIKit", targets: ["PremiereAIKit"]),
    ],
    targets: [
        // The compiled Rust core. The XCFramework's headers must expose the
        // Clang module `premiere_ffiFFI` (Generated/premiere_ffiFFI.modulemap,
        // renamed to module.modulemap).
        .binaryTarget(name: "premiere_ffiFFI", path: "PremiereFFI.xcframework"),

        // UniFFI generated Swift API (ProjectHandle, FfiClip, ...).
        .target(
            name: "PremiereFFI",
            dependencies: ["premiere_ffiFFI"],
            path: "Generated",
            exclude: ["premiere_ffiFFI.h", "premiere_ffiFFI.modulemap"],
            sources: ["premiere_ffi.swift"]
        ),

        // Hand written SwiftUI: theme, view model, timeline view.
        .target(
            name: "PremiereAIKit",
            dependencies: ["PremiereFFI"],
            path: "Sources/PremiereAIKit"
        ),
    ]
)
