import SwiftUI
import UIKit

final class HostPageViewController: SettingsListViewController {
    private let app: AppModel
    private let deviceId: String
    private var pageId: String
    private var rows: [String: HostRow] = [:]
    private let spinner = UIActivityIndicatorView(style: .medium)
    private let meter = UICollectionView.CellRegistration<SettingsCardCell, HostRow> { cell, _, row in
        guard case let .meter(meter) = row.kind else { return }
        cell.contentConfiguration = UIHostingConfiguration { MeterRow(row: row, meter: meter) }
            .margins(.horizontal, SettingsStyle.inset)
            .margins(.vertical, 14)
        cell.accessibilityIdentifier = "host-\(row.id)"
    }
    private var skeleton: SkeletonPage?

    init(app: AppModel, deviceId: String, page: String, title: String) {
        self.app = app
        self.deviceId = deviceId
        self.pageId = page
        super.init(nibName: nil, bundle: nil)
        self.title = title
    }

    required init?(coder: NSCoder) { fatalError() }

    override var rowPrefix: String { "host" }

    override func viewDidLoad() {
        super.viewDidLoad()
        spinner.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(spinner)
        NSLayoutConstraint.activate([
            spinner.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            spinner.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 32),
        ])
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        load()
    }

    private func load() {
        guard let client = app.client else { return }
        if sections.isEmpty, skeleton == nil {
            let skeleton = SkeletonPage()
            skeleton.frame = view.bounds
            skeleton.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            view.addSubview(skeleton)
            self.skeleton = skeleton
        }
        Task { @MainActor in
            do {
                show(try await client.hostPage(deviceId: deviceId, page: pageId))
            } catch {
                if sections.isEmpty {
                    show(HostPage(title: title ?? "", sections: [HostSection(title: nil, footer: nil, rows: [HostRow(id: "error", title: "Couldn't reach this Mac", subtitle: "\(error)", value: nil, kind: .info, actions: [])])]))
                } else {
                    redraw()
                }
            }
        }
    }

    private func show(_ page: HostPage) {
        title = page.title
        rows = Dictionary(page.sections.flatMap { $0.rows.map { ($0.id, $0) } }) { first, _ in first }
        let next = page.sections.enumerated().map { index, section in
            SettingsSection(id: "\(index)", header: section.title, footer: section.footer, rows: section.rows.map(Self.settingsRow))
        }
        // A switch the host refused moved under the finger, so the page is drawn again though nothing in it changed.
        if next == sections { redraw() } else { show(next) }
        guard let skeleton else { return }
        self.skeleton = nil
        skeleton.leave()
        list.alpha = 0
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2) { self.list.alpha = 1 }
    }

    private static func settingsRow(_ row: HostRow) -> SettingsRow {
        var shown = SettingsRow(id: row.id, title: row.title, subtitle: row.subtitle, value: row.value)
        if row.id.hasPrefix("accent:#"), let hex = UInt32(row.id.dropFirst(8), radix: 16) {
            shown.symbol = "circle.fill"
            shown.symbolTint = UIColor(hex: hex)
        }
        switch row.kind {
        case .info:
            shown.accessory = .none
        case .link:
            if row.value == nil {
                shown.value = row.subtitle
                shown.subtitle = nil
            }
        case let .toggle(on):
            shown.accessory = .toggle(on)
        case let .check(on):
            shown.accessory = .check(on)
        case let .action(destructive):
            shown.accessory = .action
            shown.destructive = destructive
            shown.tint = Palette.accent
        case let .text(_, placeholder):
            shown.subtitle = row.value?.nonEmpty ?? placeholder ?? row.subtitle
            shown.subtitleLines = 3
            shown.value = nil
        case .meter:
            shown.accessory = .none
            shown.payload = row
        }
        return shown
    }

    override func ownCell(for row: SettingsRow, at path: IndexPath) -> UICollectionViewCell? {
        guard let host = row.payload as? HostRow else { return nil }
        return list.dequeueConfiguredReusableCell(using: meter, for: path, item: host)
    }

    override func swipeActions(for row: SettingsRow, from cell: UICollectionViewCell?) -> UISwipeActionsConfiguration? {
        let actions = rows[row.id]?.actions.filter { $0.id != row.id } ?? []
        guard !actions.isEmpty else { return nil }
        return UISwipeActionsConfiguration(actions: actions.map { action in
            UIContextualAction(style: action.destructive ? .destructive : .normal, title: action.title) { [weak self] _, _, done in
                self?.confirm(action, from: cell)
                done(false)
            }
        })
    }

    private func confirm(_ action: HostRowAction, from cell: UICollectionViewCell?) {
        guard let message = action.confirm else { return act(action.id, value: nil) }
        let sheet = UIAlertController(title: message, message: nil, preferredStyle: .actionSheet)
        sheet.addAction(UIAlertAction(title: action.title, style: action.destructive ? .destructive : .default) { [weak self] _ in
            self?.act(action.id, value: nil)
        })
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        sheet.popoverPresentationController?.sourceView = cell
        present(sheet, animated: true)
    }

    private func act(_ id: String, value: String?) {
        guard let client = app.client else { return }
        spinner.startAnimating()
        list.isUserInteractionEnabled = false
        Task { @MainActor in
            defer {
                spinner.stopAnimating()
                list.isUserInteractionEnabled = true
            }
            do {
                let result = try await client.hostAction(deviceId: deviceId, page: pageId, action: id, value: value)
                if let id = result.pageId { pageId = id }
                if let page = result.page { show(page) } else { navigationController?.popViewController(animated: true) }
                if let url = result.openUrl.flatMap(URL.init(string:)) { await UIApplication.shared.open(url) }
            } catch {
                Toast.show("\(error)", in: view.window)
                load()
            }
        }
    }

    override func toggled(_ id: String, _ on: Bool) { act(id, value: on ? "true" : "false") }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        guard let row = rows[row.id] else { return }
        switch row.kind {
        case let .link(page):
            navigationController?.pushViewController(HostPageViewController(app: app, deviceId: deviceId, page: page, title: row.title), animated: true)
        case let .check(on) where !on:
            act(row.id, value: nil)
        case let .action(destructive):
            confirm(row.actions.first { $0.id == row.id } ?? HostRowAction(id: row.id, title: row.title, destructive: destructive, confirm: nil), from: cell)
        case let .text(multiline, placeholder):
            let editor = TextFieldEditor(title: row.title, text: row.value ?? "", placeholder: placeholder, multiline: multiline) { [weak self] text in
                self?.act(row.id, value: text)
            }
            navigationController?.pushViewController(editor, animated: true)
        default:
            break
        }
    }
}

extension UIViewController {
    func presentPageSheet(_ page: UIViewController) {
        let nav = UINavigationController(rootViewController: page)
        page.navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak nav] _ in nav?.dismiss(animated: true) })
        if let s = nav.sheetPresentationController { s.detents = [.large()]; s.prefersGrabberVisible = true }
        present(nav, animated: true)
    }
}

private final class TextFieldEditor: UIViewController {
    private let text: String
    private let placeholder: String?
    private let multiline: Bool
    private let onSave: (String) -> Void
    private let field = UITextField()
    private let area = UITextView()

    init(title: String, text: String, placeholder: String?, multiline: Bool, onSave: @escaping (String) -> Void) {
        self.text = text
        self.placeholder = placeholder
        self.multiline = multiline
        self.onSave = onSave
        super.init(nibName: nil, bundle: nil)
        self.title = title
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .save, primaryAction: UIAction { [weak self] _ in
            guard let self else { return }
            self.onSave(self.multiline ? self.area.text : (self.field.text ?? ""))
            self.navigationController?.popViewController(animated: true)
        })
        let input: UIView = multiline ? area : field
        input.translatesAutoresizingMaskIntoConstraints = false
        input.backgroundColor = Palette.elevated
        input.layer.cornerRadius = SettingsStyle.radius
        input.layer.cornerCurve = .continuous
        input.accessibilityIdentifier = "host-text-editor"
        view.addSubview(input)
        if multiline {
            area.text = text
            area.font = SettingsStyle.rowFont
            area.textColor = Palette.text
            area.textContainerInset = UIEdgeInsets(top: 16, left: 15, bottom: 16, right: 15)
        } else {
            field.text = text
            field.placeholder = placeholder
            field.font = SettingsStyle.rowFont
            field.textColor = Palette.text
            field.leftView = UIView(frame: CGRect(x: 0, y: 0, width: SettingsStyle.inset, height: 1))
            field.leftViewMode = .always
            field.clearButtonMode = .whileEditing
        }
        let guide = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            input.topAnchor.constraint(equalTo: guide.topAnchor, constant: 16),
            input.leadingAnchor.constraint(equalTo: guide.leadingAnchor, constant: 16),
            input.trailingAnchor.constraint(equalTo: guide.trailingAnchor, constant: -16),
            multiline ? input.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor, constant: -16) : input.heightAnchor.constraint(equalToConstant: SettingsStyle.rowHeight),
        ])
        let border = CardBorder()
        border.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(border)
        NSLayoutConstraint.activate([
            border.topAnchor.constraint(equalTo: input.topAnchor),
            border.bottomAnchor.constraint(equalTo: input.bottomAnchor),
            border.leadingAnchor.constraint(equalTo: input.leadingAnchor),
            border.trailingAnchor.constraint(equalTo: input.trailingAnchor),
        ])
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        (multiline ? area as UIView : field).becomeFirstResponder()
    }
}

private struct MeterRow: View {
    let row: HostRow
    let meter: HostMeter

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(row.title).font(Font(SettingsStyle.rowFont))
                if let value = row.value { Text(value).font(Font(SettingsStyle.rowFont)).foregroundStyle(Color(Palette.secondary)) }
                Spacer()
                if let resets = row.subtitle { Text(resets).font(Font(SettingsStyle.noteFont)).foregroundStyle(Color(Palette.secondary)) }
            }
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color(Palette.tertiary).opacity(0.25))
                    Capsule().fill(color(meter.tone)).frame(width: geo.size.width * CGFloat(min(max(meter.fill, 0), 1)))
                }
                .overlay(alignment: .leading) {
                    if let marker = meter.marker {
                        Rectangle().fill(color(meter.markerTone)).frame(width: 2, height: 12)
                            .offset(x: geo.size.width * CGFloat(min(max(marker, 0), 1)) - 1)
                    }
                }
            }
            .frame(height: 6)
            if meter.footLeft != nil || meter.footRight != nil {
                HStack {
                    if let left = meter.footLeft { Text(left).foregroundStyle(Color(meter.footLeftAlert ? Palette.danger : Palette.secondary)) }
                    Spacer()
                    if let right = meter.footRight { Text(right).foregroundStyle(Color(meter.footRightAlert ? Palette.danger : Palette.secondary)) }
                }
                .font(Font(SettingsStyle.noteFont))
            }
        }
        .foregroundStyle(Color(Palette.text))
    }

    private func color(_ tone: HostTone) -> Color {
        switch tone {
        case .normal: Color(Palette.accent)
        case .warn: Color(Palette.warning)
        case .critical: Color(Palette.danger)
        }
    }
}