import UIKit

final class QuestionPanel: UIView, UITextFieldDelegate, UITextViewDelegate {
    typealias Answers = [(questionId: String, labels: [String])]

    /// No answers at all is a skip. False: it did not go out, and the panel stays open for another try.
    var onSubmit: ((Answers) -> Bool)?
    var onResize: (() -> Void)?
    /// Folds the panel away without answering; without it there is no chevron.
    var onFold: (() -> Void)? { didSet { fold.isHidden = onFold == nil } }
    var onOpenThread: (() -> Void)?
    var quickAnswer = true
    /// Why it can't be answered here.
    var note: String?

    struct Draft {
        var page = 0
        var picks: [String: Set<String>] = [:]
        var custom: [String: String] = [:]
    }

    private let bare: Bool
    private let card = Glass.surface(radius: 26)
    private let dots = UIStackView()
    private let header = UILabel()
    private let fold = UIButton(type: .system)
    private let scroll = TopFadeScrollView()
    private let body = UIStackView()
    private let question = UILabel()
    private let command = UILabel()
    private let well = UIView()
    private let reason = UILabel()
    private let below = UIButton(type: .system)
    private let options = UIStackView()
    private let other = UITextField()
    private let editor = UITextView()
    private let footer = UIStackView()
    private let rule = UIView()
    private let skip = UIButton(type: .system)
    private let openThread = UIButton(type: .system)
    private lazy var send = AskButton(.solid, radius: nil) { [weak self] in self?.advance() }
    private let verdict = UIStackView()
    private lazy var deny = AskButton(.soft, radius: 14) { [weak self] in self?.decide(allow: false) }
    private lazy var allow = AskButton(.solid, radius: 14) { [weak self] in self?.decide(allow: true) }
    private var rows: [AskOption] = []
    private weak var pressed: AskButton?

    private(set) var ask: SessionChrome.Ask?
    private var page = 0
    private var picks: [String: Set<String>] = [:]
    private var custom: [String: String] = [:]

    var draft: Draft { Draft(page: page, picks: picks, custom: custom) }

    /// Bare, it draws no card of its own: it stands in one, under the name of its thread.
    init(bare: Bool = false) {
        self.bare = bare
        super.init(frame: .zero)
        build()
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: QuestionPanel, _) in self.render() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private func build() {
        header.textColor = Palette.secondary
        question.textColor = Palette.text
        question.numberOfLines = 0
        command.textColor = Palette.color(.codeText)
        command.numberOfLines = 0
        command.lineBreakMode = .byCharWrapping
        command.translatesAutoresizingMaskIntoConstraints = false
        well.backgroundColor = Palette.controlFill
        well.layer.cornerRadius = 12
        well.layer.cornerCurve = .continuous
        well.addSubview(command)
        reason.textColor = Palette.secondary
        reason.numberOfLines = 0
        dots.spacing = 5
        dots.alignment = .center
        for v in [options, body] {
            v.axis = .vertical
            v.spacing = 7
        }
        for v in [other, editor] as [UIView] {
            v.backgroundColor = Palette.controlFill
            v.layer.cornerRadius = 14
            v.layer.cornerCurve = .continuous
        }
        other.textColor = Palette.text
        other.tintColor = Palette.accent
        other.leftView = UIView(frame: CGRect(x: 0, y: 0, width: 13, height: 1))
        other.leftViewMode = .always
        other.rightView = UIView(frame: CGRect(x: 0, y: 0, width: 13, height: 1))
        other.rightViewMode = .always
        other.returnKeyType = .done
        other.delegate = self
        other.addAction(UIAction { [weak self] _ in self?.typed(self?.other.text) }, for: .editingChanged)
        other.accessibilityIdentifier = "question-other"
        editor.textColor = Palette.text
        editor.tintColor = Palette.accent
        editor.textContainerInset = UIEdgeInsets(top: 12, left: 8, bottom: 12, right: 8)
        editor.delegate = self
        editor.accessibilityIdentifier = "question-editor"

        var chevron = UIButton.Configuration.filled()
        chevron.image = UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12.5, weight: .semibold))
        chevron.baseForegroundColor = Palette.secondary
        chevron.baseBackgroundColor = Palette.controlFill
        chevron.cornerStyle = .capsule
        chevron.contentInsets = .zero
        fold.configuration = chevron
        fold.isHidden = true
        fold.accessibilityLabel = "Hide question"
        fold.accessibilityIdentifier = "question-fold"
        fold.addAction(UIAction { [weak self] _ in self?.onFold?() }, for: .touchUpInside)

        skip.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            if self.page > 0 { self.go(-1) } else { self.submit([]) }
        }, for: .touchUpInside)
        openThread.accessibilityIdentifier = "question-open-thread"
        openThread.addAction(UIAction { [weak self] _ in self?.onOpenThread?() }, for: .touchUpInside)
        for b in [skip, openThread] {
            b.configuration = .plain()
            b.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        send.setContentCompressionResistancePriority(.required, for: .horizontal)
        let gap = UIView()
        gap.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)
        for v in [skip, openThread, gap, send] as [UIView] { footer.addArrangedSubview(v) }
        footer.spacing = 8
        footer.alignment = .center
        footer.isLayoutMarginsRelativeArrangement = true
        footer.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 9, leading: 16, bottom: 12, trailing: 12)
        rule.backgroundColor = Palette.hairline
        rule.translatesAutoresizingMaskIntoConstraints = false
        footer.addSubview(rule)
        verdict.spacing = 8
        verdict.distribution = .fillEqually
        verdict.isLayoutMarginsRelativeArrangement = true
        verdict.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 2, leading: 16, bottom: 12, trailing: 16)
        for v in [deny, allow] { verdict.addArrangedSubview(v) }

        for v in [question, well, reason, options, other, editor] as [UIView] { body.addArrangedSubview(v) }
        body.setCustomSpacing(12, after: question)
        body.setCustomSpacing(10, after: well)
        scroll.showsVerticalScrollIndicator = false
        scroll.alwaysBounceVertical = false
        scroll.keyboardDismissMode = .interactive
        scroll.contentInsetAdjustmentBehavior = .never
        scroll.addSubview(body)

        let head = UIStackView(arrangedSubviews: [dots, header])
        head.spacing = 8
        head.alignment = .center
        let foot = UIStackView(arrangedSubviews: [verdict, footer])
        foot.axis = .vertical
        var pill = UIButton.Configuration.filled()
        pill.image = UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10.5, weight: .semibold))
        pill.imagePlacement = .trailing
        pill.imagePadding = 5
        pill.baseForegroundColor = Palette.background
        pill.baseBackgroundColor = Palette.text
        pill.cornerStyle = .capsule
        pill.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 12, bottom: 6, trailing: 11)
        below.configuration = pill
        below.isHidden = true
        below.accessibilityIdentifier = "question-below"
        below.addAction(UIAction { [weak self] _ in self?.pageDown() }, for: .touchUpInside)
        scroll.onLayout = { [weak self] in self?.markBelow() }
        for v in [scroll, below, head, foot, fold] as [UIView] { content.addSubview(v) }
        for v in [card, head, scroll, below, body, foot, fold] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        if !bare {
            addSubview(card)
            NSLayoutConstraint.activate([
                card.topAnchor.constraint(equalTo: topAnchor),
                card.leadingAnchor.constraint(equalTo: leadingAnchor),
                card.trailingAnchor.constraint(equalTo: trailingAnchor),
                card.bottomAnchor.constraint(equalTo: bottomAnchor),
            ])
        }
        // The question and its answers give way first; what is above and below them stays in view.
        let whole = scroll.frameLayoutGuide.heightAnchor.constraint(equalTo: scroll.contentLayoutGuide.heightAnchor)
        whole.priority = UILayoutPriority(500)
        NSLayoutConstraint.activate([
            command.topAnchor.constraint(equalTo: well.topAnchor, constant: 11),
            command.bottomAnchor.constraint(equalTo: well.bottomAnchor, constant: -11),
            command.leadingAnchor.constraint(equalTo: well.leadingAnchor, constant: 13),
            command.trailingAnchor.constraint(equalTo: well.trailingAnchor, constant: -13),
            head.topAnchor.constraint(equalTo: content.topAnchor, constant: 13),
            head.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 16),
            head.trailingAnchor.constraint(lessThanOrEqualTo: fold.leadingAnchor, constant: -8),
            fold.centerYAnchor.constraint(equalTo: head.centerYAnchor),
            fold.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -10),
            fold.widthAnchor.constraint(equalToConstant: 36),
            fold.heightAnchor.constraint(equalToConstant: 36),
            scroll.topAnchor.constraint(equalTo: head.bottomAnchor),
            scroll.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            whole,
            body.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 6),
            body.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -12),
            body.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 16),
            body.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -16),
            below.centerXAnchor.constraint(equalTo: scroll.centerXAnchor),
            below.bottomAnchor.constraint(equalTo: scroll.bottomAnchor, constant: -8),
            foot.topAnchor.constraint(equalTo: scroll.bottomAnchor),
            foot.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            foot.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            foot.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            rule.topAnchor.constraint(equalTo: footer.topAnchor),
            rule.leadingAnchor.constraint(equalTo: footer.leadingAnchor),
            rule.trailingAnchor.constraint(equalTo: footer.trailingAnchor),
            rule.heightAnchor.constraint(equalToConstant: 0.75),
            other.heightAnchor.constraint(greaterThanOrEqualToConstant: 46),
            editor.heightAnchor.constraint(equalToConstant: 140),
            send.heightAnchor.constraint(greaterThanOrEqualToConstant: 40),
            deny.heightAnchor.constraint(greaterThanOrEqualToConstant: 46),
        ])
    }

    /// Keyed by the request: the same words asked again are a new question, and what was picked for a
    /// request stays while it is open.
    func configure(_ next: SessionChrome.Ask, resuming draft: Draft? = nil) {
        guard next != ask else { return }
        if next.id != ask?.id {
            page = draft?.page ?? 0
            picks = draft?.picks ?? [:]
            custom = draft?.custom ?? [:]
            scroll.contentOffset = .zero
        }
        for q in next.questions where custom[q.id] == nil { custom[q.id] = q.prefill ?? "" }
        ask = next
        page = min(page, next.questions.count - 1)
        render()
    }

    /// The question on screen, for the bar the panel folds into.
    var headline: String {
        guard let q = current else { return "" }
        guard ask?.approval != nil, let command = q.command else { return q.text }
        return "\(lead(q)) \(command)"
    }

    private var content: UIView { bare ? self : card.contentView }

    private var items: [SessionChrome.Question] { ask?.questions ?? [] }

    private var current: SessionChrome.Question? { items.indices.contains(page) ? items[page] : nil }

    private func render() {
        guard let q = current else { return }
        header.font = Fonts.ui(.sansMedium, TypeScale.size(12.5))
        question.font = Fonts.ui(.sansSemibold, TypeScale.size(17))
        other.font = Fonts.ui(.sans, TypeScale.size(15.5))
        editor.font = Fonts.ui(.sans, TypeScale.size(15.5))
        other.attributedPlaceholder = NSAttributedString(string: "Type my own…", attributes: [.foregroundColor: Palette.tertiary])
        let name = q.header.isEmpty ? "Question" : q.header
        header.text = items.count > 1 ? "\(name) · \(page + 1) of \(items.count)" : name
        renderDots()
        // A typed answer would cross the relay in the chat document, so a secret is entered on the Mac.
        question.text = q.secretNote.map { "\(q.text)\n\n\($0)" } ?? q.text
        let line = ask?.approval != nil ? q.command : nil
        if let line {
            command.font = Fonts.ui(.mono, TypeScale.size(14))
            command.text = line
            question.text = lead(q)
        }
        well.isHidden = line == nil
        var more = AttributedString("More below")
        more.font = Fonts.ui(.sansMedium, TypeScale.size(13))
        below.configuration?.attributedTitle = more
        reason.font = Fonts.ui(.sans, TypeScale.size(14))
        reason.text = note
        reason.isHidden = note == nil

        let approval = quickAnswer ? ask?.approval : nil
        let answerable = quickAnswer && !q.secret && approval == nil
        rows.forEach { $0.removeFromSuperview() }
        rows = !answerable ? [] : q.options.enumerated().map { i, option in
            let row = AskOption(option, square: q.multiSelect)
            row.setPicked(picks[q.id]?.contains(option) == true, animated: false)
            row.accessibilityIdentifier = "question-option-\(i)"
            row.addAction(UIAction { [weak self] _ in self?.pick(option) }, for: .touchUpInside)
            options.addArrangedSubview(row)
            return row
        }
        options.isHidden = rows.isEmpty
        other.isHidden = !answerable || q.multiline
        editor.isHidden = !answerable || !q.multiline
        if other.text != custom[q.id] { other.text = custom[q.id] }
        if editor.text != custom[q.id] { editor.text = custom[q.id] }

        deny.setTitle("Deny", size: 15.5)
        allow.setTitle("Allow", size: 15.5)
        verdict.isHidden = approval == nil
        if let approval {
            deny.accessibilityIdentifier = "question-option-\(approval.deny)"
            allow.accessibilityIdentifier = "question-option-\(approval.allow)"
        }
        send.isHidden = quickAnswer && !answerable
        send.setTitle(!quickAnswer ? "Open thread" : page == items.count - 1 ? "Send" : "Next", size: 15)
        send.accessibilityIdentifier = quickAnswer ? "question-next" : "question-open-thread"
        send.setReady(!quickAnswer || answered(q), animated: false)
        skip.isHidden = page == 0 && !answerable
        setTitle(skip, page > 0 ? "Back" : "Skip")
        skip.accessibilityIdentifier = page > 0 ? "question-back" : "question-skip"
        openThread.isHidden = onOpenThread == nil || !quickAnswer
        setTitle(openThread, "Open thread")
        footer.isHidden = skip.isHidden && openThread.isHidden && send.isHidden
        rule.isHidden = approval != nil
        footer.directionalLayoutMargins.top = approval == nil ? 9 : 0
        verdict.directionalLayoutMargins.bottom = footer.isHidden ? 12 : 2
    }

    /// An approval's words up to its command, which stands in a box of its own.
    private func lead(_ q: SessionChrome.Question) -> String {
        q.text.prefix { $0 != "`" }.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func renderDots() {
        dots.arrangedSubviews.forEach { $0.removeFromSuperview() }
        dots.isHidden = items.count < 2
        guard items.count > 1 else { return }
        for i in items.indices {
            let dot = UIView()
            dot.backgroundColor = i == page ? Palette.accent : Palette.controlFillStrong
            dot.layer.cornerRadius = 3
            dot.heightAnchor.constraint(equalToConstant: 6).isActive = true
            dot.widthAnchor.constraint(equalToConstant: i == page ? 16 : 6).isActive = true
            dots.addArrangedSubview(dot)
        }
    }

    private func setTitle(_ button: UIButton, _ text: String) {
        var title = AttributedString(text)
        title.font = Fonts.ui(.sansMedium, TypeScale.size(14.5))
        button.configuration?.attributedTitle = title
        button.configuration?.baseForegroundColor = Palette.secondary
        button.configuration?.titleLineBreakMode = .byTruncatingTail
        button.configuration?.contentInsets = NSDirectionalEdgeInsets(top: 9, leading: 0, bottom: 9, trailing: 10)
    }

    private func answered(_ q: SessionChrome.Question) -> Bool {
        q.multiline || !(picks[q.id] ?? []).isEmpty || !(custom[q.id] ?? "").trimmingCharacters(in: .whitespaces).isEmpty
    }

    private func pick(_ option: String) {
        guard let q = current else { return }
        UISelectionFeedbackGenerator().selectionChanged()
        var set = picks[q.id] ?? []
        if q.multiSelect {
            if set.contains(option) { set.remove(option) } else { set.insert(option) }
        } else {
            set = [option]
        }
        picks[q.id] = set
        for (row, text) in zip(rows, q.options) { row.setPicked(set.contains(text), animated: true) }
        send.setReady(answered(q), animated: true)
    }

    private func typed(_ text: String?) {
        guard let q = current else { return }
        custom[q.id] = text
        if send.isEnabled != answered(q) { send.setReady(answered(q), animated: true) }
    }

    func textViewDidChange(_ textView: UITextView) { typed(textView.text) }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        advance()
        return true
    }

    private var field: UIView? { [other, editor].first { $0.isFirstResponder } }

    private var laidOutHeight: CGFloat = 0

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.height != laidOutHeight else { return }
        laidOutHeight = bounds.height
        content.layoutIfNeeded()
        reveal()
    }

    func textFieldDidBeginEditing(_ textField: UITextField) { reveal() }
    func textViewDidBeginEditing(_ textView: UITextView) { reveal() }

    /// An approval too long for the card says so: what it allows is read before Allow is pressed.
    private func markBelow() {
        let hidden = ask?.approval == nil || scroll.contentSize.height - scroll.bounds.maxY < 16
        if below.isHidden != hidden { below.isHidden = hidden }
    }

    private func pageDown() {
        let end = scroll.contentSize.height - scroll.bounds.height
        let next = min(end, scroll.contentOffset.y + scroll.bounds.height - 48)
        scroll.setContentOffset(CGPoint(x: 0, y: next), animated: !UIAccessibility.isReduceMotionEnabled)
    }

    private func reveal() {
        guard let field else { return }
        let end = field.convert(field.bounds, to: scroll).maxY + 12
        let top = end - scroll.bounds.height
        if top > scroll.contentOffset.y { scroll.contentOffset.y = top }
    }

    private func go(_ delta: Int) {
        endEditing(true)
        page = max(0, min(items.count - 1, page + delta))
        UIView.transition(with: content, duration: UIAccessibility.isReduceMotionEnabled ? Ease.reduced : 0.2, options: [.transitionCrossDissolve, .allowUserInteraction]) {
            self.render()
            self.scroll.contentOffset = .zero
            UIView.performWithoutAnimation { self.body.layoutIfNeeded() }
        }
        onResize?()
    }

    private func advance() {
        guard quickAnswer else { return onOpenThread?() ?? () }
        guard let q = current, !q.secret, answered(q) else { return }
        if page < items.count - 1 { return go(1) }
        submit(from: send, items.map { q in
            var labels = q.options.filter { (picks[q.id] ?? []).contains($0) }
            if q.multiline {
                labels.append(custom[q.id] ?? "")
            } else if let c = custom[q.id]?.trimmingCharacters(in: .whitespaces), !c.isEmpty {
                labels.append(c)
            }
            return (q.id, labels)
        })
    }

    private func decide(allow: Bool) {
        guard let approval = ask?.approval, let q = current else { return }
        submit(from: allow ? self.allow : deny, [(q.id, [q.options[Int(allow ? approval.allow : approval.deny)]])])
    }

    private func submit(from button: AskButton? = nil, _ answers: Answers) {
        pressed = button
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        if onSubmit?(answers) == false { UINotificationFeedbackGenerator().notificationOccurred(.error) }
    }

    /// The button that sent the answer says so, for as long as the panel still stands.
    func confirm() { pressed?.confirm() }

    func refuse() { pressed?.shake() }
}

final class QueuePanel: UIView {
    var onAction: ((String, QueueAction) -> Void)?
    var loadImage: ((String, UIImageView) -> Void)?
    private let card = Glass.surface(radius: 20)
    private let stack = UIStackView()
    private(set) var items: [SessionChrome.QueuedItem] = []

    override init(frame: CGRect) {
        super.init(frame: frame)
        card.translatesAutoresizingMaskIntoConstraints = false
        addSubview(card)
        stack.axis = .vertical
        stack.spacing = 0
        stack.translatesAutoresizingMaskIntoConstraints = false
        card.contentView.addSubview(stack)
        NSLayoutConstraint.activate([
            card.topAnchor.constraint(equalTo: topAnchor),
            card.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            card.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            card.bottomAnchor.constraint(equalTo: bottomAnchor),
            stack.topAnchor.constraint(equalTo: card.contentView.topAnchor, constant: 4),
            stack.leadingAnchor.constraint(equalTo: card.contentView.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: card.contentView.trailingAnchor),
            stack.bottomAnchor.constraint(equalTo: card.contentView.bottomAnchor, constant: -4),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ items: [SessionChrome.QueuedItem]) {
        guard items != self.items else { return }
        self.items = items
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (i, item) in items.prefix(3).enumerated() {
            stack.addArrangedSubview(row(item, index: i, count: items.count))
        }
        if items.count > 3 {
            let more = UILabel()
            more.text = "+\(items.count - 3) more queued"
            more.font = Fonts.ui(.sansMedium, 12.5)
            more.textColor = Palette.tertiary
            more.textAlignment = .center
            more.heightAnchor.constraint(equalToConstant: 24).isActive = true
            stack.addArrangedSubview(more)
        }
    }

    private func row(_ item: SessionChrome.QueuedItem, index: Int, count: Int) -> UIView {
        let v = UIView()
        v.heightAnchor.constraint(equalToConstant: item.from == nil ? 40 : 52).isActive = true
        let icon = UIImageView(image: UIImage(systemName: "clock", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .medium)))
        icon.tintColor = Palette.tertiary
        let thumb = UIImageView(image: item.thumbnail)
        thumb.contentMode = .scaleAspectFill
        thumb.clipsToBounds = true
        thumb.layer.cornerRadius = 6
        thumb.backgroundColor = Palette.controlFill
        let hasThumb = item.thumbnail != nil || item.image != nil
        thumb.isHidden = !hasThumb
        if item.thumbnail == nil, let image = item.image { loadImage?(image, thumb) }
        let label = FadingLabel()
        label.text = item.gate.map { "\($0) · \(item.text)" } ?? item.text
        label.font = Fonts.ui(.sans, 15)
        label.textColor = Palette.text
        let from = UILabel()
        from.text = item.from
        from.font = Fonts.ui(.sans, 12)
        from.textColor = Palette.tertiary
        from.isHidden = item.from == nil
        let text = UIStackView(arrangedSubviews: [label, from])
        text.axis = .vertical
        text.spacing = 1
        var sendConfig = UIButton.Configuration.plain()
        sendConfig.image = UIImage(systemName: "arrow.up.circle.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 20, weight: .regular))
        sendConfig.baseForegroundColor = Palette.text
        let send = UIButton(configuration: sendConfig, primaryAction: UIAction { [weak self] _ in
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            self?.onAction?(item.id, .sendNow)
        })
        send.isEnabled = item.action != nil
        send.accessibilityLabel = switch item.action {
        case .steer?: "Steer"
        case .sendNext?: "Send next"
        case .sendNow?: "Send now"
        case nil: "Send"
        }
        send.accessibilityHint = switch item.action {
        case .steer?: "Keeps the current work running"
        case .sendNext?: "Sends when the current turn ends; this agent cannot steer mid-turn"
        case .sendNow?: "Stops the current turn to send the attachments"
        case nil: nil
        }
        var moreConfig = UIButton.Configuration.plain()
        moreConfig.image = UIImage(systemName: "ellipsis", withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .semibold))
        moreConfig.baseForegroundColor = Palette.secondary
        let more = UIButton(configuration: moreConfig)
        more.accessibilityLabel = "More queue actions"
        more.showsMenuAsPrimaryAction = true
        more.menu = UIMenu(children: [
            UIAction(title: "Edit", image: UIImage(systemName: "pencil")) { [weak self] _ in self?.onAction?(item.id, .edit) },
            UIAction(title: "Move Up", image: UIImage(systemName: "arrow.up"), attributes: index == 0 ? .disabled : []) { [weak self] _ in self?.onAction?(item.id, .moveUp) },
            UIAction(title: "Move Down", image: UIImage(systemName: "arrow.down"), attributes: index == count - 1 ? .disabled : []) { [weak self] _ in self?.onAction?(item.id, .moveDown) },
            UIAction(title: "Remove", image: UIImage(systemName: "trash"), attributes: .destructive) { [weak self] _ in self?.onAction?(item.id, .remove) },
        ])
        for s in [icon, thumb, text, send, more] {
            s.translatesAutoresizingMaskIntoConstraints = false
            v.addSubview(s)
        }
        // A long message fades inside the row; it must never outweigh the
        // row's width (it used to stretch the row past the card and push the
        // send / more buttons off the edge).
        for l in [text, label, from] {
            l.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            l.setContentHuggingPriority(.defaultLow, for: .horizontal)
        }
        for b in [icon, send, more] {
            b.setContentCompressionResistancePriority(.required, for: .horizontal)
            b.setContentHuggingPriority(.required, for: .horizontal)
        }
        NSLayoutConstraint.activate([
            icon.leadingAnchor.constraint(equalTo: v.leadingAnchor, constant: 14),
            icon.centerYAnchor.constraint(equalTo: v.centerYAnchor),
            thumb.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 8),
            thumb.centerYAnchor.constraint(equalTo: v.centerYAnchor),
            thumb.widthAnchor.constraint(equalToConstant: hasThumb ? 26 : 0),
            thumb.heightAnchor.constraint(equalToConstant: 26),
            text.leadingAnchor.constraint(equalTo: thumb.trailingAnchor, constant: hasThumb ? 8 : 0),
            text.centerYAnchor.constraint(equalTo: v.centerYAnchor),
            // Equal, not at-most: every horizontal priority on the text is
            // low, so at-most let Auto Layout collapse it to zero width.
            text.trailingAnchor.constraint(equalTo: send.leadingAnchor, constant: -4),
            send.trailingAnchor.constraint(equalTo: more.leadingAnchor),
            send.centerYAnchor.constraint(equalTo: v.centerYAnchor),
            more.trailingAnchor.constraint(equalTo: v.trailingAnchor, constant: -4),
            more.centerYAnchor.constraint(equalTo: v.centerYAnchor),
        ])
        return v
    }
}
