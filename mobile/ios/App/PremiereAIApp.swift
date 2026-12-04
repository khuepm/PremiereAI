import PremiereAIKit
import SwiftUI

/// SKELETON app entry point. Add this file to an iOS App target in Xcode that
/// depends on the `PremiereAIKit` product of this package (see docs/mobile.md).
@main
struct PremiereAIApp: App {
    @StateObject private var model = ProjectViewModel(name: "Project Alpha")

    var body: some Scene {
        WindowGroup {
            TimelineView(model: model)
                .preferredColorScheme(.dark)
        }
    }
}
