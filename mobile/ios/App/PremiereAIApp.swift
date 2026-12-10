import PremiereAIKit
import SwiftUI

/// The app target only hosts the kit (mobile/ios/Kit); see project.yml.
@main
struct PremiereAIApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                .preferredColorScheme(.dark)
        }
    }
}
