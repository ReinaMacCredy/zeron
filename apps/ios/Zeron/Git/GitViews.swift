import UIKit

final class GitHead: UIView {
    let branch = GitBranchChip()
    let changes = PaneChip(title: "Changes")
    let history = PaneChip(title: "History")
    let place = UILabel()
    let banner = UILabel()
    let all = UIButton(type: .custom)
    private let files = UILabel()
    private let ahead = UILabel()
    private let summary = UIStackView()

    init() {
        super.init(frame: .zero)
        branch.accessibilityIdentifier = "git-checkout"
        changes.accessibilityIdentifier = "git-mode-changes"
        history.accessibilityIdentifier = "git-mode-history"
        place.textColor = Palette.secondary
        banner.textColor = Palette.warning
        banner.numberOfLines = 0
        banner.accessibilityIdentifier = "git-agent-banner"
        files.accessibilityIdentifier = "git-summary"
        files.adjustsFontSizeToFitWidth = true
        files.minimumScaleFactor = 0.7
        ahead.textColor = Palette.secondary
        ahead.accessibilityIdentifier = "git-ahead"
        all.titleLabel?.adjustsFontSizeToFitWidth = true
        all.setTitleColor(Palette.accent, for: .normal)
        for v in [ahead, all] as [UIView] {
            v.setContentCompressionResistancePriority(.required, for: .horizontal)
            v.setContentHuggingPriority(.required, for: .horizontal)
        }
        let chips = UIStackView(arrangedSubviews: [branch, UIView(), changes, history])
        chips.alignment = .center
        chips.setCustomSpacing(8, after: branch)
        chips.setCustomSpacing(8, after: changes)
        for v in [files, UIView(), ahead, all] { summary.addArrangedSubview(v) }
        summary.spacing = 10
        summary.alignment = .center
        let inset = UIStackView(arrangedSubviews: [place, banner, summary])
        inset.axis = .vertical
        inset.isLayoutMarginsRelativeArrangement = true
        inset.directionalLayoutMargins = .init(top: 0, leading: 4, bottom: 0, trailing: 4)
        inset.setCustomSpacing(6, after: place)
        let stack = UIStackView(arrangedSubviews: [chips, inset])
        stack.axis = .vertical
        stack.spacing = 8
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        let trailing = stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14)
        trailing.priority = UILayoutPriority(999)
        NSLayoutConstraint.activate([
            chips.heightAnchor.constraint(equalToConstant: 38),
            summary.heightAnchor.constraint(greaterThanOrEqualToConstant: 34),
            stack.topAnchor.constraint(equalTo: topAnchor, constant: 14),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            trailing,
            stack.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(files count: Int, additions: UInt32, deletions: UInt32, ahead: UInt32, behind: UInt32, allStaged: Bool) {
        let font = PaneFont.ui(.sans, 13.5)
        place.font = PaneFont.ui(.sans, 12.5)
        banner.font = PaneFont.ui(.sans, 13)
        summary.isHidden = count == 0
        let text = NSMutableAttributedString(string: "\(count) file\(count == 1 ? "" : "s") changed  ", attributes: [.font: font, .foregroundColor: Palette.secondary])
        text.append(GitText.both(additions, deletions))
        files.attributedText = text
        self.ahead.font = font
        self.ahead.text = [ahead > 0 ? "\(ahead) ahead" : nil, behind > 0 ? "\(behind) behind" : nil].compactMap { $0 }.joined(separator: " · ")
        self.ahead.isHidden = ahead == 0 && behind == 0
        all.titleLabel?.font = PaneFont.ui(.sansMedium, 13.5)
        all.setTitle(allStaged ? "Unstage all" : "Stage all", for: .normal)
        all.accessibilityIdentifier = allStaged ? "git-unstage-all" : "git-stage-all"
    }
}

final class GitBranchChip: UIButton {
    private let name = UILabel()

    init() {
        super.init(frame: .zero)
        backgroundColor = Palette.controlFill
        layer.cornerRadius = 19
        showsMenuAsPrimaryAction = true
        let icon = UIImageView(image: BranchIcon.sized(15))
        icon.tintColor = Palette.text
        let chevron = UIImageView(image: UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .semibold)))
        chevron.tintColor = Palette.tertiary
        for v in [icon, chevron] {
            v.setContentCompressionResistancePriority(.required, for: .horizontal)
            v.setContentHuggingPriority(.required, for: .horizontal)
        }
        name.textColor = Palette.text
        name.lineBreakMode = .byTruncatingMiddle
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        name.setContentHuggingPriority(.required, for: .horizontal)
        let row = UIStackView(arrangedSubviews: [icon, name, chevron])
        row.spacing = 8
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 38),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 13),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -13),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    override var intrinsicContentSize: CGSize { CGSize(width: UIView.noIntrinsicMetric, height: 38) }

    func show(_ branch: String) {
        name.font = PaneFont.ui(.mono, 13.5, atMost: 1.3)
        name.text = branch
        accessibilityLabel = "Checkout, \(branch)"
    }
}

final class GitBar: UIView {
    static let height: CGFloat = 52
    private static let tint = Palette.dynamic(0xFBFBFC, 0x1A1A1D)

    let pull = UIButton(type: .custom)
    let push = UIButton(type: .custom)
    let commit = UIButton(type: .custom)

    init() {
        super.init(frame: .zero)
        let glass = UIVisualEffectView(effect: Glass.effect(tint: Self.tint))
        glass.cornerConfiguration = .capsule()
        glass.frame = bounds
        glass.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(glass)
        let row = UIStackView(arrangedSubviews: [pull, push, commit])
        row.spacing = 6
        row.translatesAutoresizingMaskIntoConstraints = false
        glass.contentView.addSubview(row)
        for (button, id) in [(pull, "git-pull"), (push, "git-push"), (commit, "git-commit")] { button.accessibilityIdentifier = id }
        for button in [pull, push] {
            button.setContentHuggingPriority(.required, for: .horizontal)
            button.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        commit.setContentHuggingPriority(.defaultLow, for: .horizontal)
        commit.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: Self.height),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 6),
            row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -6),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 6),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -6),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(pull pullTitle: String, push pushTitle: String, canPull: Bool, canPush: Bool, files: Int) {
        pull.configuration = Self.style(pullTitle, symbol: "arrow.down", color: canPull ? Palette.text : Palette.tertiary)
        push.configuration = Self.style(pushTitle, symbol: "arrow.up", color: canPush ? Palette.text : Palette.tertiary)
        commit.configuration = Self.style(files > 0 ? "Commit \(files) file\(files == 1 ? "" : "s")" : "Commit", color: files > 0 ? Palette.background : Palette.tertiary, fill: files > 0 ? Palette.text : Palette.controlFill)
    }

    private static func style(_ title: String, symbol: String? = nil, color: UIColor, fill: UIColor = .clear) -> UIButton.Configuration {
        var c = UIButton.Configuration.plain()
        c.attributedTitle = AttributedString(title, attributes: AttributeContainer([.font: PaneFont.ui(.sansSemibold, 14.5, atMost: 1.1), .foregroundColor: color]))
        c.titleLineBreakMode = .byTruncatingTail
        c.image = symbol.flatMap { UIImage(systemName: $0, withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold)) }
        c.imagePadding = 7
        c.baseForegroundColor = color
        c.contentInsets = .init(top: 0, leading: 13, bottom: 0, trailing: 13)
        c.background.backgroundColor = fill
        c.cornerStyle = .capsule
        return c
    }
}

final class GitTick: UIButton {
    enum State { case off, part, on }

    private let circle = UIView()
    private let mark = UIImageView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        circle.isUserInteractionEnabled = false
        circle.layer.cornerRadius = 12
        circle.layer.borderWidth = 1.75
        mark.contentMode = .center
        mark.tintColor = .white
        circle.addSubview(mark)
        addSubview(circle)
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: GitTick, _) in self.paint() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private var shown = State.off

    func show(_ state: State, animated: Bool) {
        shown = state
        if state != .off { mark.image = UIImage(systemName: state == .on ? "checkmark" : "minus", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .heavy)) }
        accessibilityValue = state == .on ? "Staged" : state == .part ? "Partly staged" : "Not staged"
        guard animated else { return paint() }
        UIView.animate(withDuration: 0.16, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: paint)
    }

    private func paint() {
        let on = shown != .off
        circle.backgroundColor = on ? Palette.accent : .clear
        circle.layer.borderColor = (on ? Palette.accent : Palette.tertiary).resolvedColor(with: traitCollection).cgColor
        mark.alpha = on ? 1 : 0
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        circle.frame = CGRect(x: bounds.midX - 12, y: bounds.midY - 12, width: 24, height: 24)
        mark.frame = circle.bounds
    }
}

final class GitFileCell: UITableViewCell {
    static let id = "git-file"
    let tick = GitTick()
    var onTick: (() -> Void)?
    private let letter = UILabel()
    private let name = UILabel()
    private let folder = UILabel()
    private let delta = UILabel()
    private var path = ""

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        PaneCell.style(self)
        name.textColor = Palette.text
        name.lineBreakMode = .byTruncatingMiddle
        folder.textColor = Palette.secondary
        folder.lineBreakMode = .byTruncatingMiddle
        for v in [letter, delta] {
            v.setContentHuggingPriority(.required, for: .horizontal)
            v.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        let title = UIStackView(arrangedSubviews: [letter, name])
        title.spacing = 8
        title.alignment = .firstBaseline
        let text = UIStackView(arrangedSubviews: [title, folder])
        text.axis = .vertical
        text.spacing = 1
        for v in [tick, text, delta] {
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        tick.addAction(UIAction { [weak self] _ in self?.onTick?() }, for: .touchUpInside)
        NSLayoutConstraint.activate([
            contentView.heightAnchor.constraint(greaterThanOrEqualToConstant: 54),
            tick.centerXAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 30),
            tick.widthAnchor.constraint(equalToConstant: 48),
            tick.topAnchor.constraint(equalTo: contentView.topAnchor),
            tick.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            text.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 56),
            text.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            text.topAnchor.constraint(greaterThanOrEqualTo: contentView.topAnchor, constant: 6),
            delta.leadingAnchor.constraint(greaterThanOrEqualTo: text.trailingAnchor, constant: 12),
            delta.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -18),
            delta.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(letter status: String, path: String, additions: UInt32, deletions: UInt32, state: GitTick.State) {
        let file = (path as NSString).lastPathComponent
        let dir = (path as NSString).deletingLastPathComponent
        letter.text = status
        letter.font = PaneFont.ui(.mono, 13)
        letter.textColor = GitText.color(status)
        name.text = file
        name.font = PaneFont.ui(.sansMedium, 15.5)
        folder.text = dir
        folder.font = PaneFont.ui(.sans, 12.5)
        folder.isHidden = dir.isEmpty
        delta.attributedText = additions + deletions > 0 ? GitText.both(additions, deletions) : nil
        tick.show(state, animated: self.path == path && window != nil)
        tick.accessibilityLabel = file
        self.path = path
        accessibilityLabel = "\(file), \(GitText.word(status)), \(additions) added, \(deletions) removed"
    }
}

enum PaneCell {
    static func style(_ cell: UITableViewCell) {
        cell.backgroundColor = .clear
        let press = UIView()
        press.backgroundColor = Palette.controlFill
        cell.selectedBackgroundView = press
    }
}

final class GitNoteCell: UITableViewCell {
    static let id = "git-note"
    private let icon = UIImageView()
    private let title = UILabel()
    private let detail = UILabel()
    private let chevron = UIImageView(image: UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold)))
    private var height: NSLayoutConstraint!

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        PaneCell.style(self)
        icon.contentMode = .center
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        detail.textColor = Palette.secondary
        let text = UIStackView(arrangedSubviews: [title, detail])
        text.axis = .vertical
        text.spacing = 1
        let row = UIStackView(arrangedSubviews: [icon, text, chevron])
        row.spacing = 13
        row.alignment = .center
        row.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(row)
        height = contentView.heightAnchor.constraint(greaterThanOrEqualToConstant: 46)
        NSLayoutConstraint.activate([
            height,
            icon.widthAnchor.constraint(equalToConstant: 20),
            chevron.widthAnchor.constraint(equalToConstant: 16),
            row.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 18),
            row.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -18),
            row.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            row.topAnchor.constraint(greaterThanOrEqualTo: contentView.topAnchor, constant: 6),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    private func show(_ text: String, face: FaceRole, size: CGFloat, color: UIColor, symbol: String?, tint: UIColor = Palette.secondary, height: CGFloat = 46, pressable: Bool = false) {
        title.text = text
        title.font = PaneFont.ui(face, size)
        title.textColor = color
        title.textAlignment = .natural
        detail.isHidden = true
        icon.isHidden = false
        icon.image = symbol.flatMap { UIImage(systemName: $0, withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .medium)) }
        icon.tintColor = tint
        chevron.isHidden = true
        self.height.constant = height
        selectionStyle = pressable ? .default : .none
        accessibilityTraits = pressable ? .button : .staticText
        accessibilityLabel = text
        accessibilityValue = nil
    }

    func showClean(_ text: String, detail more: String?) {
        show(text, face: .sansMedium, size: 15.5, color: Palette.text, symbol: "checkmark", tint: Palette.accent, height: 58)
        detail.text = more
        detail.font = PaneFont.ui(.sans, 13)
        detail.isHidden = more == nil
        accessibilityLabel = [text, more].compactMap { $0 }.joined(separator: ", ")
    }

    func showStashes(_ text: String, open: Bool) {
        show(text, face: .sansMedium, size: 14.5, color: Palette.secondary, symbol: "tray", pressable: true)
        chevron.isHidden = false
        accessibilityValue = open ? "Expanded" : "Collapsed"
        let turn = { self.chevron.transform = open ? CGAffineTransform(rotationAngle: .pi / 2) : .identity }
        guard window != nil, !UIAccessibility.isReduceMotionEnabled else { return turn() }
        UIViewPropertyAnimator(duration: 0.24, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1), animations: turn).startAnimation()
    }

    func showStash(_ text: String) {
        show(text, face: .sans, size: 14, color: Palette.text, symbol: nil, height: 40)
    }

    func showMore(_ text: String) {
        show(text, face: .sansMedium, size: 14.5, color: Palette.accent, symbol: nil, pressable: true)
        icon.isHidden = true
        title.textAlignment = .center
    }
}

final class GitHistoryCell: UITableViewCell {
    static let id = "git-history"
    private let graph = GitGraphView()
    private let subject = UILabel()
    private let meta = UILabel()
    private let when = UILabel()
    private var graphWidth: NSLayoutConstraint!

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        PaneCell.style(self)
        subject.textColor = Palette.text
        when.textColor = Palette.secondary
        when.setContentHuggingPriority(.required, for: .horizontal)
        when.setContentCompressionResistancePriority(.required, for: .horizontal)
        let text = UIStackView(arrangedSubviews: [subject, meta])
        text.axis = .vertical
        text.spacing = 1
        for v in [graph, text, when] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        graphWidth = graph.widthAnchor.constraint(equalToConstant: 14)
        NSLayoutConstraint.activate([
            contentView.heightAnchor.constraint(greaterThanOrEqualToConstant: 54),
            graph.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 19),
            graph.topAnchor.constraint(equalTo: contentView.topAnchor),
            graph.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            graphWidth,
            text.leadingAnchor.constraint(equalTo: graph.trailingAnchor, constant: 11),
            text.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            text.topAnchor.constraint(greaterThanOrEqualTo: contentView.topAnchor, constant: 6),
            when.leadingAnchor.constraint(greaterThanOrEqualTo: text.trailingAnchor, constant: 12),
            when.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -18),
            when.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    private func fonts() {
        subject.font = PaneFont.ui(.sansMedium, 15.5)
        when.font = PaneFont.ui(.sans, 12.5)
    }

    func show(uncommitted count: Int) {
        fonts()
        graph.row = nil
        graphWidth.constant = GitGraphView.lane
        subject.text = "Uncommitted changes"
        subject.textColor = Palette.secondary
        when.text = "\(count)"
        meta.isHidden = true
        selectionStyle = .none
        accessibilityLabel = "Uncommitted changes, \(count)"
    }

    func show(_ row: GitHistoryRow, lanes: Int) {
        fonts()
        graph.row = row
        graphWidth.constant = CGFloat(max(1, min(lanes, 6))) * GitGraphView.lane
        subject.text = row.subject
        subject.textColor = Palette.text
        when.text = row.when.replacingOccurrences(of: " ago", with: "")
        meta.isHidden = false
        selectionStyle = .default
        let m = NSMutableAttributedString(string: row.shortSha, attributes: [.font: PaneFont.ui(.mono, 12.5), .foregroundColor: Palette.secondary])
        for chip in row.refs {
            let color: UIColor = chip.kind == "remote" ? Palette.secondary : chip.kind == "tag" ? Palette.warning : Palette.accent
            m.append(NSAttributedString(string: "  "))
            m.append(NSAttributedString(string: "\u{2009}\(chip.label)\u{2009}", attributes: [.font: PaneFont.ui(.monoMedium, 11), .foregroundColor: color, .backgroundColor: color.withAlphaComponent(0.12)]))
        }
        m.append(NSAttributedString(string: "  \(row.author)", attributes: [.font: PaneFont.ui(.sans, 12.5), .foregroundColor: Palette.secondary]))
        meta.attributedText = m
        accessibilityLabel = "\(row.subject), \(row.author), \(row.when), \(row.shortSha)"
    }
}

final class GitGraphView: UIView {
    static let lane: CGFloat = 12
    private static let colors: [UIColor] = [Palette.accent] + Palette.projectDots

    var row: GitHistoryRow? { didSet { setNeedsDisplay() } }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        contentMode = .redraw
    }

    required init?(coder: NSCoder) { fatalError() }

    override func draw(_ rect: CGRect) {
        guard let ctx = UIGraphicsGetCurrentContext() else { return }
        let mid = bounds.midY
        guard let row else {
            ctx.setStrokeColor(Palette.tertiary.cgColor)
            ctx.setLineWidth(1.5)
            ctx.setLineDash(phase: 0, lengths: [2.5, 2])
            return ctx.strokeEllipse(in: CGRect(x: Self.lane / 2 - 4.25, y: mid - 4.25, width: 8.5, height: 8.5))
        }
        let x = { (lane: UInt32) in CGFloat(lane) * Self.lane + Self.lane / 2 }
        let color = { (id: UInt32) in Self.colors[Int(id) % Self.colors.count] }
        ctx.setLineWidth(1.5)
        for segment in row.segments {
            ctx.setStrokeColor(color(segment.color).cgColor)
            ctx.setLineDash(phase: 0, lengths: segment.dashed ? [3, 3] : [])
            let path = UIBezierPath()
            switch segment.shape {
            case .through:
                path.move(to: CGPoint(x: x(segment.fromLane), y: 0))
                path.addLine(to: CGPoint(x: x(segment.toLane), y: bounds.height))
            case .incoming:
                path.move(to: CGPoint(x: x(segment.fromLane), y: 0))
                path.addLine(to: CGPoint(x: x(segment.toLane), y: mid))
            case .outgoing:
                path.move(to: CGPoint(x: x(segment.fromLane), y: mid))
                path.addLine(to: CGPoint(x: x(segment.toLane), y: bounds.height))
            }
            ctx.addPath(path.cgPath)
            ctx.strokePath()
        }
        ctx.setLineDash(phase: 0, lengths: [])
        let node = CGPoint(x: x(row.lane), y: mid)
        ctx.addArc(center: node, radius: 6.5, startAngle: 0, endAngle: .pi * 2, clockwise: false)
        ctx.setBlendMode(.clear)
        ctx.fillPath()
        ctx.setBlendMode(.normal)
        ctx.setStrokeColor(color(row.color).cgColor)
        ctx.setLineWidth(2.5)
        ctx.strokeEllipse(in: CGRect(x: node.x - 3.75, y: mid - 3.75, width: 7.5, height: 7.5))
        guard row.isHead else { return }
        ctx.setFillColor(color(row.color).cgColor)
        ctx.fillEllipse(in: CGRect(x: node.x - 3.75, y: mid - 3.75, width: 7.5, height: 7.5))
    }
}
