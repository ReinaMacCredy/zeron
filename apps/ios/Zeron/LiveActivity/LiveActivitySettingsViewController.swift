import SwiftUI
import UIKit

final class LiveActivitySettingsViewController: SettingsListViewController {
    private let preview = UICollectionView.CellRegistration<SettingsCardCell, SettingsRow> { cell, _, _ in
        cell.contentConfiguration = UIHostingConfiguration { LiveActivityPreview(prefs: LiveActivityPrefs.current) }
            .margins(.all, 16)    }

    init() {
        super.init(nibName: nil, bundle: nil)
        title = "Live Activity"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        reload()
    }

    override func ownCell(for row: SettingsRow, at path: IndexPath) -> UICollectionViewCell? {
        row.id == "preview" ? list.dequeueConfiguredReusableCell(using: preview, for: path, item: row) : nil
    }

    private func reload() {
        let p = LiveActivityPrefs.current
        let off = !p.enabled
        show([
            SettingsSection(id: "preview", header: "Preview", rows: [
                SettingsRow(id: "preview", title: "Preview", accessory: .none, payload: "\(p.enabled)-\(p.mode)-\(p.trailing)-\(p.showStep)"),
            ]),
            SettingsSection(id: "enabled", footer: "Running sessions on the Dynamic Island and Lock Screen.", rows: [
                SettingsRow(id: "enabled", title: "Live Activity", accessory: .toggle(p.enabled)),
            ]),
            SettingsSection(id: "show", header: "Show", footer: "Current step shows what each session is doing now.", rows: [
                SettingsRow(id: "mode", title: "Layout", accessory: .menu(["Grouped", "Per session"], LiveActivityPrefs.Mode.allCases.firstIndex(of: p.mode) ?? 0), disabled: off),
                SettingsRow(id: "which", title: "Sessions", accessory: .menu(["All", "Pinned", "Asks"], LiveActivityPrefs.Which.allCases.firstIndex(of: p.which) ?? 0), disabled: off),
                SettingsRow(id: "trailing", title: "Island right", accessory: .menu(["Count", "Clock", "State"], SessionActivityTrailing.allCases.firstIndex(of: p.trailing) ?? 0), disabled: off),
                SettingsRow(id: "showStep", title: "Current step", accessory: .toggle(p.showStep), disabled: off),
            ]),
            SettingsSection(id: "alerts", header: "Lock Screen and alerts", footer: "Hidden titles show project and branch instead.", rows: [
                SettingsRow(id: "lockHide", title: "Hide titles when locked", accessory: .toggle(p.lockHide), disabled: off),
                SettingsRow(id: "alertAsk", title: "Expand when a session needs you", accessory: .toggle(p.alertAsk), disabled: off),
            ]),
            SettingsSection(id: "done", header: "When done", footer: "iOS ends a Live Activity after 8 hours; Zeron starts a new one the next time you open it. Live Activities for Zeron can also be turned off in iOS Settings.", rows: [
                SettingsRow(id: "endAfter", title: "Keep showing", accessory: .menu(["No", "15 min", "1 hour"], LiveActivityPrefs.EndAfter.allCases.firstIndex(of: p.endAfter) ?? 0), disabled: off),
            ]),
        ])
    }

    override func toggled(_ id: String, _ on: Bool) {
        var p = LiveActivityPrefs.current
        switch id {
        case "enabled": p.enabled = on
        case "showStep": p.showStep = on
        case "lockHide": p.lockHide = on
        case "alertAsk": p.alertAsk = on
        default: return
        }
        LiveActivityPrefs.current = p
        reload()
    }

    override func picked(_ id: String, _ index: Int) {
        var p = LiveActivityPrefs.current
        switch id {
        case "mode": p.mode = LiveActivityPrefs.Mode.allCases[index]
        case "which": p.which = LiveActivityPrefs.Which.allCases[index]
        case "trailing": p.trailing = SessionActivityTrailing.allCases[index]
        case "endAfter": p.endAfter = LiveActivityPrefs.EndAfter.allCases[index]
        default: return
        }
        LiveActivityPrefs.current = p
        reload()
    }
}

private struct LiveActivityPreview: View {
    let prefs: LiveActivityPrefs

    var body: some View {
        let attributes = prefs.attributes(chatId: prefs.mode == .grouped ? nil : "preview")
        let state = sample
        VStack(spacing: 12) {
            SessionIslandCompact(state: state, attributes: attributes)
                .background(Color.black, in: Capsule())
            SessionIslandExpanded(state: state, attributes: attributes)
                .background(Color.black, in: RoundedRectangle(cornerRadius: 36, style: .continuous))
        }
        .foregroundStyle(.white)
        .environment(\.colorScheme, .dark)
        .frame(maxWidth: .infinity)
        .opacity(prefs.enabled ? 1 : 0.4)
        .allowsHitTesting(false)
    }

    private var sample: SessionActivityAttributes.ContentState {
        let now = Date().timeIntervalSince1970
        let rows = [
            SessionActivityRow(id: "b", title: "Live Activity", project: "zeron", branch: "ios-island", state: .asking, since: now - 95, step: "Allow edit to edge/src?"),
            SessionActivityRow(id: "preview", title: "Fix sync retry", project: "zeron", branch: "main", state: .working, since: now - 312, step: "Running the edge tests"),
            SessionActivityRow(id: "c", title: "Release notes", project: "site", branch: nil, state: .done, since: nil, step: nil),
        ]
        if prefs.mode == .session {
            return .init(rows: [rows[1]], running: 1, asking: 0)
        }
        return .init(rows: rows, running: 1, asking: 1)
    }
}

private struct SessionIslandCompact: View {
    let state: SessionActivityAttributes.ContentState
    let attributes: SessionActivityAttributes

    var body: some View {
        HStack(spacing: 0) {
            SessionCompactLeading(state: state)
            Spacer(minLength: 126)
            SessionCompactTrailing(state: state, attributes: attributes)
        }
        .padding(.horizontal, 12)
        .frame(width: 218, height: 37)
    }
}

private struct SessionIslandExpanded: View {
    let state: SessionActivityAttributes.ContentState
    let attributes: SessionActivityAttributes

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 0) {
                SessionExpandedLeading(state: state, attributes: attributes)
                Spacer(minLength: 12)
                SessionExpandedTrailing(state: state, attributes: attributes)
            }
            .frame(height: 26)
            SessionExpandedBody(state: state, attributes: attributes)
        }
        .padding(EdgeInsets(top: 8, leading: 22, bottom: 18, trailing: 22))
        .frame(maxWidth: .infinity)
    }
}
