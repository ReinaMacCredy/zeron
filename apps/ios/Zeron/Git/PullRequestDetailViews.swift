import UIKit

/// "#214" over "shop/web", in the middle of the bar.
final class PrNumberPill: UIView {
    private let glass = Glass.surface()
    private let number = PrText.label(Fonts.ui(.sansSemibold, 15), Palette.text)
    private let repository = PrText.label(Fonts.ui(.sans, 11.5), Palette.secondary)

    init() {
        super.init(frame: .zero)
        repository.lineBreakMode = .byTruncatingMiddle
        let stack = UIStackView(arrangedSubviews: [number, repository])
        stack.axis = .vertical
        stack.alignment = .center
        for v in [glass, stack] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
            v.centerXAnchor.constraint(equalTo: centerXAnchor).isActive = true
            v.centerYAnchor.constraint(equalTo: centerYAnchor).isActive = true
        }
        NSLayoutConstraint.activate([
            glass.widthAnchor.constraint(equalTo: widthAnchor),
            glass.heightAnchor.constraint(equalTo: heightAnchor),
            stack.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor, constant: -36),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .header
        accessibilityIdentifier = "pr-number"
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ title: String, _ detail: String) {
        number.text = title
        repository.text = detail
        repository.isHidden = detail.isEmpty
        accessibilityLabel = [title, detail].filter { !$0.isEmpty }.joined(separator: ", ")
        invalidateIntrinsicContentSize()
    }

    override var intrinsicContentSize: CGSize {
        CGSize(width: min(236, ceil(max(number.intrinsicContentSize.width, repository.intrinsicContentSize.width)) + 36), height: 44)
    }

    override func sizeThatFits(_ size: CGSize) -> CGSize { intrinsicContentSize }
}

/// The pull request's title block and its three tabs.
final class PrDetailHead: UIView {
    let tabs = PrSegments(["Overview", "Code", "Activity"])
    private let state = PrText.label(Fonts.ui(.sansMedium, 12.5), Palette.secondary)
    private let changes = PrText.label(Fonts.ui(.sansMedium, 12.5), Palette.secondary)
    private let count = PrText.label(Fonts.ui(.sans, 12.5), Palette.secondary)
    private let title = PrText.label(Fonts.ui(.sansSemibold, 21), Palette.text, lines: 0)
    private let avatar = PrAvatar(side: 20)
    private let author = PrText.label(Fonts.ui(.sansMedium, 12.5), Palette.text)
    private let updated = PrText.label(Fonts.ui(.sans, 12.5), Palette.secondary)
    private let branch = PrText.label(Fonts.ui(.mono, 12), Palette.secondary)
    private let block = UIStackView()

    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 320, height: 64))
        state.accessibilityIdentifier = "pr-status"
        title.accessibilityIdentifier = "pr-title"
        branch.accessibilityIdentifier = "pr-branch"
        branch.lineBreakMode = .byTruncatingMiddle
        let top = UIStackView(arrangedSubviews: [state, changes, count, UIView()])
        top.spacing = 12
        top.alignment = .center
        let by = UIStackView(arrangedSubviews: [avatar, author, UIView(), updated])
        by.spacing = 8
        by.alignment = .center
        for v in [top, title, by, branch] as [UIView] { block.addArrangedSubview(v) }
        block.axis = .vertical
        block.setCustomSpacing(6, after: top)
        block.setCustomSpacing(11, after: title)
        block.setCustomSpacing(10, after: by)
        block.isHidden = true
        let stack = UIStackView(arrangedSubviews: [block, tabs])
        stack.axis = .vertical
        stack.spacing = 18
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        let trailing = stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16)
        trailing.priority = .defaultHigh
        NSLayoutConstraint.activate([
            top.heightAnchor.constraint(equalToConstant: 28),
            stack.topAnchor.constraint(equalTo: topAnchor, constant: 4),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16),
            trailing,
            stack.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -12),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ d: PrDetailView, updated ago: String?) {
        block.isHidden = false
        state.attributedText = GitText.chip(d.state)
        changes.attributedText = GitText.changes(d.changes, font: Fonts.ui(.sansMedium, 12.5))
        count.text = "\(d.fileCount) file\(d.fileCount == 1 ? "" : "s")"
        title.text = d.title
        avatar.show(d.author)
        author.text = d.author
        updated.text = ago.map { "Updated \($0)" }
        let line = NSMutableAttributedString(string: d.base + " ")
        if let arrow = UIImage(systemName: "arrow.left", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .semibold))?.withTintColor(Palette.secondary, renderingMode: .alwaysOriginal) {
            line.append(NSAttributedString(attachment: NSTextAttachment(image: arrow)))
        }
        line.append(NSAttributedString(string: " " + d.head))
        branch.attributedText = line
        branch.accessibilityLabel = "\(d.head) into \(d.base)"
    }
}

/// Cards and headings, one under the other, in the table's one overview row.
final class PrOverviewCell: UITableViewCell {
    private let stack = UIStackView()

    init() {
        super.init(style: .default, reuseIdentifier: nil)
        backgroundConfiguration = .clear()
        selectionStyle = .none
        stack.axis = .vertical
        stack.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: contentView.topAnchor, constant: Self.clear),
            stack.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
        ])
    }

    /// Off the round corners the table cuts its first and last rows with.
    private static let clear: CGFloat = 8

    func height(_ width: CGFloat) -> CGFloat {
        ceil(stack.systemLayoutSizeFitting(CGSize(width: width, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel).height) + 2 * Self.clear
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ parts: [(String?, UIView)]) {
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (heading, view) in parts {
            if let heading {
                let label = PrText.label(Fonts.ui(.sansSemibold, 16), Palette.text)
                label.text = heading
                label.accessibilityTraits = .header
                stack.addArrangedSubview(label)
                stack.setCustomSpacing(10, after: label)
            }
            stack.addArrangedSubview(view)
            stack.setCustomSpacing(20, after: view)
        }
    }
}

final class PrFileRow: UIControl {
    init(_ file: PrFile, tap: @escaping () -> Void) {
        super.init(frame: .zero)
        let dir = (file.path as NSString).deletingLastPathComponent
        let name = NSMutableAttributedString(string: dir.isEmpty ? "" : dir + "/", attributes: [.foregroundColor: Palette.tertiary])
        name.append(NSAttributedString(string: (file.path as NSString).lastPathComponent, attributes: [.foregroundColor: Palette.text]))
        let label = PrText.label(Fonts.ui(.sansMedium, 13.5), Palette.text)
        label.attributedText = name
        label.lineBreakMode = .byTruncatingHead
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        label.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let counts = UILabel()
        counts.attributedText = GitText.changes(([file.additions > 0 || file.deletions == 0 ? "+\(file.additions)" : nil, file.deletions > 0 ? "\u{2212}\(file.deletions)" : nil] as [String?]).compactMap { $0 }.joined(separator: " "), font: Fonts.ui(.sansMedium, 12.5))
        counts.setContentCompressionResistancePriority(.required, for: .horizontal)
        counts.setContentHuggingPriority(.required, for: .horizontal)
        let row = UIStackView(arrangedSubviews: [PrText.icon("doc", 13, tint: Palette.tertiary), label, counts])
        row.spacing = 10
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(greaterThanOrEqualToConstant: 44),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 6),
            row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -6),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityLabel = "\(file.path), \(file.additions) added, \(file.deletions) removed"
        accessibilityIdentifier = "pr-file-\((file.path as NSString).lastPathComponent)"
        addAction(UIAction { _ in tap() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) { fatalError() }

    override var isHighlighted: Bool { didSet { backgroundColor = isHighlighted ? Palette.controlFill : .clear } }
}

final class PrMergeFoot: UIView {
    /// `dim` says GitHub may refuse; `blocked` that it will.
    init(title: String, reason: String?, dim: Bool, blocked: Bool, methods: UIMenu, merge: @escaping () -> Void) {
        super.init(frame: .zero)
        let go = UIButton(configuration: .plain(), primaryAction: UIAction { _ in merge() })
        go.configuration?.title = title
        go.configuration?.image = UIImage(systemName: "arrow.triangle.merge", withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .semibold))
        go.configuration?.imagePadding = 8
        go.configuration?.baseForegroundColor = Palette.background
        go.configuration?.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansSemibold, 15)
            return a
        }
        go.isUserInteractionEnabled = !blocked
        go.accessibilityIdentifier = "pr-merge"
        go.accessibilityLabel = title
        if blocked { go.accessibilityTraits.insert(.notEnabled) }
        let line = UIView()
        line.backgroundColor = Palette.background.withAlphaComponent(0.18)
        line.widthAnchor.constraint(equalToConstant: 1).isActive = true
        let pick = UIButton(type: .custom)
        pick.setImage(UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .bold)), for: .normal)
        pick.tintColor = Palette.background
        pick.menu = methods
        pick.showsMenuAsPrimaryAction = true
        pick.accessibilityLabel = "Merge method"
        pick.accessibilityIdentifier = "pr-merge-method"
        pick.widthAnchor.constraint(equalToConstant: 46).isActive = true
        let bar = UIStackView(arrangedSubviews: [go, line, pick])
        bar.backgroundColor = Palette.text
        bar.layer.cornerRadius = 14
        bar.clipsToBounds = true
        bar.alpha = dim ? 0.45 : 1
        bar.heightAnchor.constraint(equalToConstant: 46).isActive = true
        let why = PrText.label(Fonts.ui(.sans, 12.5), Palette.secondary, lines: 0)
        why.text = reason
        why.isHidden = reason == nil
        why.accessibilityIdentifier = "pr-merge-reason"
        let stack = UIStackView(arrangedSubviews: [bar, why])
        stack.axis = .vertical
        stack.spacing = 8
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: topAnchor, constant: 12),
            stack.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -12),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }
}

final class PrActivityCell: UITableViewCell {
    static let id = "pr-activity"
    private let avatar = PrAvatar(side: 28)
    private let author = PrText.label(Fonts.ui(.sansSemibold, 13), Palette.text)
    private let state = PrText.label(Fonts.ui(.sans, 13), Palette.secondary)
    private let when = PrText.label(Fonts.ui(.sans, 13), Palette.secondary)
    private let place = PrText.label(Fonts.ui(.mono, 11.5), Palette.secondary)
    private let body = PrText.reader()
    private let box = PrCard()
    private let foot = UIStackView()

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundConfiguration = .clear()
        selectionStyle = .none
        place.lineBreakMode = .byTruncatingHead
        when.setContentCompressionResistancePriority(.required, for: .horizontal)
        box.layer.cornerRadius = 16
        box.isLayoutMarginsRelativeArrangement = true
        box.directionalLayoutMargins = .init(top: 10, leading: 13, bottom: 10, trailing: 13)
        box.spacing = 4
        let top = UIStackView(arrangedSubviews: [author, state, UIView(), when])
        top.spacing = 6
        for v in [top, place, body, foot] as [UIView] { box.addArrangedSubview(v) }
        for v in [avatar, box] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        NSLayoutConstraint.activate([
            // Clear of the round corner the table cuts its first row with.
            avatar.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 2),
            avatar.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 8),
            box.leadingAnchor.constraint(equalTo: avatar.trailingAnchor, constant: 10),
            box.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
            box.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 8),
            box.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -8),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ item: PrActivity, buttons: UIView?) {
        avatar.show(item.comment.author)
        author.text = item.comment.author
        when.text = item.comment.when.components(separatedBy: " ").first
        state.text = item.state.map { $0.label.lowercased() } ?? item.thread.map { $0.resolved ? "resolved" : $0.outdated ? "outdated" : "unresolved" }
        state.textColor = item.state?.tone.color ?? (item.thread?.resolved == false ? Palette.warning : Palette.secondary)
        place.isHidden = item.thread == nil
        place.text = item.thread.map { thread in thread.line.map { "\(thread.path):\($0)" } ?? thread.path }
        let text = NSMutableAttributedString(attributedString: PrText.body(item.comment.body, size: 14.5))
        for reply in item.thread?.comments.dropFirst() ?? [] {
            text.append(NSAttributedString(string: "\n\n\(reply.author) ", attributes: [.font: Fonts.ui(.sansSemibold, 13), .foregroundColor: Palette.text]))
            text.append(NSAttributedString(string: reply.when + "\n", attributes: [.font: Fonts.ui(.sans, 12), .foregroundColor: Palette.secondary]))
            text.append(PrText.body(reply.body, size: 14.5))
        }
        body.attributedText = text
        body.isHidden = text.length == 0
        foot.arrangedSubviews.forEach { $0.removeFromSuperview() }
        foot.isHidden = buttons == nil
        if let buttons { foot.addArrangedSubview(buttons) }
        accessibilityIdentifier = "pr-activity-\(item.id)"
    }
}

/// A comment or a review, written before it is sent.
final class PrWriteSheet: UIViewController, UITextViewDelegate {
    struct Choice {
        let title: String
        let needsText: Bool
        var enabled = true
    }

    private let placeholderText: String
    private let choices: [Choice]
    private let send: (Int, String) async throws -> Void
    private let input = UITextView()
    private let placeholder = PrText.label(Fonts.ui(.sans, 16), Palette.tertiary)
    private lazy var picker = UISegmentedControl(items: choices.map(\.title))
    private lazy var sendItem = UIBarButtonItem(title: "Send", primaryAction: UIAction { [weak self] _ in self?.submit() })
    private var sending = false
    private var clearsKeyboard: NSLayoutConstraint?
    private var held: NSLayoutConstraint?

    init(title: String, placeholder: String, choices: [Choice], send: @escaping (Int, String) async throws -> Void) {
        placeholderText = placeholder
        self.choices = choices
        self.send = send
        super.init(nibName: nil, bundle: nil)
        self.title = title
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .cancel, primaryAction: UIAction { [weak self] _ in self?.dismiss(animated: true) })
        sendItem.style = .prominent
        sendItem.accessibilityIdentifier = "pr-send"
        navigationItem.rightBarButtonItem = sendItem
        input.font = Fonts.ui(.sans, 16)
        input.textColor = Palette.text
        input.backgroundColor = Palette.controlFill
        input.layer.cornerRadius = 16
        input.textContainerInset = .init(top: 12, left: 9, bottom: 12, right: 9)
        input.delegate = self
        input.accessibilityIdentifier = "pr-comment"
        placeholder.text = placeholderText
        placeholder.isAccessibilityElement = false
        picker.selectedSegmentIndex = 0
        picker.isHidden = choices.isEmpty
        picker.accessibilityIdentifier = "pr-review-kind"
        for (i, choice) in choices.enumerated() { picker.setEnabled(choice.enabled, forSegmentAt: i) }
        picker.addAction(UIAction { [weak self] _ in self?.paint() }, for: .valueChanged)
        let stack = UIStackView(arrangedSubviews: [picker, input])
        stack.axis = .vertical
        stack.spacing = 12
        for v in [stack, placeholder] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(v)
        }
        clearsKeyboard = stack.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor, constant: -12)
        held = stack.heightAnchor.constraint(equalToConstant: 0)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 8),
            stack.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),
            stack.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),
            placeholder.leadingAnchor.constraint(equalTo: input.leadingAnchor, constant: 14),
            placeholder.topAnchor.constraint(equalTo: input.topAnchor, constant: 12),
        ])
        paint()
        input.becomeFirstResponder()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        held?.isActive = false
        clearsKeyboard?.isActive = true
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        // (The guide runs up the sheet as it leaves the screen, and would fold the field away.)
        clearsKeyboard?.isActive = false
        if let stack = input.superview { held?.constant = stack.bounds.height }
        held?.isActive = true
    }

    func textViewDidChange(_ textView: UITextView) { paint() }

    private var text: String { input.text.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func paint() {
        placeholder.isHidden = !input.text.isEmpty
        let needs = choices.isEmpty || choices[picker.selectedSegmentIndex].needsText
        sendItem.isEnabled = !sending && (!needs || !text.isEmpty)
        isModalInPresentation = !text.isEmpty
    }

    private func submit() {
        sending = true
        paint()
        Task { @MainActor in
            do {
                try await send(max(0, picker.selectedSegmentIndex), text)
                self.dismiss(animated: true)
            } catch {
                self.sending = false
                self.paint()
                Toast.show(GitText.failure(error, fallback: "GitHub refused it. Try again."), in: self.view.window)
            }
        }
    }
}
