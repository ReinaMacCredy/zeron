import UIKit

/// The accounts behind the model sheet, on the computer or the Cloud its model runs on.
@MainActor
final class ModelQuota {
    struct Place: Equatable {
        /// nil is Cloud.
        var device: String?
        var name: String
        var instance: String?

        fileprivate var key: String { "\(device ?? "")|\(instance ?? "")" }
    }

    struct Account: Equatable {
        let id: String
        let plan: String
        let address: String?
        let limits: [ModelLimit]
        let note: String?
        let active: Bool
        let signedOut: Bool
        let switchable: Bool

        /// The one that stops the work first; of two that are used up, the one that is back last.
        var tightest: ModelLimit? {
            limits.max { (min(1, $0.usedFraction), $0.resetsAtMs ?? 0) < (min(1, $1.usedFraction), $1.resetsAtMs ?? 0) }
        }
    }

    enum Accounts: Equatable {
        case loading
        case failed
        case ready([Account])
    }

    struct Shown: Equatable {
        let place: String
        let provider: String
        let accounts: Accounts
        let offline: Bool
        let busy: String?

        var list: [Account] {
            if case let .ready(list) = accounts { list } else { [] }
        }

        var current: Account? { list.first(where: \.active) }

        var needsSignIn: Bool { list.isEmpty || current?.signedOut == true }
    }

    var onChange: (() -> Void)?

    private weak var app: AppModel?
    private let place: () -> Place?
    private var asked: String?
    private var failed: [String: CoreError] = [:]
    private var busy: String?
    private var switches = 0
    private var tokens: [AnyObject] = []

    init(app: AppModel?, place: @escaping () -> Place?) {
        self.app = app
        self.place = place
        tokens = [app?.observe { [weak self] in self?.onChange?() }, app?.cloud.observe { [weak self] in self?.onChange?() }].compactMap { $0 }
    }

    func shown(harness: String, model: String) -> Shown? {
        guard let app, let place = place() else { return nil }
        let rules = agentLoginRules(harness: harness)
        // OpenCode and Pi keep one login for each provider their models name, and need none for the free ones.
        let provider = model.split(separator: "/", maxSplits: 1).first.map(String.init)
        let signsIn = rules.signsIn && rules.options.contains { $0.provider == nil || $0.provider == provider }
        let accounts: Accounts
        if place.device == nil {
            guard let agent = CloudStore.agents.first(where: { $0.harness == harness }) else { return nil }
            accounts = app.cloud.accounts[agent.login] == nil ? .loading : .ready(Self.cloudAccounts(app.cloud, agent, model))
        } else if let all = app.deviceAccounts[place.key] {
            let mine = all.filter { $0.harness == harness }
            let list = mine.contains { $0.provider != nil } ? mine.filter { $0.provider == provider } : mine
            guard !list.isEmpty || (mine.isEmpty && signsIn && place.instance == nil) else { return nil }
            accounts = .ready(list.map { Self.account($0, rules, model) })
        } else {
            guard signsIn else { return nil }
            accounts = failed[place.key] == nil ? .loading : .failed
        }
        return Shown(place: place.name, provider: ModelCardViewController.vendor(harness), accounts: accounts, offline: offline(place), busy: busy)
    }

    private func offline(_ place: Place) -> Bool {
        guard let device = place.device else { return false }
        if case .HostUnavailable = failed[place.key] { return true }
        return app?.hostOptions.first { $0.id == device }?.online == false
    }

    private static func account(_ a: DeviceAccountInfo, _ rules: AgentLoginRules, _ model: String) -> Account {
        Account(id: a.id, plan: a.planLabel ?? (a.apiKey ? "API key" : "Account"), address: a.email ?? a.displayName ?? a.organization,
                limits: rules.reportsUsage ? modelLimits(harness: a.harness, model: model, windows: a.usage) : [],
                note: a.usageError, active: a.active, signedOut: a.signedOut, switchable: a.switchable && rules.switches)
    }

    private static func cloudAccounts(_ cloud: CloudStore, _ agent: CloudStore.Agent, _ model: String) -> [Account] {
        let logins = (cloud.accounts[agent.login] ?? []).map { a in
            let id = "\(agent.login):\(a.slot)"
            let usage = cloud.usage[id]
            return Account(id: id, plan: usage?.plan ?? a.plan ?? "Account", address: a.email ?? a.displayName ?? a.organization,
                           limits: modelLimits(harness: agent.harness, model: model, windows: usage?.windows ?? []),
                           note: cloud.usageErrors[id], active: a.active, signedOut: a.needsReconnect, switchable: true)
        }
        let keys = (cloud.accounts[agent.key] ?? []).map { a in
            Account(id: "\(agent.key):\(a.slot)", plan: agent.keyName, address: nil, limits: [], note: nil, active: a.active, signedOut: false, switchable: true)
        }
        return logins + keys
    }

    /// Asks for the accounts, unless this place was just asked. `again` asks whatever happened before.
    func refresh(again: Bool = false) {
        guard let app, let client = app.client, let place = place(), again || asked != place.key else { return }
        asked = place.key
        guard let device = place.device else { return app.cloud.refreshAccounts() }
        let before = switches
        Task { @MainActor [weak self, weak app] in
            do {
                let list = try await client.deviceAgentAccounts(deviceId: device, instanceId: place.instance)
                guard let self, app?.client === client, before == self.switches else { return }
                app?.deviceAccounts[place.key] = list
                self.failed[place.key] = nil
            } catch {
                self?.failed[place.key] = error as? CoreError ?? .Internal(message: "\(error)")
            }
            self?.onChange?()
        }
    }

    func activate(_ account: Account, harness: String) async throws {
        guard busy == nil, let app, let client = app.client, let place = place() else { return }
        busy = account.id
        switches += 1
        onChange?()
        defer {
            busy = nil
            onChange?()
        }
        guard let device = place.device else {
            for (provider, list) in app.cloud.accounts {
                guard let info = list.first(where: { "\(provider):\($0.slot)" == account.id }) else { continue }
                try await app.cloud.activate(info, provider: provider)
            }
            return
        }
        let list = try await client.deviceActivateAccount(deviceId: device, harness: harness, accountId: account.id, instanceId: place.instance)
        guard app.client === client else { return }
        app.deviceAccounts[place.key] = list
    }

    func signInPage(harness: String) -> UIViewController? {
        guard let app, let place = place() else { return nil }
        guard let device = place.device else {
            return CloudStore.agents.first { $0.harness == harness }.map { AgentAccountsViewController(app: app, target: .cloud($0), signIn: true) }
        }
        return AgentAccountsViewController(app: app, target: .device(id: device, name: place.name, harness: harness, label: HarnessNames.label(harness)), signIn: true)
    }

    func managePage() -> UIViewController? {
        guard let app, let place = place() else { return nil }
        return ProvidersViewController(app: app, target: place.device ?? ProvidersViewController.cloud)
    }
}

extension ModelLimit {
    var ink: UIColor {
        switch level {
        case .normal: Palette.accent
        case .warn: Palette.warning
        case .critical: Palette.danger
        }
    }

    var percent: String { "\(Int((usedFraction * 100).rounded()))%" }

    /// The desktop's words (provider_card.luau `when_words`): a time today, a weekday this week, else a date.
    var resets: String? {
        guard let resetsAtMs else { return nil }
        let at = Date(timeIntervalSince1970: (Double(resetsAtMs) / 60_000).rounded() * 60)
        let left = at.timeIntervalSinceNow
        guard left > 0 else { return nil }
        if left >= 7 * 86_400 { return at.formatted(.dateTime.month(.abbreviated).day()) }
        if left >= 22 * 3_600 { return at.formatted(.dateTime.weekday(.abbreviated)) }
        let half = DateFormatter.dateFormat(fromTemplate: "j", options: 0, locale: .current)?.contains("a") == true
        let whole = half && Calendar.current.component(.minute, from: at) == 0
        return whole ? at.formatted(.dateTime.hour()) : at.formatted(.dateTime.hour().minute())
    }
}

/// The line under the model's name.
final class QuotaLine: UIControl {
    enum Content: Equatable {
        case loading
        case account(plan: String, limit: ModelLimit?, offline: String?)
        case ask(String)
        case place(String)
    }

    private let ring = ContextGauge.Ring()
    private let label = UILabel()
    private let arrow = UIImageView()
    private let bar = UIView()
    private let row = UIStackView()
    private(set) var content: Content?

    init() {
        super.init(frame: .zero)
        ring.rail = Palette.controlFillStrong
        ring.line = 3.1
        ring.isUserInteractionEnabled = false
        label.font = Fonts.ui(.sans, TypeScale.size(12.5))
        label.lineBreakMode = .byTruncatingTail
        arrow.image = UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 9, weight: .semibold))
        arrow.tintColor = Palette.tertiary
        arrow.setContentCompressionResistancePriority(.required, for: .horizontal)
        bar.backgroundColor = Palette.controlFillStrong
        bar.layer.cornerRadius = 4.5
        for v in [ring, label, arrow, bar] as [UIView] { row.addArrangedSubview(v) }
        row.spacing = 6
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 20),
            ring.widthAnchor.constraint(equalToConstant: 13),
            ring.heightAnchor.constraint(equalToConstant: 13),
            bar.widthAnchor.constraint(equalToConstant: 104),
            bar.heightAnchor.constraint(equalToConstant: 9),
            row.centerXAnchor.constraint(equalTo: centerXAnchor),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
            row.leadingAnchor.constraint(greaterThanOrEqualTo: leadingAnchor),
        ])
        isAccessibilityElement = true
        accessibilityIdentifier = "model-quota"
    }

    required init?(coder: NSCoder) { fatalError() }

    /// The model's name above is part of the button.
    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        isEnabled && bounds.inset(by: UIEdgeInsets(top: -26, left: 0, bottom: -6, right: 0)).contains(point)
    }

    override var isHighlighted: Bool {
        didSet { UIView.animate(withDuration: 0.16, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) { self.row.alpha = self.isHighlighted ? 0.5 : 1 } }
    }

    func show(_ next: Content) {
        guard next != content else { return }
        let fades = content != nil && window != nil
        content = next
        guard fades else { return draw(next) }
        UIView.transition(with: self, duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2, options: [.transitionCrossDissolve, .allowUserInteraction, .beginFromCurrentState]) { self.draw(next) }
    }

    private func draw(_ content: Content) {
        var limit: ModelLimit?
        let text = NSMutableAttributedString()
        func add(_ part: String, _ ink: UIColor = Palette.secondary) {
            if text.length > 0 { text.append(NSAttributedString(string: " · ", attributes: [.foregroundColor: Palette.secondary])) }
            text.append(NSAttributedString(string: part, attributes: [.foregroundColor: ink]))
        }
        switch content {
        case .loading:
            break
        case let .account(plan, tightest, offline):
            limit = tightest
            add(plan)
            if let offline {
                add(offline)
            } else if let tightest {
                let resets = tightest.usedFraction >= 1 ? tightest.resets : nil
                add(resets.map { "\(tightest.label) resets \($0)" } ?? "\(tightest.label) \(tightest.percent)", tightest.level == .normal ? Palette.secondary : tightest.ink)
            }
        case let .ask(words):
            add(words, Palette.accent)
        case let .place(words):
            add(words)
        }
        let loading = content == .loading
        let opens = switch content {
        case .account, .ask: true
        case .loading, .place: false
        }
        bar.isHidden = !loading
        label.isHidden = loading
        label.attributedText = text
        ring.isHidden = limit == nil
        ring.fraction = Double(min(1, max(0, limit?.usedFraction ?? 0)))
        ring.ink = limit?.ink ?? Palette.accent
        if case .account = content { arrow.isHidden = false } else { arrow.isHidden = true }
        isEnabled = opens
        accessibilityLabel = loading ? "Loading limits" : text.string
        accessibilityTraits = opens ? .button : .staticText
        bar.layer.removeAllAnimations()
        guard loading, !UIAccessibility.isReduceMotionEnabled else { return }
        let pulse = CABasicAnimation(keyPath: "opacity")
        pulse.toValue = 0.45
        pulse.duration = 0.6
        pulse.autoreverses = true
        pulse.repeatCount = .infinity
        pulse.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        pulse.isRemovedOnCompletion = false
        bar.layer.add(pulse, forKey: "pulse")
    }
}

/// Every account of the chosen model's provider, with what it has used.
final class AccountsPage: UIView {
    var onPick: ((ModelQuota.Account) -> Void)?
    var onManage: (() -> Void)?

    private static let addressesKey = "showAccountAddresses"
    private let eye = UIButton(type: .system)
    private let scroll = UIScrollView()
    private let cards = UIStackView()
    private var shown: ModelQuota.Shown?

    init() {
        super.init(frame: .zero)
        let note = UILabel()
        note.text = "Used so far"
        note.font = Fonts.ui(.sans, TypeScale.size(12.5))
        note.textColor = Palette.secondary
        note.setContentHuggingPriority(.init(1), for: .horizontal)
        eye.accessibilityLabel = "Show addresses"
        eye.accessibilityIdentifier = "accounts-addresses"
        eye.addAction(UIAction { [weak self] _ in
            UserDefaults.standard.set(!UserDefaults.standard.bool(forKey: Self.addressesKey), forKey: Self.addressesKey)
            UISelectionFeedbackGenerator().selectionChanged()
            self?.redraw(fades: true)
        }, for: .touchUpInside)
        let manage = UIButton(type: .system, primaryAction: UIAction(title: "Manage…") { [weak self] _ in self?.onManage?() })
        manage.titleLabel?.font = Fonts.ui(.sans, TypeScale.size(12.5))
        manage.tintColor = Palette.secondary
        manage.accessibilityIdentifier = "accounts-manage"
        manage.setContentCompressionResistancePriority(.required, for: .horizontal)
        let head = UIStackView(arrangedSubviews: [note, eye, manage])
        head.spacing = 8
        scroll.alwaysBounceVertical = true
        scroll.showsVerticalScrollIndicator = false
        cards.axis = .vertical
        cards.spacing = 8
        cards.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(cards)
        for v in [head, scroll] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        let side = safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            head.topAnchor.constraint(equalTo: topAnchor),
            head.leadingAnchor.constraint(equalTo: side.leadingAnchor, constant: 18),
            head.trailingAnchor.constraint(equalTo: side.trailingAnchor, constant: -18),
            head.heightAnchor.constraint(equalToConstant: 40),
            eye.widthAnchor.constraint(equalToConstant: 40),
            scroll.topAnchor.constraint(equalTo: head.bottomAnchor, constant: 2),
            scroll.leadingAnchor.constraint(equalTo: leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: trailingAnchor),
            scroll.bottomAnchor.constraint(equalTo: bottomAnchor),
            cards.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            cards.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -16),
            cards.leadingAnchor.constraint(equalTo: side.leadingAnchor, constant: 16),
            cards.trailingAnchor.constraint(equalTo: side.trailingAnchor, constant: -16),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ next: ModelQuota.Shown) {
        guard next != shown else { return }
        let fades = shown != nil
        shown = next
        redraw(fades: fades)
    }

    private func redraw(fades: Bool) {
        guard let shown else { return }
        let open = UserDefaults.standard.bool(forKey: Self.addressesKey)
        eye.setImage(UIImage(systemName: open ? "eye" : "eye.slash", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .regular)), for: .normal)
        eye.tintColor = open ? Palette.accent : Palette.secondary
        eye.accessibilityValue = open ? "On" : "Off"
        let limits = shown.list.flatMap(\.limits)
        let columns = AccountCard.Columns(label: limits.map(\.label), resets: limits.map { $0.resets ?? "" })
        let pick = onPick
        let draw = {
            self.cards.arrangedSubviews.forEach { $0.removeFromSuperview() }
            for account in shown.list {
                let card = AccountCard(account, addresses: open, busy: shown.busy == account.id, columns: columns)
                let picks = !account.active && !account.signedOut && account.switchable && !shown.offline
                card.isUserInteractionEnabled = picks && shown.busy == nil
                card.accessibilityTraits = account.active ? [.button, .selected] : picks ? .button : [.button, .notEnabled]
                card.addAction(UIAction { _ in pick?(account) }, for: .touchUpInside)
                self.cards.addArrangedSubview(card)
            }
        }
        guard fades, window != nil else { return draw() }
        UIView.transition(with: cards, duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.16, options: [.transitionCrossDissolve, .allowUserInteraction], animations: draw)
    }
}

private final class AccountCard: UIControl {
    struct Columns {
        let label: CGFloat
        let percent: CGFloat
        let resets: CGFloat

        @MainActor init(label: [String], resets: [String]) {
            func widest(_ words: [String], _ least: CGFloat) -> CGFloat {
                words.map { ceil(($0 as NSString).size(withAttributes: [.font: AccountCard.small]).width) }.reduce(least * max(1, TypeScale.factor), max)
            }
            self.label = widest(label, 42)
            percent = widest(["100%"], 36)
            self.resets = widest(resets, 52)
        }
    }

    static var small: UIFont { Fonts.ui(.sans, TypeScale.size(12.5)) }
    private let rest: UIColor

    init(_ account: ModelQuota.Account, addresses: Bool, busy: Bool, columns: Columns) {
        rest = account.active ? Palette.controlFillStrong : Palette.controlFill
        super.init(frame: .zero)
        backgroundColor = rest
        layer.cornerRadius = 20
        layer.cornerCurve = .continuous
        if account.signedOut { alpha = 0.45 }

        let address = addresses ? account.address : nil
        let name = Self.text(address ?? account.plan, Fonts.ui(.sansSemibold, TypeScale.size(15)), Palette.text)
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let gap = UIView()
        gap.setContentHuggingPriority(.init(1), for: .horizontal)
        let top = UIStackView(arrangedSubviews: [AccountOrb(seed: account.id, size: max(18, TypeScale.size(20))), name])
        if address != nil { top.addArrangedSubview(Self.text(account.plan, Self.small, Palette.secondary)) }
        top.addArrangedSubview(gap)
        if account.signedOut {
            top.addArrangedSubview(Self.text("Signed out", Self.small, Palette.secondary))
        } else if busy {
            top.addArrangedSubview(StatusGlyph(.spinner))
        } else if account.active {
            let tick = UIImageView(image: UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .semibold)))
            tick.tintColor = Palette.accent
            top.addArrangedSubview(tick)
        }
        top.spacing = 9
        top.alignment = .center
        top.heightAnchor.constraint(equalToConstant: (20 * max(1, TypeScale.factor)).rounded()).isActive = true

        let column = UIStackView(arrangedSubviews: [top])
        column.axis = .vertical
        column.spacing = 9
        for limit in account.signedOut ? [] : account.limits { column.addArrangedSubview(Self.meter(limit, columns)) }
        if account.limits.isEmpty, !account.signedOut, let note = account.note {
            let label = Self.text(note, Self.small, Palette.secondary)
            label.numberOfLines = 0
            column.addArrangedSubview(label)
        }
        column.isUserInteractionEnabled = false
        column.translatesAutoresizingMaskIntoConstraints = false
        addSubview(column)
        NSLayoutConstraint.activate([
            column.topAnchor.constraint(equalTo: topAnchor, constant: 13),
            column.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -13),
            column.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            column.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
        ])
        isAccessibilityElement = true
        accessibilityIdentifier = "account-\(account.id)"
        accessibilityLabel = [address, account.plan, account.signedOut ? "Signed out" : nil].compactMap { $0 }.joined(separator: ", ")
        accessibilityValue = account.limits.map { limit in
            "\(limit.label) \(limit.percent) used" + (limit.resets.map { ", resets \($0)" } ?? "")
        }.joined(separator: ". ")
    }

    required init?(coder: NSCoder) { fatalError() }

    override var isHighlighted: Bool {
        didSet { UIView.animate(withDuration: 0.16, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) { self.backgroundColor = self.isHighlighted ? Palette.controlFillStrong : self.rest } }
    }

    private static func text(_ words: String, _ font: UIFont, _ ink: UIColor) -> UILabel {
        let label = UILabel()
        label.text = words
        label.font = font
        label.textColor = ink
        label.lineBreakMode = .byTruncatingTail
        label.setContentHuggingPriority(.required, for: .horizontal)
        return label
    }

    private static func meter(_ limit: ModelLimit, _ columns: Columns) -> UIView {
        let label = text(limit.label, small, Palette.secondary)
        let percent = text(limit.percent, small.withMonospacedDigits(), limit.level == .normal ? Palette.text : limit.ink)
        let resets = text(limit.resets ?? "", small, Palette.secondary)
        percent.textAlignment = .right
        resets.textAlignment = .right
        let rail = UIView()
        rail.backgroundColor = Palette.controlFillStrong
        rail.layer.cornerRadius = 2
        rail.clipsToBounds = true
        let fill = UIView()
        fill.backgroundColor = limit.ink
        fill.layer.cornerRadius = 2
        fill.translatesAutoresizingMaskIntoConstraints = false
        rail.addSubview(fill)
        let row = UIStackView(arrangedSubviews: [label, rail, percent, resets])
        row.spacing = 10
        row.alignment = .center
        NSLayoutConstraint.activate([
            label.widthAnchor.constraint(equalToConstant: columns.label),
            percent.widthAnchor.constraint(equalToConstant: columns.percent),
            resets.widthAnchor.constraint(equalToConstant: columns.resets),
            rail.heightAnchor.constraint(equalToConstant: 4),
            fill.leadingAnchor.constraint(equalTo: rail.leadingAnchor),
            fill.topAnchor.constraint(equalTo: rail.topAnchor),
            fill.bottomAnchor.constraint(equalTo: rail.bottomAnchor),
            fill.widthAnchor.constraint(equalTo: rail.widthAnchor, multiplier: max(0.001, min(1, CGFloat(limit.usedFraction)))),
        ])
        return row
    }
}
