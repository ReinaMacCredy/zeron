import AVFoundation
import Photos
import UIKit

/// The system keyboard's window. It is internal and sits above every app
/// window, so only a view inside it draws over the keys; Apple does not
/// support this, so it is found by type name as it becomes visible.
enum KeyboardWindow {
    private static weak var window: UIWindow?
    private static var observer: NSObjectProtocol?

    static func observe() {
        guard observer == nil else { return }
        observer = NotificationCenter.default.addObserver(forName: UIWindow.didBecomeVisibleNotification, object: nil, queue: .main) { note in
            guard let w = note.object as? UIWindow, String(describing: type(of: w)).contains("RemoteKeyboardWindow") else { return }
            window = w
        }
    }

    static func over(_ appWindow: UIWindow) -> UIWindow? {
        guard let w = window, !w.isHidden, w.alpha > 0, w.bounds == appWindow.bounds else { return nil }
        return w
    }
}

final class AttachCard: UIView {
    private static let menuRadius: CGFloat = 37
    private static let panelRadius: CGFloat = 40

    private weak var anchor: UIView?
    private weak var composer: UIView?
    private let picker: AttachmentPicker
    private let keyboard: CGRect?
    private let onClose: () -> Void
    private let commands: (() -> Void)?
    private let scrim = UIControl()
    private let card = Glass.surface(radius: AttachCard.menuRadius)
    private let menu = UIStackView()
    private let veil = UIVisualEffectView(effect: nil)
    private var panel: UIView?
    private var grid: RecentPhotosGrid?
    private var overlay: KeysOverlay?
    private var observers: [NSObjectProtocol] = []
    private var closing = false
    private var blur: UIViewPropertyAnimator?

    private var reduceMotion: Bool { UIAccessibility.isReduceMotionEnabled }
    private var shown: UIView { panel ?? menu }

    static func present(in window: UIWindow, anchor: UIView, composer: UIView, keyboard: CGRect?, picker: AttachmentPicker, commands: (() -> Void)?, onClose: @escaping () -> Void) -> AttachCard {
        let card = AttachCard(window: window, anchor: anchor, composer: composer, keyboard: keyboard, picker: picker, commands: commands, onClose: onClose)
        window.addSubview(card)
        if let keyboard, keyboard.height >= 200, let keys = KeyboardWindow.over(window) { card.host(in: keys, appWindow: window) }
        card.open()
        return card
    }

    private init(window: UIWindow, anchor: UIView, composer: UIView, keyboard: CGRect?, picker: AttachmentPicker, commands: (() -> Void)?, onClose: @escaping () -> Void) {
        self.anchor = anchor
        self.composer = composer
        self.picker = picker
        self.keyboard = keyboard
        self.onClose = onClose
        self.commands = commands
        super.init(frame: window.bounds)
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        accessibilityViewIsModal = true
        build()
    }

    required init?(coder: NSCoder) { fatalError() }

    private func build() {
        scrim.frame = bounds
        scrim.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        scrim.isAccessibilityElement = true
        scrim.accessibilityLabel = "Close"
        scrim.accessibilityTraits = .button
        scrim.addAction(UIAction { [weak self] _ in self?.close() }, for: .touchUpInside)
        addSubview(scrim)

        card.effect = nil
        card.clipsToBounds = true
        card.accessibilityIdentifier = "attach-card"
        addSubview(card)

        menu.axis = .vertical
        menu.isLayoutMarginsRelativeArrangement = true
        menu.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 12, leading: 12, bottom: 12, trailing: 12)
        menu.alpha = 0
        if picker.canTakePhoto {
            menu.addArrangedSubview(row("camera", "Camera", symbol: "camera") { [weak self] in self?.showCamera() })
        }
        menu.addArrangedSubview(row("photos", "Photos", symbol: "photo.on.rectangle") { [weak self] in self?.showPhotos() })
        menu.addArrangedSubview(row("files", "Files", symbol: "paperclip") { [weak self] in
            self?.close { $0.presentFiles() }
        })
        if let commands {
            menu.addArrangedSubview(row("commands", "Commands", symbol: "slash.circle") { [weak self] in
                self?.close { _ in commands() }
            })
        }
        if picker.canPaste {
            menu.addArrangedSubview(row("paste", "Paste image", symbol: "doc.on.clipboard") { [weak self] in
                self?.close { $0.pasteImages() }
            })
        }
        card.contentView.addSubview(menu)

        veil.isUserInteractionEnabled = false
        veil.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        card.contentView.addSubview(veil)
    }

    /// Both windows are full-screen at the origin, so the card keeps app-window
    /// coordinates there; `convert` across them returns NaN on iOS 27.
    private func host(in keys: UIWindow, appWindow: UIWindow) {
        let overlay = KeysOverlay(frame: keys.bounds)
        overlay.card = card
        overlay.overrideUserInterfaceStyle = appWindow.traitCollection.userInterfaceStyle
        overlay.tintColor = appWindow.tintColor
        overlay.onEscape = { [weak self] in _ = self?.accessibilityPerformEscape() }
        overlay.onLost = { [weak self] in self?.reattach() }
        overlay.addSubview(card)
        keys.addSubview(overlay)
        self.overlay = overlay
        observers = [UIResponder.keyboardWillHideNotification, UIApplication.didEnterBackgroundNotification].map {
            NotificationCenter.default.addObserver(forName: $0, object: nil, queue: .main) { [weak self] _ in self?.close() }
        }
    }

    /// UIKit rebuilds the keyboard's views without notice.
    private func reattach() {
        DispatchQueue.main.async { [weak self] in
            guard let self, let overlay = self.overlay, !overlay.ending, overlay.window == nil else { return }
            guard let window = self.window, let keys = KeyboardWindow.over(window) else { return self.close() }
            overlay.frame = keys.bounds
            keys.addSubview(overlay)
        }
    }

    private func row(_ id: String, _ title: String, symbol: String, action: @escaping () -> Void) -> MenuRow {
        let r = MenuRow(title: title, symbol: symbol)
        r.accessibilityIdentifier = "attach-\(id)"
        r.addAction(UIAction { _ in action() }, for: .touchUpInside)
        return r
    }

    override func accessibilityPerformEscape() -> Bool {
        if panel != nil { show(nil) } else { close() }
        return true
    }

    // MARK: Geometry (window coordinates)

    private var anchorRect: CGRect {
        let size = CGSize(width: 34, height: 34)
        guard let anchor, anchor.window != nil else {
            return CGRect(origin: CGPoint(x: 13, y: (keyboard?.minY ?? bounds.height - 60) - 50), size: size)
        }
        let c = anchor.convert(CGPoint(x: anchor.bounds.midX, y: anchor.bounds.midY), to: nil)
        return CGRect(x: c.x - size.width / 2, y: c.y - size.height / 2, width: size.width, height: size.height)
    }

    private var left: CGFloat { (composer.map { $0.convert($0.bounds, to: nil).minX } ?? 10) + 2 }
    private var ceiling: CGFloat { safeAreaInsets.top + 8 }

    private var floorY: CGFloat {
        if overlay != nil { return bounds.height - 12 }
        if let keyboard { return keyboard.minY - 6 }
        return bounds.height - max(12, safeAreaInsets.bottom)
    }

    private var menuRect: CGRect {
        let w = min(280, bounds.width - left - 8)
        let h = CGFloat(menu.arrangedSubviews.count) * MenuRow.height + 24
        let top = overlay != nil ? (keyboard?.minY ?? floorY) - 178 : floorY - h
        return CGRect(x: left, y: max(ceiling, top), width: w, height: h)
    }

    private var panelRect: CGRect {
        let w = min(bounds.width - 2 * left, 420)
        let h = (w * 4 / 3).rounded(.down)
        let top = max(ceiling, overlay != nil ? menuRect.minY : floorY - h)
        return CGRect(x: left, y: top, width: w, height: min(h, floorY - top))
    }

    private func place(_ rect: CGRect, radius: CGFloat) {
        card.bounds.size = rect.size
        card.center = CGPoint(x: rect.midX, y: rect.midY)
        card.cornerConfiguration = .uniformCorners(radius: .fixed(radius))
    }

    private var tucked: CGAffineTransform {
        let a = anchorRect
        return CGAffineTransform(translationX: a.midX - card.center.x, y: a.midY - card.center.y)
            .scaledBy(x: a.width / max(1, card.bounds.width), y: a.height / max(1, card.bounds.height))
    }

    private static func pin(_ view: UIView, size: CGSize) {
        view.transform = .identity
        view.layer.anchorPoint = .zero
        view.bounds = CGRect(origin: .zero, size: size)
        view.center = .zero
    }

    // MARK: Transitions

    private static func spring(_ duration: TimeInterval, _ change: @escaping () -> Void, completion: (() -> Void)? = nil) {
        UIView.animate(springDuration: duration, bounce: 0, initialSpringVelocity: 0, delay: 0, options: [.allowUserInteraction, .beginFromCurrentState], animations: change) { _ in completion?() }
    }

    private static func fade(_ duration: TimeInterval, delay: TimeInterval = 0, _ change: @escaping () -> Void, completion: (() -> Void)? = nil) {
        UIView.animate(withDuration: duration, delay: delay, options: [.allowUserInteraction, .beginFromCurrentState], animations: change) { _ in completion?() }
    }

    private func open() {
        let target = menuRect
        Self.pin(menu, size: target.size)
        place(target, radius: Self.menuRadius)
        if reduceMotion {
            Self.fade(0.12) {
                self.card.effect = Glass.effect()
                self.menu.alpha = 1
            }
        } else {
            card.transform = tucked
            Self.spring(0.21) {
                self.card.transform = .identity
                self.card.effect = Glass.effect()
            }
            Self.fade(0.1, delay: 0.02) { self.menu.alpha = 1 }
        }
        UIAccessibility.post(notification: .screenChanged, argument: menu.arrangedSubviews.first)
        warmGrid()
    }

    private func warmGrid() {
        let status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        guard status == .authorized || status == .limited else { return }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let assets = RecentPhotosGrid.recent()
            DispatchQueue.main.async {
                guard let self, !self.closing, self.grid == nil else { return }
                let grid = self.makeGrid(assets)
                Self.pin(grid, size: self.panelRect.size)
                grid.alpha = 0
                grid.isUserInteractionEnabled = false
                self.card.contentView.insertSubview(grid, belowSubview: self.menu)
                grid.layoutIfNeeded()
            }
        }
    }

    private func show(_ next: UIView?) {
        guard !closing else { return }
        let from = shown
        let to = next ?? menu
        guard from !== to else { return }
        let target = next == nil ? menuRect : panelRect
        panel = next
        if let next {
            Self.pin(next, size: target.size)
            card.contentView.insertSubview(next, belowSubview: veil)
        }
        from.isUserInteractionEnabled = false
        to.isUserInteractionEnabled = true
        let radius = next == nil ? Self.menuRadius : Self.panelRadius
        let drop = { [weak self] in
            guard let self, from !== self.menu, from !== self.panel, from !== self.grid else { return }
            from.removeFromSuperview()
        }
        if reduceMotion {
            place(target, radius: radius)
            Self.fade(0.15, {
                from.alpha = 0
                to.alpha = 1
            }, completion: drop)
        } else {
            let grow = target.width / max(1, card.bounds.width)
            to.alpha = 0
            to.transform = CGAffineTransform(scaleX: 1 / grow, y: 1 / grow)
            Self.spring(0.22) {
                self.place(target, radius: radius)
                from.transform = CGAffineTransform(scaleX: grow, y: grow)
                to.transform = .identity
            }
            Self.fade(0.1, { from.alpha = 0 }, completion: drop)
            Self.fade(0.12) { to.alpha = 1 }
            blurThrough()
        }
        UIAccessibility.post(notification: .screenChanged, argument: to)
    }

    private func blurThrough() {
        blur?.stopAnimation(true)
        veil.effect = nil
        let animator = UIViewPropertyAnimator(duration: 0.2, curve: .linear) { self.veil.effect = UIBlurEffect(style: .systemUltraThinMaterial) }
        animator.addCompletion { [weak self] _ in self?.veil.effect = nil }
        animator.startAnimation()
        blur = animator
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.06) { [weak animator] in
            guard let animator, animator.state == .active else { return }
            animator.pauseAnimation()
            animator.isReversed = true
            animator.startAnimation()
        }
    }

    private func showPhotos() {
        switch PHPhotoLibrary.authorizationStatus(for: .readWrite) {
        case .authorized, .limited:
            showGrid()
        case .notDetermined:
            PHPhotoLibrary.requestAuthorization(for: .readWrite) { [weak self] status in
                DispatchQueue.main.async { [weak self] in
                    guard let self, !self.closing else { return }
                    if status == .authorized || status == .limited {
                        self.showGrid()
                    } else {
                        self.close { $0.presentPhotos() }
                    }
                }
            }
        default:
            close { $0.presentPhotos() }
        }
    }

    private func showGrid() {
        show(grid ?? makeGrid(RecentPhotosGrid.recent()))
    }

    private func makeGrid(_ assets: PHFetchResult<PHAsset>) -> RecentPhotosGrid {
        let grid = RecentPhotosGrid(limit: picker.gridLimit, attached: picker.attached, assets: assets)
        grid.onBack = { [weak self] in self?.show(nil) }
        grid.onAllPhotos = { [weak self] in self?.close { $0.presentPhotos() } }
        grid.onAdd = { [weak self] ids in
            guard let self else { return }
            let picker = self.picker
            self.close()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) { picker.attach(ids) }
        }
        self.grid = grid
        return grid
    }

    private func showCamera() {
        guard traitCollection.userInterfaceIdiom == .phone else { return close { $0.presentCamera() } }
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized:
            showFinder()
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                DispatchQueue.main.async { [weak self] in
                    guard let self, !self.closing else { return }
                    if granted { self.showFinder() } else { self.close { $0.presentCamera() } }
                }
            }
        default:
            close { $0.presentCamera() }
        }
    }

    private func showFinder() {
        let camera = CameraPanel(canScan: picker.canScan)
        camera.onBack = { [weak self] in self?.show(nil) }
        camera.onScan = { [weak self] in self?.close { $0.presentScanner() } }
        camera.onPhoto = { [weak self] image in
            guard let self else { return }
            let picker = self.picker
            self.close()
            picker.take(image)
        }
        show(camera)
    }

    func close(then: ((AttachmentPicker) -> Void)? = nil) {
        guard !closing else { return }
        closing = true
        isUserInteractionEnabled = false
        card.isUserInteractionEnabled = false
        (panel as? CameraPanel)?.stop()
        onClose()
        let finish = { [self] in
            overlay?.ending = true
            overlay?.removeFromSuperview()
            observers.forEach(NotificationCenter.default.removeObserver)
            removeFromSuperview()
            then?(picker)
        }
        let content = shown
        if reduceMotion {
            Self.fade(0.12, {
                self.card.effect = nil
                content.alpha = 0
            }, completion: finish)
            return
        }
        Self.spring(0.24, {
            self.card.transform = self.tucked
            self.card.effect = nil
        }, completion: finish)
        Self.fade(0.1, delay: 0.1) { content.alpha = 0 }
    }
}

/// The card's layer in the keyboard's window: touches outside the card go on
/// to the keys under it.
private final class KeysOverlay: UIView {
    weak var card: UIView?
    var ending = false
    var onLost: () -> Void = {}
    var onEscape: () -> Void = {}

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard let card, card.frame.contains(point) else { return nil }
        return super.hitTest(point, with: event)
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil, !ending { onLost() }
    }

    override func accessibilityPerformEscape() -> Bool {
        onEscape()
        return true
    }
}

private final class MenuRow: UIControl {
    static let height: CGFloat = 64

    private let highlight = UIView()

    init(title: String, symbol: String) {
        super.init(frame: .zero)
        highlight.backgroundColor = Palette.controlFill
        highlight.layer.cornerRadius = 22
        highlight.layer.cornerCurve = .continuous
        highlight.alpha = 0
        highlight.isUserInteractionEnabled = false
        highlight.translatesAutoresizingMaskIntoConstraints = false
        addSubview(highlight)

        let well = UIView()
        well.backgroundColor = Palette.controlFill
        well.layer.cornerRadius = 22
        well.isUserInteractionEnabled = false
        well.translatesAutoresizingMaskIntoConstraints = false
        addSubview(well)
        let icon = UIImageView(image: UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 19, weight: .regular)))
        icon.tintColor = Palette.text
        icon.contentMode = .center
        icon.translatesAutoresizingMaskIntoConstraints = false
        well.addSubview(icon)

        let label = UILabel()
        label.text = title
        label.font = UIFontMetrics(forTextStyle: .body).scaledFont(for: .systemFont(ofSize: 18), maximumPointSize: 26)
        label.adjustsFontForContentSizeCategory = true
        label.adjustsFontSizeToFitWidth = true
        label.minimumScaleFactor = 0.7
        label.textColor = Palette.text
        label.translatesAutoresizingMaskIntoConstraints = false
        addSubview(label)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: Self.height),
            highlight.topAnchor.constraint(equalTo: topAnchor),
            highlight.bottomAnchor.constraint(equalTo: bottomAnchor),
            highlight.leadingAnchor.constraint(equalTo: leadingAnchor),
            highlight.trailingAnchor.constraint(equalTo: trailingAnchor),
            well.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8),
            well.centerYAnchor.constraint(equalTo: centerYAnchor),
            well.widthAnchor.constraint(equalToConstant: 44),
            well.heightAnchor.constraint(equalToConstant: 44),
            icon.centerXAnchor.constraint(equalTo: well.centerXAnchor),
            icon.centerYAnchor.constraint(equalTo: well.centerYAnchor),
            label.leadingAnchor.constraint(equalTo: well.trailingAnchor, constant: 16),
            label.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor, constant: -12),
            label.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        isAccessibilityElement = true
        accessibilityLabel = title
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    override var isHighlighted: Bool {
        didSet {
            UIView.animate(withDuration: isHighlighted ? 0.08 : 0.25, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
                self.highlight.alpha = self.isHighlighted ? 1 : 0
            }
        }
    }
}
