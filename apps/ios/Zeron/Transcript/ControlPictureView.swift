import UIKit

/// The newest picture of what the agent does in the browser or a Mac app. Kept across row reuse, so the
/// last one stays until the next is here.
final class ControlPictureView: UIControl {
    var load: ((UInt32) async -> UIImage?)?
    private(set) var stage: ControlStage?
    private let ground = UIView()
    private let picture = UIImageView()
    private let empty = UIImageView()
    private let ring = CALayer()
    private let marks = CALayer()
    private var asked: ControlStill?
    private var loading = false

    init() {
        super.init(frame: .zero)
        ground.isUserInteractionEnabled = false
        ground.clipsToBounds = true
        ground.layer.cornerCurve = .continuous
        ground.layer.maskedCorners = [.layerMinXMinYCorner, .layerMaxXMinYCorner]
        ground.backgroundColor = Palette.chip
        picture.layer.minificationFilter = .trilinear
        picture.layer.cornerCurve = .continuous
        picture.clipsToBounds = true
        empty.tintColor = Palette.tertiary
        empty.contentMode = .center
        ring.borderWidth = 2
        ring.opacity = 0
        ground.addSubview(empty)
        ground.addSubview(picture)
        ground.layer.addSublayer(ring)
        ground.layer.addSublayer(marks)
        addSubview(ground)
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityHint = "Opens it full screen with its steps"
        accessibilityIdentifier = "control-picture"
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: ControlPictureView, _) in view.setNeedsLayout() }
    }

    required init?(coder: NSCoder) { fatalError() }

    override var isHighlighted: Bool {
        didSet { ground.alpha = isHighlighted ? 0.8 : 1 }
    }

    func show(_ stage: ControlStage) {
        self.stage = stage
        accessibilityLabel = stage.label
        empty.image = UIImage(systemName: stage.app ? "macwindow" : "globe", withConfiguration: UIImage.SymbolConfiguration(pointSize: 26, weight: .light))
        setNeedsLayout()
        fetch()
    }

    // One at a time: on a slow link the steps in between are skipped, not queued.
    private func fetch() {
        guard !loading, let wanted = stage?.picture, wanted != asked, let load else { return }
        loading = true
        asked = wanted
        Task { @MainActor [weak self] in
            let image = await load(wanted.seq)
            guard let self else { return }
            self.loading = false
            if let image {
                UIView.transition(with: self.picture, duration: UIAccessibility.isReduceMotionEnabled ? 0 : 0.18, options: [.transitionCrossDissolve, .allowUserInteraction]) {
                    self.picture.image = image
                }
                self.setNeedsLayout()
            }
            self.fetch()
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let stage else { return }
        let area = CGRect(x: 0, y: 0, width: bounds.width, height: max(0, bounds.height - CGFloat(stage.bar)))
        ground.frame = area
        ground.layer.cornerRadius = 14 * CGFloat(stage.bar) / 44
        empty.frame = area
        empty.isHidden = picture.image != nil
        picture.frame = Self.fit(picture.image?.size ?? .zero, in: area, app: stage.app)
        picture.layer.cornerRadius = stage.app ? 8 : 0
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        ring.frame = area
        ring.cornerRadius = ground.layer.cornerRadius
        ring.cornerCurve = .continuous
        ring.maskedCorners = ground.layer.maskedCorners
        ring.borderColor = Palette.accent.resolvedColor(with: traitCollection).cgColor
        ring.opacity = stage.running ? 0.75 : 0
        CATransaction.commit()
        placeMarks(stage, in: area)
    }

    /// A page fills the width from its top; an app's window shows whole.
    static func fit(_ size: CGSize, in area: CGRect, app: Bool) -> CGRect {
        guard size.width > 0, size.height > 0 else { return area }
        guard app else { return CGRect(x: 0, y: 0, width: area.width, height: area.width * size.height / size.width) }
        let room = area.insetBy(dx: 14, dy: 14)
        let scale = min(room.width / size.width, room.height / size.height)
        let fitted = CGSize(width: size.width * scale, height: size.height * scale)
        return CGRect(x: area.midX - fitted.width / 2, y: area.midY - fitted.height / 2, width: fitted.width, height: fitted.height)
    }

    private func placeMarks(_ stage: ControlStage, in area: CGRect) {
        let count = stage.live ? Int(stage.marks) + 1 : 0
        marks.frame = area
        let gap: CGFloat = 2
        let width = count > 0 ? min(22, (area.width - gap * CGFloat(count - 1)) / CGFloat(count)) : 0
        let accent = Palette.accent.resolvedColor(with: traitCollection).cgColor
        let rest = Palette.text.withAlphaComponent(0.22).resolvedColor(with: traitCollection).cgColor
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        while (marks.sublayers?.count ?? 0) > count { marks.sublayers?.last?.removeFromSuperlayer() }
        while (marks.sublayers?.count ?? 0) < count { marks.addSublayer(CALayer()) }
        for (i, mark) in (marks.sublayers ?? []).enumerated() {
            let current = i == count - 1
            mark.frame = CGRect(x: CGFloat(i) * (width + gap), y: area.height - 2, width: max(1, width), height: 2)
            mark.cornerRadius = 1
            mark.backgroundColor = current && !stage.running ? rest : accent
            if current, stage.running, !UIAccessibility.isReduceMotionEnabled {
                guard mark.animation(forKey: "pulse") == nil else { continue }
                let pulse = CABasicAnimation(keyPath: "opacity")
                pulse.fromValue = 0.25
                pulse.toValue = 1
                pulse.duration = 1.1
                pulse.autoreverses = true
                pulse.repeatCount = .infinity
                pulse.isRemovedOnCompletion = false
                mark.add(pulse, forKey: "pulse")
            } else {
                mark.removeAnimation(forKey: "pulse")
            }
        }
        CATransaction.commit()
    }
}

/// Whether a chat's live runs show as one line: the person's choice, kept on this phone.
enum HiddenRuns {
    private static let key = "hiddenRuns"

    static func contains(_ chatId: String) -> Bool {
        (UserDefaults.standard.stringArray(forKey: key) ?? []).contains(chatId)
    }

    static func set(_ chatId: String, _ hidden: Bool) {
        var all = (UserDefaults.standard.stringArray(forKey: key) ?? []).filter { $0 != chatId }
        if hidden { all.append(chatId) }
        UserDefaults.standard.set(all, forKey: key)
    }
}
