import PremiereFFI
import SwiftUI

/// AI Processing: progress ring, stage cards, decisions, log, cancel.
struct ProcessingView: View {
    @ObservedObject var model: AppModel

    var body: some View {
        ScrollView {
            VStack(spacing: 20) {
                if let job = model.draft {
                    content(job)
                } else {
                    Text("No AI draft is running.").foregroundStyle(Obsidian.onSurfaceVariant)
                    GradientButton(title: "Create AI Draft", systemImage: "sparkles", enabled: !model.visualAssets.isEmpty) {
                        model.startDraft()
                    }
                }
            }
            .padding(24)
        }
    }

    @ViewBuilder
    private func content(_ job: JobState) -> some View {
        ProgressRing(fraction: job.fraction, running: job.running)
        Text(title(job))
            .font(Obsidian.headline(26)).foregroundStyle(Obsidian.onSurface).multilineTextAlignment(.center)
        Text(subtitle(job))
            .font(Obsidian.body(15))
            .foregroundStyle(job.error != nil && job.error != "Cancelled" ? Obsidian.error : Obsidian.onSurfaceVariant)
            .multilineTextAlignment(.center)
        HStack(spacing: 12) {
            StatusCard(label: "Director", value: stageLabel(job))
            StatusCard(label: "Beat sync", value: model.music.isEmpty ? "No music" : "Unavailable")
        }
        if !model.decisions.isEmpty {
            TonalCard {
                VStack(alignment: .leading, spacing: 6) {
                    SectionLabel("Decisions")
                    ForEach(Array(model.decisions.enumerated()), id: \.offset) { _, d in
                        Text("\(d.optionId) · \(d.decidedBy)").font(Obsidian.body()).foregroundStyle(Obsidian.onSurface)
                        if !d.rationale.isEmpty {
                            Text(d.rationale).font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                        }
                    }
                }
            }
        }
        if !job.log.isEmpty {
            TonalCard(color: Obsidian.surfaceLow) {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(Array(job.log.suffix(8).enumerated()), id: \.offset) { _, line in
                        Text(line).font(Obsidian.body(12)).foregroundStyle(Obsidian.onSurfaceVariant)
                    }
                }
            }
        }
        if job.running {
            GlassButton(title: "Cancel Processing", systemImage: "xmark") { model.cancelDraft() }
        } else if job.error == nil {
            GradientButton(title: "Open Editor", systemImage: "slider.horizontal.3") { model.show(.editor) }
        } else {
            HStack(spacing: 12) {
                GlassButton(title: "Back") { model.show(.ingest) }
                GradientButton(title: "Try again", systemImage: "arrow.clockwise") { model.startDraft() }
            }
        }
    }

    private func title(_ job: JobState) -> String {
        if let error = job.error { return error == "Cancelled" ? "Draft cancelled" : "The draft failed" }
        if job.finished { return "Your draft is ready" }
        return "AI is analyzing \(model.visualAssets.count) clips\u{2026}"
    }

    private func subtitle(_ job: JobState) -> String {
        if let error = job.error, error != "Cancelled" { return error }
        return job.message.isEmpty ? "Choosing the best moments and the pacing." : job.message
    }

    private func stageLabel(_ job: JobState) -> String {
        if job.finished { return "Done" }
        return job.stage.isEmpty ? "Starting" : job.stage.prefix(1).uppercased() + job.stage.dropFirst()
    }
}

private struct StatusCard: View {
    let label: String
    let value: String

    var body: some View {
        TonalCard(color: Obsidian.surfaceLow) {
            VStack(alignment: .leading, spacing: 4) {
                SectionLabel(label)
                Text(value).font(Obsidian.headline(16)).foregroundStyle(Obsidian.secondary)
            }
        }
    }
}

private struct ProgressRing: View {
    let fraction: Double
    let running: Bool

    var body: some View {
        ZStack {
            Circle().stroke(Obsidian.surfaceHighest, lineWidth: 10)
            Circle()
                .trim(from: 0, to: max(0.02, min(fraction, 1)))
                .stroke(Obsidian.progressGradient, style: StrokeStyle(lineWidth: 10, lineCap: .round))
                .rotationEffect(.degrees(-90))
                .animation(.easeOut(duration: 0.3), value: fraction)
            VStack(spacing: 2) {
                Text("\(Int(fraction * 100))%").font(Obsidian.headline(34)).foregroundStyle(Obsidian.onSurface)
                SectionLabel(running ? "Processing" : "Complete", color: Obsidian.primary)
            }
        }
        .frame(width: 180, height: 180)
        .padding(.top, 12)
    }
}
