// swift-tools-version: 5.9
//
// PremiereAIKit: the SwiftUI app (screens, view model, platform services)
// over the Rust core. The app target in ../project.yml only hosts it.
//
// Build products that must exist first (git-ignored; scripts/build-ios.sh):
//   Generated/premiere_ffi.swift     UniFFI Swift bindings
//   PremiereFFI.xcframework          libpremiere_ffi.a for iOS device + simulator
import PackageDescription

let package = Package(
    name: "PremiereAIKit",
    platforms: [.iOS(.v16)],
    products: [
        .library(name: "PremiereAIKit", targets: ["PremiereAIKit"]),
    ],
    targets: [
        // The compiled Rust core. Its headers expose the Clang module
        // `premiere_ffiFFI` (UniFFI's modulemap renamed to module.modulemap).
        .binaryTarget(name: "premiere_ffiFFI", path: "PremiereFFI.xcframework"),

        // UniFFI generated Swift API (ProjectHandle, ExportSession, ...).
        .target(
            name: "PremiereFFI",
            dependencies: ["premiere_ffiFFI"],
            path: "Generated",
            exclude: ["premiere_ffiFFI.h", "premiere_ffiFFI.modulemap"],
            sources: ["premiere_ffi.swift"],
            linkerSettings: [
                // Used by Rust dependencies (random numbers, TLS roots); static
                // libraries do not carry their link directives into Xcode.
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
            ]
        ),

        .target(
            name: "PremiereAIKit",
            dependencies: ["PremiereFFI"],
            path: "Sources/PremiereAIKit"
        ),
    ]
)
