import SwiftUI

/// The app shell: brand bar, notice banner, current screen, bottom navigation.
public struct RootView: View {
    @ObservedObject var model: AppModel

    public init(model: AppModel) {
        self.model = model
    }

    public var body: some View {
        VStack(spacing: 0) {
            brandBar
            if let notice = model.notice {
                HStack {
                    Text(notice).font(Obsidian.body(13)).foregroundStyle(Obsidian.onSurface)
                    Spacer()
                    Button { model.dismissNotice() } label: {
                        Image(systemName: "xmark").foregroundStyle(Obsidian.onSurfaceVariant)
                    }
                }
                .padding(12)
                .background(Obsidian.surfaceHigh)
                .task(id: notice) {
                    try? await Task.sleep(nanoseconds: 5_000_000_000)
                    if model.notice == notice { model.dismissNotice() }
                }
            }
            Group {
                switch model.screen {
                case .ingest: IngestView(model: model)
                case .processing: ProcessingView(model: model)
                case .editor: EditorView(model: model)
                case .export: ExportView(model: model)
                case .settings: SettingsView(model: model)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            tabBar
        }
        .background(Obsidian.surface.ignoresSafeArea())
        .preferredColorScheme(.dark)
    }

    private var brandBar: some View {
        HStack {
            Text("PremiereAI")
                .font(Obsidian.headline(20))
                .foregroundStyle(Obsidian.primaryGradient)
            Spacer()
            Text(model.projectName).font(Obsidian.body(13)).foregroundStyle(Obsidian.onSurfaceVariant).lineLimit(1)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(Obsidian.surfaceLow)
    }

    private var tabBar: some View {
        HStack {
            ForEach(Screen.allCases, id: \.self) { screen in
                Button { model.show(screen) } label: {
                    VStack(spacing: 4) {
                        Image(systemName: screen.icon).font(.system(size: 18))
                        Text(screen.title).font(.system(size: 10, weight: .semibold))
                    }
                    .foregroundStyle(model.screen == screen ? Obsidian.primary : Obsidian.onSurfaceVariant)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 8)
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, 8)
        .background(Obsidian.surfaceLow.ignoresSafeArea(edges: .bottom))
    }
}

private extension Screen {
    var title: String {
        switch self {
        case .ingest: return "Ingest"
        case .processing: return "AI Draft"
        case .editor: return "Editor"
        case .export: return "Export"
        case .settings: return "Settings"
        }
    }

    var icon: String {
        switch self {
        case .ingest: return "square.and.arrow.down"
        case .processing: return "sparkles"
        case .editor: return "slider.horizontal.3"
        case .export: return "square.and.arrow.up"
        case .settings: return "gearshape"
        }
    }
}
