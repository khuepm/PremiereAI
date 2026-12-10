import PremiereFFI
import SwiftUI

/// Settings: LLM provider and keys, creativity, Jev decision service.
/// Stored by the Rust `ConfigStore` (owner-only file in Application Support).
struct SettingsView: View {
    @ObservedObject var model: AppModel
    @State private var c: FfiConfig?

    var body: some View {
        let config = Binding<FfiConfig>(get: { c ?? model.config }, set: { c = $0 })
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text("AI Engine").font(Obsidian.headline(24)).foregroundStyle(Obsidian.onSurface)
                TonalCard {
                    VStack(alignment: .leading, spacing: 12) {
                        SectionLabel("Language model")
                        HStack(spacing: 8) {
                            Pill(title: "Claude", selected: config.wrappedValue.provider == .anthropic) {
                                config.wrappedValue.provider = .anthropic
                            }
                            Pill(title: "ChatGPT", selected: config.wrappedValue.provider == .openAi) {
                                config.wrappedValue.provider = .openAi
                            }
                        }
                        SecretField(label: "Anthropic API key", text: config.anthropicApiKey)
                        ObsidianField(label: "Claude model", text: config.anthropicModel)
                        SecretField(label: "OpenAI API key", text: config.openaiApiKey)
                        ObsidianField(label: "ChatGPT model", text: config.openaiModel)
                        ObsidianField(label: "Image model (overlays)", text: config.openaiImageModel)
                        SectionLabel("Creativity \(Int(config.wrappedValue.creativity * 100))%")
                        Slider(value: Binding(get: { Double(config.wrappedValue.creativity) },
                                              set: { config.wrappedValue.creativity = Float($0) }),
                               in: 0...1)
                            .tint(Obsidian.primary)
                    }
                }
                TonalCard {
                    VStack(alignment: .leading, spacing: 12) {
                        Toggle(isOn: config.jevEnabled) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Jev decisions").font(Obsidian.headline(16)).foregroundStyle(Obsidian.onSurface)
                                Text("Ask the Jev service at each creative fork; the LLM and a local heuristic are the fallbacks.")
                                    .font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                            }
                        }
                        .tint(Obsidian.primaryDim)
                        ObsidianField(label: "Jev URL (https://\u{2026})", text: config.jevEndpoint)
                        SecretField(label: "Jev token", text: config.jevApiToken)
                    }
                }
                GradientButton(title: "Save settings", systemImage: "checkmark",
                               enabled: c != nil && c != model.config) {
                    if let c { model.saveConfig(c) }
                    c = nil
                }
                Text("Keys are stored in this app's private storage (owner-only file) and are only sent to the provider you choose.")
                    .font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                Text("\(coreVersion()) \u{00B7} FFmpeg \(ffmpegAvailable() ? "available" : "not used on mobile")")
                    .font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
            }
            .padding(16)
        }
    }
}

private struct SecretField: View {
    let label: String
    @Binding var text: String
    @State private var visible = false

    var body: some View {
        HStack(alignment: .bottom, spacing: 8) {
            ObsidianField(label: label, text: $text, secure: !visible)
            Button { visible.toggle() } label: {
                Image(systemName: visible ? "eye.slash" : "eye")
                    .foregroundStyle(visible ? Obsidian.primary : Obsidian.onSurfaceVariant)
                    .frame(width: 40, height: 44)
            }
            .accessibilityLabel(visible ? "Hide" : "Show")
        }
    }
}
