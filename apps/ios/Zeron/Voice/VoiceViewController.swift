import UIKit

final class VoiceViewController: SettingsListViewController {
    private let app: AppModel
    private var voiceToken: AnyObject?
    private var appToken: AnyObject?
    private let hero = UICollectionView.CellRegistration<VoiceHeroCell, SettingsRow> { cell, _, _ in
        cell.backgroundConfiguration = .clear()
    }

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Voice"
    }

    required init?(coder: NSCoder) { fatalError() }

    override var rowPrefix: String { "voice" }

    override func viewDidLoad() {
        super.viewDidLoad()
        voiceToken = app.voice.observe { [weak self] in self?.reload() }
        appToken = app.observe { [weak self] in self?.reload() }
        reload()
    }

    override func ownCell(for row: SettingsRow, at path: IndexPath) -> UICollectionViewCell? {
        row.id == "hero" ? list.dequeueConfiguredReusableCell(using: hero, for: path, item: row) : nil
    }

    private var styles: [String?] { [nil] + app.voice.styles.map(Optional.some) }

    private func reload() {
        let voice = app.voice
        let devices = (app.client?.devices() ?? []).filter(\.isExecutionHost)
        let chosen = voice.startHost?.id
        let hosts = devices.isEmpty
            ? [SettingsRow(id: "no-hosts", title: "No Mac or server yet", subtitle: "Open Zeron on your Mac or server with remote voice enabled.", accessory: .none, disabled: true)]
            : devices.map { device in
                let compatible = RemoteVoiceController.compatible(device)
                let ready = device.online && compatible
                return SettingsRow(
                    id: "host-\(device.id)", title: device.name,
                    value: !device.online ? "Offline" : !compatible ? "Update Zeron and enable remote voice" : "Ready",
                    online: ready, accessory: .check(device.id == chosen), disabled: !ready || voice.live
                )
            }
        show([
            SettingsSection(id: "hero", rows: [SettingsRow(id: "hero", title: "", accessory: .none)], card: false),
            SettingsSection(id: "hosts", header: "Codex runs on", footer: voice.live
                ? "End the call to change devices."
                : "Audio goes from this iPhone straight to Codex's voice service. Codex, its sign-in and its tools run on the device you choose.", rows: hosts),
            SettingsSection(id: "voice", footer: "Applies to your next call.", rows: [
                SettingsRow(id: "style", title: "Voice", accessory: .menu(styles.map { .init($0?.capitalized ?? "Codex default") }, styles.firstIndex(of: voice.selectedStyle) ?? 0)),
            ]),
            SettingsSection(id: "call", header: "During a call", rows: [
                SettingsRow(id: "tip-ear", title: "Hold it to your ear", subtitle: "The screen turns off and Codex plays through the earpiece.", accessory: .none),
                SettingsRow(id: "tip-lock", title: "Lock your iPhone", subtitle: "The call keeps going. An incoming call ends it.", accessory: .none),
                SettingsRow(id: "tip-bar", title: "Start from the bottom bar", subtitle: "Tap the waveform; hold it to switch device or voice.", accessory: .none),
            ]),
        ])
    }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        app.voice.selectedHost = String(row.id.dropFirst("host-".count))
        UISelectionFeedbackGenerator().selectionChanged()
    }

    override func picked(_ id: String, _ index: Int) {
        app.voice.selectedStyle = styles[index]
        UISelectionFeedbackGenerator().selectionChanged()
    }
}

private final class VoiceHeroCell: UICollectionViewCell {
    private let orb = OrbView(preset: .large, orb: .idle)
    private let title = UILabel()
    private let detail = UILabel()

    override init(frame: CGRect) {
        super.init(frame: frame)
        title.text = "Talk with Codex"
        title.font = Fonts.ui(.sansSemibold, TypeScale.size(20))
        title.textColor = Palette.text
        title.textAlignment = .center
        detail.text = "A voice orchestrator that starts sessions, checks on them and reports back."
        detail.font = SettingsStyle.noteFont
        detail.textColor = Palette.secondary
        detail.textAlignment = .center
        detail.numberOfLines = 0
        let stack = UIStackView(arrangedSubviews: [orb, title, detail])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 6
        stack.setCustomSpacing(10, after: orb)
        stack.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(stack)
        NSLayoutConstraint.activate([
            orb.widthAnchor.constraint(equalToConstant: 112),
            orb.heightAnchor.constraint(equalToConstant: 112),
            stack.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 4),
            stack.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -8),
            stack.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 24),
            stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -24),
            detail.widthAnchor.constraint(lessThanOrEqualToConstant: 320),
        ])
        isAccessibilityElement = true
        accessibilityLabel = "Talk with Codex. " + (detail.text ?? "")
    }

    required init?(coder: NSCoder) { fatalError() }
}
