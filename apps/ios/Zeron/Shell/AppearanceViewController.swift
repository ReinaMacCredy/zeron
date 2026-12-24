import UIKit

final class AppearanceViewController: SettingsListViewController {
    private let app: AppModel
    private var wallpaperObserver: NSObjectProtocol?
    private var appToken: AnyObject?

    static let themes = ["System", "Light", "Dark"]
    static var theme: Int { min(max(UserDefaults.standard.integer(forKey: "appearance"), 0), 2) }

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Appearance"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        reload()
        wallpaperObserver = NotificationCenter.default.addObserver(forName: WallpaperStore.didChange, object: nil, queue: .main) { [weak self] _ in
            self?.reload()
        }
        appToken = app.observe { [weak self] in self?.reload() }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        reload()
        WallpaperSync.refresh(app)
    }

    override func toggled(_ id: String, _ on: Bool) {
        var chat = WallpaperStore.chatBackground
        switch id {
        case "wallpaper:sync":
            WallpaperStore.syncWithMac = on
            WallpaperSync.refresh(app)
        case "wallpaper:chats":
            chat.enabled = on
            WallpaperStore.chatBackground = chat
        case "wallpaper:scrim":
            chat.scrim = on
            WallpaperStore.chatBackground = chat
        case "math:render":
            MathSettings.render = on
            reload()
        default:
            break
        }
    }

    override func picked(_ id: String, _ index: Int) {
        switch id {
        case "theme":
            UserDefaults.standard.set(index, forKey: "appearance")
            view.window?.overrideUserInterfaceStyle = UIUserInterfaceStyle(rawValue: index) ?? .unspecified
        case "wallpaper:host":
            guard let hosts = app.client?.wallpaperHosts(), hosts.indices.contains(index) else { return }
            WallpaperStore.syncDeviceId = hosts[index].id
            WallpaperSync.refresh(app)
        case "wallpaper:effect":
            WallpaperStore.effect = WallpaperStore.allEffects[index]
        case "wallpaper:placement":
            var chat = WallpaperStore.chatBackground
            chat.placement = WallpaperStore.ChatBackground.Placement.allCases[index]
            WallpaperStore.chatBackground = chat
        case "math:font":
            MathSettings.face = MathSettings.allFaces[index]
        case "math:size":
            MathSettings.size = MathSettings.allSizes[index]
        default:
            break
        }
        reload()
    }

    override func slid(_ id: String, _ value: Double) {
        var chat = WallpaperStore.chatBackground
        if id == "wallpaper:opacity" { chat.opacity = CGFloat(value) } else { chat.blur = CGFloat(value) }
        WallpaperStore.chatBackground = chat
    }

    private func wallpaper() -> SettingsSection {
        let syncing = WallpaperStore.syncWithMac
        let host = WallpaperSync.host(app)
        let hosts = app.client?.wallpaperHosts() ?? []
        let set = WallpaperStore.isSet
        var rows = [SettingsRow(id: "wallpaper:sync", title: "Sync with Mac", accessory: .toggle(syncing), disabled: host == nil && !syncing)]
        if syncing, hosts.count > 1 {
            rows.append(SettingsRow(id: "wallpaper:host", title: "Mac", accessory: .menu(hosts.map { .init($0.name) }, hosts.firstIndex { $0.id == host?.id } ?? 0)))
        }
        rows.append(SettingsRow(
            id: "wallpaper:choose", title: syncing ? "Wallpaper" : set ? "Change Wallpaper…" : "Choose Wallpaper…",
            value: set ? WallpaperStore.name : syncing ? "None on the Mac" : nil, accessory: syncing ? .none : .disclosure, disabled: syncing
        ))
        if set {
            let effects = WallpaperStore.allEffects
            rows.append(SettingsRow(
                id: "wallpaper:effect", title: "Effect",
                accessory: .menu(effects.map { .init(WallpaperStore.label($0), note: WallpaperStore.detail($0)) }, effects.firstIndex(of: WallpaperStore.effect) ?? 0), disabled: syncing
            ))
            if !syncing {
                rows.append(SettingsRow(id: "wallpaper:remove", title: "Remove Wallpaper", accessory: .action, destructive: true))
            }
        }
        let footer = syncing
            ? host.map { "Follows \($0.name)\($0.online ? "" : " (offline)")." } ?? "No Mac in this workspace."
            : "Shown behind new chats and the sessions list. " + (host.map { "Sync with Mac uses \($0.name)'s background and chat settings." } ?? "No Mac in this workspace to sync with.")
        return SettingsSection(id: "wallpaper", header: "Wallpaper", footer: footer, rows: rows)
    }

    private func chatBackground() -> SettingsSection {
        let syncing = WallpaperStore.syncWithMac
        let chat = WallpaperStore.chatBackground
        var rows = [SettingsRow(id: "wallpaper:chats", title: "Chat background", accessory: .toggle(chat.enabled), disabled: syncing)]
        if chat.enabled {
            let placements = WallpaperStore.ChatBackground.Placement.allCases
            rows += [
                SettingsRow(id: "wallpaper:placement", title: "Placement", accessory: .menu(placements.map { .init($0.label, note: $0.detail) }, placements.firstIndex(of: chat.placement) ?? 0), disabled: syncing),
                SettingsRow(id: "wallpaper:opacity", title: "Opacity", accessory: .slider(.init(value: Double(chat.opacity), max: 1, step: 0.01, scale: 100, unit: "%")), disabled: syncing),
                SettingsRow(id: "wallpaper:blur", title: "Blur", accessory: .slider(.init(value: Double(chat.blur), max: Double(WallpaperStore.ChatBackground.blurMax), step: Double(WallpaperStore.ChatBackground.blurStep), scale: 1, unit: "px")), disabled: syncing),
                SettingsRow(id: "wallpaper:scrim", title: "Scrim", accessory: .toggle(chat.scrim), disabled: syncing),
            ]
        }
        let footer = "Shows the artwork behind open conversations." + (chat.enabled ? " Scrim darkens it toward the bottom so text stays readable." : "")
        return SettingsSection(id: "chats", header: "Chat background", footer: footer, rows: rows)
    }

    private func math() -> SettingsSection {
        let face = MathSettings.face
        var rows = [SettingsRow(id: "math:render", title: "Render Math", accessory: .toggle(MathSettings.render))]
        if MathSettings.render {
            rows += [
                SettingsRow(id: "math:font", title: "Math Font", accessory: .menu(MathSettings.allFaces.map { .init(MathSettings.label($0)) }, MathSettings.allFaces.firstIndex(of: face) ?? 0)),
                SettingsRow(id: "math:size", title: "Math Size", accessory: .menu(MathSettings.allSizes.map { .init("\($0)%") }, MathSettings.allSizes.firstIndex(of: MathSettings.size) ?? 0)),
            ]
        }
        let footer = MathSettings.render
            ? "\(MathSettings.label(face)): \(MathSettings.detail(face)) Size is relative to the text around it."
            : "Off shows LaTeX as its source."
        return SettingsSection(id: "math", header: "Math", footer: footer, rows: rows)
    }

    private func reload() {
        var sections = [
            SettingsSection(id: "theme", rows: [SettingsRow(id: "theme", title: "Theme", accessory: .menu(Self.themes.map { .init($0) }, Self.theme))]),
            wallpaper(),
        ]
        if WallpaperStore.isSet { sections.append(chatBackground()) }
        show(sections + [math()])
    }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        switch row.id {
        case "wallpaper:choose": WallpaperPicker.present(from: self)
        case "wallpaper:remove": WallpaperStore.remove()
        default: break
        }
    }
}
