import UIKit

enum RunInIcon {
    static let sheet = Palette.dynamic(0xFAFAFC, 0x1B1B1E)
    static let solid = Palette.dynamic(0xFBFBFC, 0x1A1A1D)
    static let rim = Palette.dual(UIColor(white: 0, alpha: 0.08), UIColor(white: 1, alpha: 0.17))

    static func device(name: String, platform: String?) -> String {
        let name = name.lowercased(), platform = (platform ?? "").lowercased()
        if platform.contains("linux") { return "server.rack" }
        let desk = ["mac mini", "mac studio", "imac", "mac pro"].contains { name.contains($0) }
        return !desk && (platform.contains("mac") || platform.contains("darwin") || name.contains("macbook")) ? "laptopcomputer" : "display"
    }

    static func symbol(_ name: String, _ size: CGFloat, _ weight: UIImage.SymbolWeight = .regular) -> UIImage? {
        UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: weight).applying(UIImage.SymbolConfiguration.preferringMonochrome()))
    }

    static func worktree(_ side: CGFloat) -> UIImage {
        UIGraphicsImageRenderer(size: CGSize(width: side, height: side)).image { ctx in
            ctx.cgContext.scaleBy(x: side / 24, y: side / 24)
            let path = UIBezierPath()
            path.move(to: CGPoint(x: 6, y: 4))
            path.addLine(to: CGPoint(x: 6, y: 20))
            path.move(to: CGPoint(x: 18, y: 4))
            path.addLine(to: CGPoint(x: 18, y: 9))
            path.addCurve(to: CGPoint(x: 6, y: 15), controlPoint1: CGPoint(x: 18, y: 13), controlPoint2: CGPoint(x: 14, y: 14))
            path.lineWidth = 2
            path.lineCapStyle = .round
            path.lineJoinStyle = .round
            path.stroke()
        }.withRenderingMode(.alwaysTemplate)
    }
}

class PressControl: UIControl {
    override var isHighlighted: Bool {
        didSet {
            guard oldValue != isHighlighted else { return }
            let on = isHighlighted
            guard !UIAccessibility.isReduceMotionEnabled else { return alpha = on ? 0.7 : 1 }
            UIView.animate(withDuration: 0.12, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
                self.transform = on ? CGAffineTransform(scaleX: 0.95, y: 0.95) : .identity
            }
        }
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: 0, dy: min(0, (bounds.height - 44) / 2)).contains(point)
    }
}

struct RunInPlace: Equatable {
    struct Project: Equatable {
        var name: String
        var colorIndex: Int
    }

    struct Device: Equatable {
        var name: String
        var symbol: String
        var offline = false

        var text: String { offline ? "\(name) · Offline" : name }
    }

    struct Branch: Equatable {
        var name: String
        var worktree = false
    }

    var project: Project?
    var device: Device?
    var branch: Branch?
}

private final class PlacePart: PressControl {
    private let icon = UIImageView()
    private let label = UILabel()
    private let chevron: UIImageView?
    private let side: CGFloat
    private let gap: CGFloat
    private let pad: CGFloat
    private let cap: CGFloat
    private var key = ""
    var fresh = true

    init(font: UIFont, color: UIColor, side: CGFloat, gap: CGFloat, pad: CGFloat = 0, cap: CGFloat = .greatestFiniteMagnitude, chevron: Bool = false) {
        self.side = side
        self.gap = gap
        self.pad = pad
        self.cap = cap
        self.chevron = chevron ? UIImageView(image: RunInIcon.symbol("chevron.down", 13, .semibold)) : nil
        super.init(frame: .zero)
        icon.contentMode = .center
        label.font = font
        label.textColor = color
        label.lineBreakMode = .byTruncatingTail
        label.contentMode = .left
        for v in [icon, label, self.chevron].compactMap({ $0 }) { addSubview(v) }
        self.chevron?.tintColor = Palette.secondary
        self.chevron?.contentMode = .center
        isAccessibilityElement = true
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ text: String?, image: @autoclosure () -> UIImage?, key: String, tint: UIColor = Palette.secondary, animated: Bool) {
        let next = text.map { "\(key)\n\($0)" } ?? ""
        guard next != self.key || isHidden != (text == nil) else { return }
        self.key = next
        let was = isHidden
        if animated, !was { leaveGhost() }
        isHidden = text == nil
        guard let text else { return }
        if was { fresh = true }
        icon.image = image()
        icon.tintColor = tint
        label.text = text
        setNeedsLayout()
        guard animated else { return }
        alpha = 0
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2, delay: 0, options: [.allowUserInteraction]) { self.alpha = 1 }
    }

    private func leaveGhost() {
        guard let superview, let ghost = snapshotView(afterScreenUpdates: false) else { return }
        ghost.frame = frame
        superview.addSubview(ghost)
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2, animations: { ghost.alpha = 0 }, completion: { _ in ghost.removeFromSuperview() })
    }

    var naturalWidth: CGFloat {
        let tail = chevron == nil ? 0 : gap + 16
        return pad * 2 + side + gap + min(cap, ceil(label.intrinsicContentSize.width)) + tail
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let h = bounds.height
        icon.frame = CGRect(x: pad, y: (h - side) / 2, width: side, height: side)
        let end = bounds.width - pad
        chevron?.frame = CGRect(x: end - 16, y: (h - 16) / 2 + 1.5, width: 16, height: 16)
        let x = pad + side + gap
        label.frame = CGRect(x: x, y: 0, width: max(0, end - x - (chevron == nil ? 0 : gap + 16)), height: h)
    }
}

final class HomeHeadline: UIView {
    private let title = UILabel()
    private let into = UILabel()
    private let part = PlacePart(font: Fonts.ui(.sansSemibold, 25), color: Palette.text, side: 25, gap: 8, chevron: true)
    private let named: Bool
    private static let row: CGFloat = 36

    var project: UIControl { part }

    init(name: String?) {
        named = name != nil
        super.init(frame: .zero)
        for l in [title, into] {
            l.font = Fonts.ui(.sansSemibold, 25)
            l.textColor = Palette.text
            l.textAlignment = .center
            l.contentMode = .center
            addSubview(l)
        }
        title.text = name ?? "What are we building?"
        title.accessibilityLabel = title.text
        title.numberOfLines = named ? 2 : 1
        title.adjustsFontSizeToFitWidth = !named
        title.accessibilityTraits = .header
        into.text = "in"
        into.isHidden = true
        into.isAccessibilityElement = false
        part.isHidden = true
        part.accessibilityLabel = "Run in"
        part.accessibilityIdentifier = "home-run-in"
        addSubview(part)
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ project: RunInPlace.Project?, animated: Bool) {
        guard !named else { return }
        title.text = project == nil ? "What are we building?" : "What are we building"
        into.isHidden = project == nil
        part.show(project?.name, image: ProjectTile.image(name: project?.name ?? "", colorIndex: project?.colorIndex ?? 0, side: 25), key: "\(project?.colorIndex ?? 0)", animated: animated)
        part.accessibilityValue = project?.name
        invalidateIntrinsicContentSize()
        setNeedsLayout()
    }

    func height(for width: CGFloat) -> CGFloat {
        if named { return ceil(title.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height) }
        return into.isHidden ? Self.row : Self.row * 2
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.inset(by: UIEdgeInsets(top: 0, left: 0, bottom: -4, right: 0)).contains(point)
    }

    override var intrinsicContentSize: CGSize {
        CGSize(width: UIView.noIntrinsicMetric, height: height(for: bounds.width > 0 ? bounds.width : 340))
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard !named, !into.isHidden else { return title.frame = bounds }
        title.frame = CGRect(x: 0, y: 0, width: bounds.width, height: Self.row)
        let gap: CGFloat = 7
        let lead = ceil(into.intrinsicContentSize.width)
        let width = min(part.naturalWidth, 290, bounds.width - lead - gap)
        let x = ((bounds.width - lead - gap - width) / 2).rounded()
        let place = {
            self.into.frame = CGRect(x: x, y: Self.row, width: lead, height: Self.row)
            self.part.bounds.size = CGSize(width: width, height: Self.row)
            self.part.center = CGPoint(x: x + lead + gap + width / 2, y: Self.row * 1.5)
            self.part.layoutIfNeeded()
        }
        if part.fresh { UIView.performWithoutAnimation(place) } else { place() }
        part.fresh = false
    }
}

final class PlaceLine: UIView {
    static let height: CGFloat = 36
    private let projectPart: PlacePart
    private let devicePart: PlacePart
    private let branchPart: PlacePart
    private var parts: [PlacePart] { [projectPart, devicePart, branchPart] }

    var project: UIControl { projectPart }
    var device: UIControl { devicePart }
    var branch: UIControl { branchPart }

    override init(frame: CGRect) {
        let font = Fonts.ui(.sans, 14)
        projectPart = PlacePart(font: font, color: Palette.secondary, side: 16, gap: 6, pad: 9, cap: 150)
        devicePart = PlacePart(font: font, color: Palette.secondary, side: 18, gap: 6, pad: 9)
        branchPart = PlacePart(font: font, color: Palette.secondary, side: 15, gap: 6, pad: 9, cap: 150)
        super.init(frame: frame)
        for (part, label, id) in [(projectPart, "Run in", "home-run-in"), (devicePart, "Runs on", "home-device"), (branchPart, "Starts from", "home-branch")] {
            part.isHidden = true
            part.accessibilityLabel = label
            part.accessibilityIdentifier = id
            addSubview(part)
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ place: RunInPlace, withProject: Bool, animated: Bool) {
        let p = place.project
        projectPart.show(withProject ? p?.name ?? "Choose project" : nil, image: p.map { ProjectTile.image(name: $0.name, colorIndex: $0.colorIndex, side: 16) } ?? RunInIcon.symbol("tray", 13), key: p.map { "\($0.colorIndex)" } ?? "tray", animated: animated)
        projectPart.accessibilityValue = p?.name ?? "No project"
        let d = place.device
        devicePart.show(d?.text, image: RunInIcon.symbol(d?.symbol ?? "", 13), key: d?.symbol ?? "", animated: animated)
        devicePart.accessibilityValue = d?.text
        let b = place.branch
        let own = b?.worktree == true
        branchPart.show(b?.name, image: own ? RunInIcon.worktree(15) : BranchIcon.sized(16), key: own ? "worktree" : "branch", tint: own ? Palette.accent : Palette.secondary, animated: animated)
        branchPart.accessibilityValue = b.map { own ? "\($0.name), new worktree" : $0.name }
        setNeedsLayout()
    }

    override var intrinsicContentSize: CGSize { CGSize(width: UIView.noIntrinsicMetric, height: Self.height) }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: 0, dy: -4).contains(point)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let shown = parts.filter { !$0.isHidden }
        guard !shown.isEmpty else { return }
        let gap: CGFloat = 4
        var widths = shown.map(\.naturalWidth)
        var room = bounds.width - gap * CGFloat(shown.count - 1)
        for (n, i) in widths.indices.sorted(by: { widths[$0] < widths[$1] }).enumerated() {
            widths[i] = min(widths[i], floor(room / CGFloat(shown.count - n)))
            room -= widths[i]
        }
        var x = max(0, room / 2).rounded()
        for (part, width) in zip(shown, widths) {
            let place = {
                part.bounds.size = CGSize(width: width, height: Self.height)
                part.center = CGPoint(x: x + width / 2, y: Self.height / 2)
                part.layoutIfNeeded()
            }
            if part.fresh { UIView.performWithoutAnimation(place) } else { place() }
            part.fresh = false
            x += width + gap
        }
    }
}
