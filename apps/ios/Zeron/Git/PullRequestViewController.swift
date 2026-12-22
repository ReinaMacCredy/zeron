import UIKit

final class PullRequestViewController: UIViewController, UITableViewDataSource, UITableViewDelegate {
    enum Tab: Int { case overview, code, activity }

    private let app: AppModel
    private let deviceId: String
    private let page: PullRequestPage?
    /// How long ago it changed, as the list says it; a link opened by itself does not know.
    private let updated: String?
    private let link: PrLink?
    private var selected = Tab.overview
    private var detail: PrDetailView?
    private var controls: PrControlsView?
    private var files: [[DiffItem]] = []
    private var codeFailure: String?
    private var codeLoaded = false
    private var failure: String?
    private var busy = false
    private var method: PrMergeMethod?
    private var open: Set<String> = []

    private let table = UITableView(frame: .zero, style: .insetGrouped)
    private let head = PrDetailHead()
    private let overview = PrOverviewCell()
    private let titlePill = PrNumberPill()

    init(app: AppModel, deviceId: String, url: String, updated: String? = nil) {
        self.app = app
        self.deviceId = deviceId
        self.updated = updated
        link = pullRequestLink(url: url)
        page = app.client?.pullRequestPage(deviceId: deviceId, url: url)
        super.init(nibName: nil, bundle: nil)
        hidesBottomBarWhenPushed = true
        title = link.map { "#\($0.number)" } ?? "Pull request"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        titlePill.show(title ?? "", link?.repository ?? "")
        navigationItem.titleView = titlePill
        let more = UIBarButtonItem(image: UIImage(systemName: "ellipsis"), menu: UIMenu(children: [
            UIDeferredMenuElement.uncached { [weak self] done in done(self?.moreMenu() ?? []) },
        ]))
        more.accessibilityLabel = "More"
        more.accessibilityIdentifier = "pr-more"
        navigationItem.rightBarButtonItem = more

        head.tabs.onSelect = { [weak self] in self?.switchTab(Tab(rawValue: $0) ?? .overview) }
        table.tableHeaderView = head
        table.dataSource = self
        table.delegate = self
        table.backgroundColor = .clear
        table.separatorStyle = .none
        table.sectionHeaderTopPadding = 0
        table.directionalLayoutMargins = .init(top: 0, leading: 16, bottom: 0, trailing: 16)
        table.contentInset.bottom = 76
        table.topEdgeEffect.style = .soft
        setContentScrollView(table, for: .top)
        table.accessibilityIdentifier = "pr-detail"
        table.register(PrSkeletonCell.self, forCellReuseIdentifier: PrSkeletonCell.id)
        table.register(PrEmptyCell.self, forCellReuseIdentifier: PrEmptyCell.id)
        table.register(PrActivityCell.self, forCellReuseIdentifier: PrActivityCell.id)
        DiffPainter.register(table)
        table.refreshControl = UIRefreshControl(frame: .zero, primaryAction: UIAction { [weak self] _ in self?.reload(refresh: true) })
        table.frame = view.bounds
        table.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(table)
        buildAsk()
        reload(refresh: false)
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        (tabBarController as? MainTabController)?.transitionAccessory(visible: false, with: transitionCoordinator)
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        if isMovingFromParent { (tabBarController as? MainTabController)?.transitionAccessory(visible: true, with: transitionCoordinator) }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let size = head.systemLayoutSizeFitting(CGSize(width: table.bounds.width, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel)
        if head.frame.height != size.height || head.frame.width != table.bounds.width {
            let turned = head.frame.width != table.bounds.width
            defer { if turned { paintOverview() } }
            head.frame.size = CGSize(width: table.bounds.width, height: size.height)
            table.tableHeaderView = head
        }
    }

    private func buildAsk() {
        let fade = EdgeFadeOverlay()
        let glass = Glass.surface(interactive: true)
        let label = PrText.label(Fonts.ui(.sans, 15.5), Palette.tertiary)
        label.text = "Ask an agent about this PR"
        let arrow = UIImageView(image: UIImage(systemName: "arrow.up", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .bold)))
        arrow.contentMode = .center
        arrow.tintColor = Palette.background
        arrow.backgroundColor = Palette.text
        arrow.layer.cornerRadius = 18
        let button = UIButton(type: .custom, primaryAction: UIAction { [weak self] _ in self?.ask() })
        button.accessibilityLabel = label.text
        button.accessibilityIdentifier = "pr-ask"
        for v in [label, arrow, button] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            glass.contentView.addSubview(v)
        }
        for v in [fade, glass] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(v)
        }
        let wide = glass.widthAnchor.constraint(equalTo: view.safeAreaLayoutGuide.widthAnchor, constant: -24)
        wide.priority = .defaultHigh
        let low = glass.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -26)
        low.priority = .defaultHigh
        NSLayoutConstraint.activate([
            fade.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            fade.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            fade.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            fade.topAnchor.constraint(equalTo: glass.topAnchor, constant: -46),
            wide,
            low,
            glass.bottomAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.bottomAnchor, constant: 8),
            glass.widthAnchor.constraint(lessThanOrEqualToConstant: 560),
            glass.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            glass.heightAnchor.constraint(equalToConstant: 50),
            label.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 17),
            label.centerYAnchor.constraint(equalTo: glass.contentView.centerYAnchor),
            arrow.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -7),
            arrow.centerYAnchor.constraint(equalTo: glass.contentView.centerYAnchor),
            arrow.widthAnchor.constraint(equalToConstant: 36),
            arrow.heightAnchor.constraint(equalToConstant: 36),
            button.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor),
            button.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor),
            button.topAnchor.constraint(equalTo: glass.contentView.topAnchor),
            button.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor),
        ])
    }

    private func moreMenu() -> [UIMenuElement] {
        guard let detail else { return [] }
        let starred = PrStars.all.contains(detail.starKey)
        var out: [UIMenuElement] = []
        if detail.isOpen {
            out.append(UIAction(title: "Submit review", image: UIImage(systemName: "eye")) { [weak self] _ in self?.writeReview() })
        }
        out.append(UIAction(title: "Add comment", image: UIImage(systemName: "text.bubble")) { [weak self] _ in self?.writeComment() })
        if controls?.canTriage == true {
            out.append(UIAction(title: "Labels", image: UIImage(systemName: "tag")) { [weak self] _ in self?.pickLabels() })
        }
        out.append(UIAction(title: starred ? "Unstar" : "Star", image: UIImage(systemName: starred ? "star.slash" : "star")) { _ in PrStars.toggle(detail.starKey) })
        if let url = URL(string: detail.url) {
            out.append(UIAction(title: "Open on GitHub", image: UIImage(systemName: "arrow.up.forward.square")) { _ in UIApplication.shared.open(url) })
        }
        out.append(UIAction(title: "Copy link", image: UIImage(systemName: "link")) { [weak self] _ in
            UIPasteboard.general.string = detail.url
            Toast.show("Copied", in: self?.view.window)
        })
        return out
    }

    private func reload(refresh: Bool) {
        guard let page else { return }
        Task { @MainActor in
            do {
                self.show(try await page.load(refresh: refresh))
                self.failure = nil
                if self.controls == nil || refresh {
                    self.controls = try? await page.controls()
                    self.paintOverview()
                }
                if refresh || self.selected == .code { await self.loadCode(refresh: refresh) }
            } catch {
                self.failure = GitText.failure(error, fallback: "Try again in a moment.", host: self.app.deviceName(self.deviceId))
                if self.detail != nil, refresh { Toast.show(self.failure ?? "", in: self.view.window) }
            }
            self.table.refreshControl?.endRefreshing()
            self.table.reloadData()
        }
    }

    private func show(_ detail: PrDetailView) {
        self.detail = detail
        head.show(detail, updated: updated)
        view.setNeedsLayout()
        paintOverview()
    }

    private func loadCode(refresh: Bool) async {
        guard let page else { return }
        do {
            files = try await page.code(refresh: refresh).files.map { DiffItem.rows([$0]) }
            codeFailure = nil
        } catch {
            files = []
            codeFailure = GitText.failure(error, fallback: "Try again in a moment.", host: app.deviceName(deviceId))
        }
        codeLoaded = true
        if selected == .code { table.reloadData() }
    }

    private func switchTab(_ next: Tab) {
        selected = next
        if next == .code, !codeLoaded, detail != nil { Task { @MainActor in await self.loadCode(refresh: false) } }
        table.reloadData()
    }

    private func openFile(_ path: String) {
        head.tabs.select(Tab.code.rawValue)
        Task { @MainActor in
            if !self.codeLoaded { await self.loadCode(refresh: false) }
            guard self.selected == .code, let at = self.files.firstIndex(where: { if case let .file(p, _, _, _) = $0.first { p == path } else { false } }) else { return }
            self.table.layoutIfNeeded()
            self.table.scrollToRow(at: IndexPath(row: 0, section: at), at: .top, animated: false)
        }
    }

    // MARK: Overview

    private func paintOverview() {
        guard let d = detail else { return }
        var views: [(String?, UIView)] = [(nil, stateCard(d))]
        views.append(("Agent", agentCard(d)))
        let body = d.body.trimmingCharacters(in: .whitespacesAndNewlines)
        if !body.isEmpty {
            let text = PrText.reader()
            text.attributedText = PrText.body(body, size: 15)
            text.heightAnchor.constraint(equalToConstant: ceil(text.sizeThatFits(CGSize(width: max(1, table.bounds.width - 32), height: .greatestFiniteMagnitude)).height)).isActive = true
            text.accessibilityIdentifier = "pr-body"
            views.append(("Description", text))
        }
        if !d.files.isEmpty {
            let card = PrCard()
            for file in d.files.prefix(40) { card.add(PrFileRow(file) { [weak self] in self?.openFile(file.path) }) }
            if d.files.count > 40 {
                card.add(PrCardRow(icon: nil, title: "\(d.files.count - 40) more in Code") { [weak self] in self?.head.tabs.select(Tab.code.rawValue) })
            }
            views.append(("\(d.fileCount) changed file\(d.fileCount == 1 ? "" : "s")", card))
        }
        overview.show(views)
        if selected == .overview { table.reloadData() }
    }

    private func fold(_ key: String, _ card: PrCard, _ row: PrCardRow, _ rows: [UIView]) {
        let stack = UIStackView(arrangedSubviews: rows)
        stack.axis = .vertical
        stack.translatesAutoresizingMaskIntoConstraints = false
        let body = UIView()
        body.clipsToBounds = true
        body.addSubview(stack)
        let foot = stack.bottomAnchor.constraint(equalTo: body.bottomAnchor)
        foot.priority = .init(999)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: body.topAnchor),
            stack.leadingAnchor.constraint(equalTo: body.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: body.trailingAnchor),
            foot,
        ])
        // Shut by a height, not isHidden: a stack counts an unhidden view only after its next layout, too late for the row's measure.
        let shut = body.heightAnchor.constraint(equalToConstant: 0)
        shut.isActive = !open.contains(key)
        body.alpha = shut.isActive ? 0 : 1
        body.accessibilityElementsHidden = shut.isActive
        row.open = !shut.isActive
        card.add(row)
        card.addArrangedSubview(body)
        row.addAction(UIAction { [weak self, weak row, weak body] _ in
            guard let self, let row, let body else { return }
            let on = !self.open.contains(key)
            if on { self.open.insert(key) } else { self.open.remove(key) }
            shut.isActive = !on
            body.accessibilityElementsHidden = !on
            UIViewPropertyAnimator(duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.28, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
                row.open = on
                body.alpha = on ? 1 : 0
                self.table.performBatchUpdates(nil)
                self.overview.layoutIfNeeded()
            }.startAnimation()
        }, for: .touchUpInside)
    }

    private func stateCard(_ d: PrDetailView) -> PrCard {
        let card = PrCard()
        let count = { (tone: PrTone) in d.checks.filter { $0.chip.tone == tone }.count }
        let (failed, running, passed) = (count(.danger), count(.warning), count(.positive))
        let total = d.checks.count
        if total == 0 {
            card.add(PrCardRow(icon: PrText.icon("minus.circle", 17, tint: Palette.tertiary), title: d.checksEmpty ?? "No checks", identifier: "pr-checks"))
        } else {
            // The core's own verdict: a cancelled check reads as neutral by itself and still fails the run.
            let tone = d.ci.tone
            let title = switch tone {
            case .danger: failed > 0 ? "\(failed) of \(total) checks failing" : "Checks failing"
            case .warning: "Checks running"
            case .positive: "All checks passed"
            case .muted, .merged: "Checks: \(d.ci.label.lowercased())"
            }
            let value = switch tone {
            case .danger: "\(passed) passed"
            case .warning: "\(total - running) of \(total)"
            case .positive, .muted, .merged: "\(total)"
            }
            let row = PrCardRow(icon: PrText.icon(tone.checkSymbol ?? "minus.circle", 17, tint: tone.color), title: title, value: value, folds: true, identifier: "pr-checks", tap: {})
            fold("checks", card, row, d.checks.map { check in
                let url = check.url.flatMap(URL.init(string:)).flatMap { ["http", "https"].contains($0.scheme?.lowercased() ?? "") ? $0 : nil }
                return PrCardRow(icon: PrText.icon(check.chip.tone.checkSymbol ?? "minus.circle", 13, tint: check.chip.tone.color), title: check.name, value: check.chip.label, inner: true, identifier: "pr-check-\(check.name)", tap: url.map { url in { UIApplication.shared.open(url) } })
            })
        }

        let waiting = controls?.reviewers.filter(\.requested) ?? []
        let asked = Set(waiting.map(\.login))
        let verdicts = d.verdicts.filter { !asked.contains($0.login) }
        let people = verdicts.count + waiting.count
        let triage = controls?.canTriage == true && d.isOpen
        let tone = d.review?.tone ?? .muted
        let eye = PrText.icon("eye", 16, tint: d.review?.label == "Awaiting review" ? Palette.secondary : tone.color)
        let title = d.review?.label ?? (people == 0 ? "No reviews yet" : "Awaiting review")
        let row = PrCardRow(icon: eye, title: title, value: people == 0 ? nil : "\(people) reviewer\(people == 1 ? "" : "s")", folds: people > 0 || triage, identifier: "pr-reviewers", tap: people > 0 || triage ? {} : nil)
        if people > 0 || triage {
            var rows: [UIView] = verdicts.map { PrCardRow(icon: PrAvatar($0.login, side: 24), title: $0.login, value: $0.chip.label, tone: $0.chip.tone.color, inner: true) }
            rows += waiting.map { PrCardRow(icon: PrAvatar($0.login, side: 24), title: $0.login, value: "Waiting", inner: true) }
            if triage {
                rows.append(PrCardRow(icon: PrText.icon("plus", 13, .semibold, tint: Palette.accent), title: "Request a review", inner: true, identifier: "pr-request-review") { [weak self] in self?.pickReviewers() })
            }
            fold("reviewers", card, row, rows)
        } else {
            card.add(row)
        }

        if d.isOpen {
            switch d.conflicts {
            case true: card.add(PrCardRow(icon: PrText.icon("exclamationmark.triangle", 16, tint: Palette.danger), title: "Conflicts with \(d.base)", identifier: "pr-conflicts"))
            case false: card.add(PrCardRow(icon: PrText.icon("checkmark.circle", 17, tint: Palette.success), title: "No conflicts with \(d.base)", identifier: "pr-conflicts"))
            default: card.add(PrCardRow(icon: PrText.icon("questionmark.circle", 17, tint: Palette.secondary), title: "GitHub hasn't checked for conflicts yet", identifier: "pr-conflicts"))
            }
        }
        if d.isOpen, controls?.canWrite == true, let methods = controls?.mergeMethods, let first = methods.first {
            let picked = methods.first { $0.method == method } ?? first
            let conflicts = d.conflicts == true
            let draft = d.state.label == "Draft"
            let reason: String? = if conflicts {
                nil
            } else if draft {
                "This pull request is still a draft."
            } else if d.ci.tone == .danger {
                failed == 1 ? "A check is failing." : failed > 1 ? "\(failed) checks are failing." : "Checks are failing."
            } else {
                d.blockers.first.map { $0 + "." }
            }
            let foot = PrMergeFoot(
                title: conflicts ? "Resolve conflicts to merge" : picked.label,
                reason: reason,
                dim: conflicts || reason != nil,
                blocked: conflicts || draft,
                methods: UIMenu(children: methods.map { m in
                    UIAction(title: m.label, state: m.method == picked.method ? .on : .off) { [weak self] _ in
                        self?.method = m.method
                        self?.paintOverview()
                    }
                })
            ) { [weak self] in self?.confirmMerge(picked.method) }
            card.add(foot)
        }
        return card
    }

    private func agentCard(_ d: PrDetailView) -> PrCard {
        let card = PrCard()
        for h in d.handoffs {
            let review = h.kind == .review
            let icon = PrText.icon(review ? "eye" : "wand.and.stars", 16, tint: review ? Palette.secondary : Palette.accent)
            card.add(PrCardRow(icon: icon, title: review ? "Review this pull request" : h.label, detail: review ? nil : "Opens a session with the prompt ready", identifier: "pr-handoff-\(h.kind)") { [weak self] in self?.handoff(h.kind) })
        }
        card.add(PrCardRow(icon: PrText.icon("bubble.left", 16, tint: Palette.secondary), title: "Ask about it", identifier: "pr-ask-row") { [weak self] in self?.ask() })
        return card
    }

    // MARK: Table

    private var waiting: Bool { detail == nil && failure == nil || selected == .code && detail != nil && !codeLoaded }

    private var notice: (String, String)? {
        if detail == nil { return failure.map { ("Couldn't load this pull request", $0) } }
        switch selected {
        case .overview: return nil
        case .code: return codeFailure.map { ("Couldn't load the diff", $0) } ?? (files.isEmpty ? ("No changes to show", "") : nil)
        case .activity: return detail?.activity.isEmpty == true ? ("Nothing said yet", "Comments and reviews show up here.") : nil
        }
    }

    func numberOfSections(in tableView: UITableView) -> Int {
        waiting || notice != nil || selected != .code ? 1 : files.count
    }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        if waiting { return 4 }
        if notice != nil { return 1 }
        return switch selected {
        case .overview: 1
        case .code: files[section].count
        case .activity: detail?.activity.count ?? 0
        }
    }

    func tableView(_ tableView: UITableView, heightForHeaderInSection section: Int) -> CGFloat { .leastNonzeroMagnitude }

    func tableView(_ tableView: UITableView, heightForRowAt indexPath: IndexPath) -> CGFloat {
        guard selected == .overview, !waiting, notice == nil else { return UITableView.automaticDimension }
        return overview.height(tableView.bounds.width - 32)
    }

    func tableView(_ tableView: UITableView, heightForFooterInSection section: Int) -> CGFloat { 14 }

    func tableView(_ tableView: UITableView, viewForFooterInSection section: Int) -> UIView? { UIView() }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        if waiting {
            let cell = tableView.dequeueReusableCell(withIdentifier: PrSkeletonCell.id, for: indexPath) as! PrSkeletonCell
            cell.show(indexPath.row)
            return cell
        }
        if let notice {
            let cell = tableView.dequeueReusableCell(withIdentifier: PrEmptyCell.id, for: indexPath) as! PrEmptyCell
            let failed = failure != nil && detail == nil || codeFailure != nil && selected == .code
            cell.show(notice.0, notice.1, action: failed ? "Try again" : nil) { [weak self] in self?.reload(refresh: true) }
            return cell
        }
        switch selected {
        case .overview:
            return overview
        case .code:
            return DiffPainter.cell(tableView, indexPath, files[indexPath.section][indexPath.row]) { [weak self] cell, thread in self?.paintThread(cell, thread) }
        case .activity:
            let cell = tableView.dequeueReusableCell(withIdentifier: PrActivityCell.id, for: indexPath) as! PrActivityCell
            if let item = detail?.activity[indexPath.row] {
                cell.show(item, buttons: item.thread.map { threadButtons($0, axis: .horizontal) })
            }
            return cell
        }
    }

    func tableView(_ tableView: UITableView, shouldHighlightRowAt indexPath: IndexPath) -> Bool { false }

    private func paintThread(_ cell: UITableViewCell, _ thread: PrThread) {
        var c = UIListContentConfiguration.subtitleCell()
        c.text = "\(thread.comments.first?.author ?? "") · \(thread.resolved ? "Resolved" : "Unresolved")"
        c.textProperties.font = Fonts.ui(.sansSemibold, 13)
        c.secondaryText = thread.comments.map { "\($0.author): \($0.body)" }.joined(separator: "\n")
        c.secondaryTextProperties.font = Fonts.ui(.sans, 13)
        c.directionalLayoutMargins = .init(top: 8, leading: 72, bottom: 8, trailing: 12)
        cell.contentConfiguration = c
        cell.backgroundColor = Palette.color(.cardBackground)
        cell.accessoryView = threadButtons(thread, axis: .vertical)
        cell.accessibilityIdentifier = "pr-line-thread-\(thread.id)"
    }

    private func threadButtons(_ thread: PrThread, axis: NSLayoutConstraint.Axis) -> UIView {
        let reply = UIButton(configuration: .borderless())
        reply.configuration?.title = "Reply"
        reply.accessibilityIdentifier = "pr-reply-\(thread.id)"
        reply.addAction(UIAction { [weak self] _ in self?.reply(thread) }, for: .touchUpInside)
        let resolve = UIButton(configuration: .borderless())
        resolve.configuration?.title = thread.resolved ? "Unresolve" : "Resolve"
        resolve.accessibilityIdentifier = "pr-resolve-\(thread.id)"
        resolve.addAction(UIAction { [weak self] _ in self?.resolve(thread) }, for: .touchUpInside)
        for button in [reply, resolve] {
            button.configuration?.titleLineBreakMode = .byClipping
            button.configuration?.baseForegroundColor = Palette.accent
            button.configuration?.contentInsets = .init(top: 6, leading: axis == .horizontal ? 0 : 8, bottom: 6, trailing: axis == .horizontal ? 16 : 8)
            button.configuration?.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
                var a = attrs
                a.font = Fonts.ui(.sansMedium, 13.5)
                return a
            }
        }
        let stack = UIStackView(arrangedSubviews: axis == .horizontal ? [reply, resolve, UIView()] : [reply, resolve])
        stack.axis = axis
        stack.frame.size = stack.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize)
        return stack
    }

    // MARK: Writing

    private func write(_ toast: String?, _ work: @escaping (PullRequestPage) async throws -> Void) {
        guard let page, !busy else { return }
        busy = true
        Task { @MainActor in
            defer {
                self.busy = false
                self.paintOverview()
                self.table.reloadData()
            }
            do {
                try await work(page)
                if let toast { Toast.show(toast, in: self.view.window) }
            } catch {
                Toast.show(GitText.failure(error, fallback: "GitHub refused the change. Try again."), in: self.view.window)
            }
        }
    }

    private func writeComment() {
        presentSheet(PrWriteSheet(title: "Add comment", placeholder: "Write a comment…", choices: []) { [weak self] _, body in
            guard let self, let page = self.page else { return }
            self.show(try await page.comment(body: body))
            self.table.reloadData()
            Toast.show("Comment posted", in: self.view.window)
        })
    }

    private func writeReview() {
        let judge = detail?.canJudge ?? false
        let choices: [PrWriteSheet.Choice] = [
            .init(title: "Comment", needsText: true),
            .init(title: "Approve", needsText: false, enabled: judge),
            .init(title: "Request changes", needsText: true, enabled: judge),
        ]
        presentSheet(PrWriteSheet(title: "Submit review", placeholder: "Say what you found…", choices: choices) { [weak self] at, body in
            guard let self, let page = self.page else { return }
            self.show(try await page.review(event: [.comment, .approve, .requestChanges][at], body: body))
            self.table.reloadData()
            Toast.show(["Review submitted", "Approved", "Changes requested"][at], in: self.view.window)
        })
    }

    private func reply(_ thread: PrThread) {
        let alert = UIAlertController(title: "Reply", message: thread.line.map { "\(thread.path):\($0)" } ?? thread.path, preferredStyle: .alert)
        alert.addTextField { $0.placeholder = "Reply…"; $0.accessibilityIdentifier = "pr-reply-text" }
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Reply", style: .default) { [weak self, weak alert] _ in
            let body = alert?.textFields?.first?.text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            guard !body.isEmpty else { return }
            self?.write("Reply posted") { page in
                let detail = try await page.reply(threadId: thread.id, body: body)
                self?.show(detail)
            }
        })
        present(alert, animated: true)
    }

    private func resolve(_ thread: PrThread) {
        write(thread.resolved ? "Conversation unresolved" : "Conversation resolved") { [weak self] page in
            let detail = try await page.resolve(threadId: thread.id, resolved: !thread.resolved)
            self?.show(detail)
        }
    }

    private func confirmMerge(_ method: PrMergeMethod) {
        guard let page else { return }
        let confirm = page.mergeConfirm(method: method)
        let alert = UIAlertController(title: confirm.title, message: confirm.message, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: confirm.action, style: .default) { [weak self] _ in
            self?.write("Pull request merged") { page in
                let detail = try await page.merge(method: method)
                self?.show(detail)
            }
        })
        present(alert, animated: true)
    }

    private func pickLabels() {
        guard let controls else { return }
        let picker = PickerSheet(title: "Change labels", search: "Search labels", items: controls.labels.map { .init(id: $0.name, title: $0.name, detail: nil, on: $0.applied) }) { [weak self] item in
            self?.write(item.on ? "Removed \(item.title)" : "Added \(item.title)") { page in
                self?.controls = try await page.setLabel(name: item.id, add: !item.on)
            }
            return !item.on
        }
        presentSheet(picker)
    }

    private func pickReviewers() {
        guard let controls else { return }
        let picker = PickerSheet(title: "Request a review", search: "Search people with access", items: controls.reviewers.map { .init(id: $0.login, title: $0.login, detail: $0.team ? "Team" : nil, on: $0.requested) }) { [weak self] item in
            let team = controls.reviewers.first { $0.login == item.id }?.team ?? false
            self?.write(item.on ? "Review request removed from \(item.title)" : "Review requested from \(item.title)") { page in
                self?.controls = try await page.setReviewer(login: item.id, team: team, add: !item.on)
            }
            return !item.on
        }
        presentSheet(picker)
    }

    private func presentSheet(_ vc: UIViewController) {
        let nav = UINavigationController(rootViewController: vc)
        if let sheet = nav.sheetPresentationController {
            sheet.detents = [.medium(), .large()]
            sheet.prefersGrabberVisible = true
        }
        present(nav, animated: true)
    }

    private func handoff(_ kind: PrHandoffKind) {
        guard let page, let prompt = try? page.handoffPrompt(kind: kind) else { return }
        Task { @MainActor in
            await self.startSession(prompt: prompt, page: page)
        }
    }

    private func ask() {
        guard let page, let context = try? page.askContext() else { return }
        Task { @MainActor in
            await self.startSession(prompt: context.block + "\n\n", page: page)
        }
    }

    private func startSession(prompt: String, page: PullRequestPage) async {
        let project = await page.handoffProject()
        var draft = app.lastDraft
        draft.projectId = project
        draft.hostId = project == nil ? deviceId : nil
        app.lastDraft = draft
        (view.window?.rootViewController as? AppRouter)?.presentNewSession(prompt: prompt)
    }
}

final class PickerSheet: UITableViewController, UISearchResultsUpdating {
    struct Item {
        let id: String
        let title: String
        let detail: String?
        var on: Bool
    }

    private var items: [Item]
    private var query = ""
    private let search: String
    private let toggle: (Item) -> Bool

    init(title: String, search: String, items: [Item], toggle: @escaping (Item) -> Bool) {
        self.items = items
        self.search = search
        self.toggle = toggle
        super.init(style: .insetGrouped)
        self.title = title
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "row")
        tableView.accessibilityIdentifier = "picker-sheet"
        let controller = UISearchController(searchResultsController: nil)
        controller.searchResultsUpdater = self
        controller.obscuresBackgroundDuringPresentation = false
        controller.searchBar.placeholder = search
        navigationItem.searchController = controller
        navigationItem.hidesSearchBarWhenScrolling = false
        navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self] _ in self?.dismiss(animated: true) })
    }

    private var shown: [Int] {
        items.indices.filter { query.isEmpty || items[$0].title.localizedCaseInsensitiveContains(query) }
    }

    func updateSearchResults(for controller: UISearchController) {
        query = controller.searchBar.text ?? ""
        tableView.reloadData()
    }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { shown.count }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let item = items[shown[indexPath.row]]
        let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath)
        var c = UIListContentConfiguration.subtitleCell()
        c.text = item.title
        c.secondaryText = item.detail
        c.secondaryTextProperties.color = Palette.secondary
        cell.contentConfiguration = c
        cell.accessoryType = item.on ? .checkmark : .none
        cell.accessibilityIdentifier = "picker-\(item.id)"
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        let i = shown[indexPath.row]
        items[i].on = toggle(items[i])
        tableView.reloadRows(at: [indexPath], with: .none)
    }
}
