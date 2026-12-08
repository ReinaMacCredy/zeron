import AVFoundation
import UIKit

private final class CameraFeed: NSObject, AVCapturePhotoCaptureDelegate, @unchecked Sendable {
    let session = AVCaptureSession()
    private let output = AVCapturePhotoOutput()
    private let queue = DispatchQueue(label: "sh.zeron.camera-feed")
    private var input: AVCaptureDeviceInput?
    private var pending: ((UIImage?) -> Void)?

    func start(_ position: AVCaptureDevice.Position, ready: @escaping (AVCaptureDevice?) -> Void) {
        queue.async { [self] in
            let device = configure(position)
            if device != nil, !session.isRunning { session.startRunning() }
            DispatchQueue.main.async { ready(device) }
        }
    }

    func stop() {
        queue.async { [self] in
            if session.isRunning { session.stopRunning() }
        }
    }

    private func configure(_ position: AVCaptureDevice.Position) -> AVCaptureDevice? {
        if let input, input.device.position == position { return input.device }
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        session.sessionPreset = .photo
        if session.isMultitaskingCameraAccessSupported { session.isMultitaskingCameraAccessEnabled = true }
        if let input { session.removeInput(input) }
        input = nil
        guard let device = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: position),
              let next = try? AVCaptureDeviceInput(device: device), session.canAddInput(next) else { return nil }
        session.addInput(next)
        input = next
        if !session.outputs.contains(output), session.canAddOutput(output) { session.addOutput(output) }
        return device
    }

    func capture(flash: Bool, angle: CGFloat?, done: @escaping (UIImage?) -> Void) {
        queue.async { [self] in
            guard session.isRunning, pending == nil, let connection = output.connection(with: .video) else {
                return DispatchQueue.main.async { done(nil) }
            }
            if let angle, connection.isVideoRotationAngleSupported(angle) { connection.videoRotationAngle = angle }
            let settings = AVCapturePhotoSettings()
            if flash, output.supportedFlashModes.contains(.on) { settings.flashMode = .on }
            pending = done
            output.capturePhoto(with: settings, delegate: self)
        }
    }

    func photoOutput(_ output: AVCapturePhotoOutput, didFinishProcessingPhoto photo: AVCapturePhoto, error: Error?) {
        let image = photo.fileDataRepresentation().flatMap(UIImage.init(data:))
        queue.async { [self] in
            let done = pending
            pending = nil
            DispatchQueue.main.async { done?(image) }
        }
    }
}

final class CameraPanel: UIView {
    var onBack: (() -> Void)?
    var onScan: (() -> Void)?
    var onPhoto: ((UIImage) -> Void)?

    private let feed = CameraFeed()
    private let finder = UIView()
    private let preview: AVCaptureVideoPreviewLayer
    private var rotation: AVCaptureDevice.RotationCoordinator?
    private var position = AVCaptureDevice.Position.back
    private var flashOn = false
    private var live = false
    private var expanded = false
    private let shutter = UIControl()
    private let disc = UIView()
    private var more = UIButton()
    private var flash = UIButton()
    private var options: [UIView] = []
    private let hint = PaddedLabel(insets: UIEdgeInsets(top: 0, left: 11, bottom: 0, right: 11))

    init(canScan: Bool) {
        preview = AVCaptureVideoPreviewLayer(session: feed.session)
        super.init(frame: .zero)
        overrideUserInterfaceStyle = .dark
        backgroundColor = .black
        clipsToBounds = true
        accessibilityIdentifier = "camera-panel"
        build(canScan: canScan)
    }

    required init?(coder: NSCoder) { fatalError() }

    private func build(canScan: Bool) {
        finder.alpha = 0
        finder.isUserInteractionEnabled = false
        preview.videoGravity = .resizeAspectFill
        finder.layer.addSublayer(preview)
        addSubview(finder)

        let back = control("chevron.left", "Back", id: "camera-back") { [weak self] in self?.onBack?() }
        more = control("ellipsis", "Camera options", id: "camera-more") { [weak self] in
            guard let self else { return }
            self.setExpanded(!self.expanded)
        }
        let flip = control("arrow.triangle.2.circlepath", "Switch camera", id: "camera-flip") { [weak self] in self?.flip() }
        flash = control("bolt.slash.fill", "Flash", id: "camera-flash") { [weak self] in self?.toggleFlash() }
        flash.accessibilityValue = "Off"
        options = [flip, flash]
        if canScan {
            options.append(control("doc.viewfinder", "Scan document", id: "camera-scan") { [weak self] in self?.onScan?() })
            hint.text = "Scan"
            hint.font = UIFont.systemFont(ofSize: 13, weight: .semibold)
            hint.textColor = .white
            hint.backgroundColor = UIColor(white: 0, alpha: 0.55)
            hint.layer.cornerRadius = 14
            hint.clipsToBounds = true
            hint.alpha = 0
            hint.isAccessibilityElement = false
            hint.translatesAutoresizingMaskIntoConstraints = false
            addSubview(hint)
        }

        let ring = Glass.surface()
        ring.isUserInteractionEnabled = false
        ring.translatesAutoresizingMaskIntoConstraints = false
        disc.backgroundColor = UIColor(white: 0.93, alpha: 1)
        disc.layer.cornerRadius = 26
        disc.isUserInteractionEnabled = false
        disc.translatesAutoresizingMaskIntoConstraints = false
        shutter.addSubview(ring)
        shutter.addSubview(disc)
        shutter.isAccessibilityElement = true
        shutter.accessibilityLabel = "Take Photo"
        shutter.accessibilityTraits = .button
        shutter.accessibilityIdentifier = "camera-shutter"
        shutter.translatesAutoresizingMaskIntoConstraints = false
        shutter.addAction(UIAction { [weak self] _ in self?.press(true) }, for: [.touchDown, .touchDragEnter])
        shutter.addAction(UIAction { [weak self] _ in self?.press(false) }, for: [.touchUpInside, .touchUpOutside, .touchCancel, .touchDragExit])
        shutter.addAction(UIAction { [weak self] _ in self?.snap() }, for: .touchUpInside)
        addSubview(shutter)

        var constraints = [
            back.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 24),
            back.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -24),
            more.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -24),
            more.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -24),
            shutter.centerXAnchor.constraint(equalTo: centerXAnchor),
            shutter.centerYAnchor.constraint(equalTo: back.centerYAnchor),
            shutter.widthAnchor.constraint(equalToConstant: 64),
            shutter.heightAnchor.constraint(equalToConstant: 64),
            ring.topAnchor.constraint(equalTo: shutter.topAnchor),
            ring.bottomAnchor.constraint(equalTo: shutter.bottomAnchor),
            ring.leadingAnchor.constraint(equalTo: shutter.leadingAnchor),
            ring.trailingAnchor.constraint(equalTo: shutter.trailingAnchor),
            disc.centerXAnchor.constraint(equalTo: shutter.centerXAnchor),
            disc.centerYAnchor.constraint(equalTo: shutter.centerYAnchor),
            disc.widthAnchor.constraint(equalToConstant: 52),
            disc.heightAnchor.constraint(equalToConstant: 52),
        ]
        for (i, option) in options.enumerated() {
            constraints.append(option.centerXAnchor.constraint(equalTo: more.centerXAnchor))
            constraints.append(option.centerYAnchor.constraint(equalTo: more.centerYAnchor, constant: -60 * CGFloat(i + 1)))
            option.alpha = 0
            option.transform = Self.folded(i)
        }
        if canScan, let scan = options.last {
            constraints.append(hint.trailingAnchor.constraint(equalTo: scan.leadingAnchor, constant: -8))
            constraints.append(hint.centerYAnchor.constraint(equalTo: scan.centerYAnchor))
            constraints.append(hint.heightAnchor.constraint(equalToConstant: 28))
        }
        NSLayoutConstraint.activate(constraints)
    }

    private func control(_ symbol: String, _ label: String, id: String, action: @escaping () -> Void) -> UIButton {
        let button = Glass.circleButton(symbol: symbol, action: UIAction { _ in action() })
        button.accessibilityLabel = label
        button.accessibilityIdentifier = id
        addSubview(button)
        return button
    }

    private static func folded(_ index: Int) -> CGAffineTransform {
        CGAffineTransform(translationX: 0, y: 60 * CGFloat(index + 1)).scaledBy(x: 0.5, y: 0.5)
    }

    private static func symbol(_ name: String) -> UIImage? {
        UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: 17, weight: .medium))
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        finder.frame = bounds
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        preview.frame = finder.bounds
        CATransaction.commit()
        if let angle = rotation?.videoRotationAngleForHorizonLevelPreview, let connection = preview.connection, connection.isVideoRotationAngleSupported(angle) {
            connection.videoRotationAngle = angle
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil { stop() } else { begin() }
    }

    func stop() {
        live = false
        feed.stop()
    }

    private func begin() {
        feed.start(position) { [weak self] device in
            guard let self, self.window != nil else { return }
            self.live = device != nil
            self.rotation = device.map { AVCaptureDevice.RotationCoordinator(device: $0, previewLayer: self.preview) }
            self.flash.isEnabled = device?.hasFlash == true
            self.setNeedsLayout()
            UIView.animate(withDuration: 0.25, delay: 0, options: [.beginFromCurrentState]) { self.finder.alpha = 1 }
        }
    }

    private func flip() {
        position = position == .back ? .front : .back
        UIView.animate(withDuration: 0.12, delay: 0, options: [.beginFromCurrentState]) { self.finder.alpha = 0 }
        begin()
    }

    private func toggleFlash() {
        flashOn.toggle()
        flash.configuration?.image = Self.symbol(flashOn ? "bolt.fill" : "bolt.slash.fill")
        flash.configuration?.baseForegroundColor = flashOn ? .systemYellow : Palette.text
        flash.accessibilityValue = flashOn ? "On" : "Off"
    }

    private func setExpanded(_ on: Bool) {
        expanded = on
        more.configuration?.image = Self.symbol(on ? "xmark" : "ellipsis")
        more.accessibilityLabel = on ? "Hide camera options" : "Camera options"
        let calm = UIAccessibility.isReduceMotionEnabled
        for (i, option) in options.enumerated() {
            UIView.animate(springDuration: 0.3, bounce: calm ? 0 : 0.18, initialSpringVelocity: 0, delay: on ? Double(i) * 0.025 : 0, options: [.allowUserInteraction, .beginFromCurrentState]) {
                option.alpha = on ? 1 : 0
                option.transform = on || calm ? .identity : Self.folded(i)
            }
        }
        guard hint.superview != nil else { return }
        UIView.animate(withDuration: 0.2, delay: on ? 0.12 : 0, options: [.beginFromCurrentState]) { self.hint.alpha = on ? 1 : 0 } completion: { _ in
            guard on else { return }
            UIView.animate(withDuration: 0.3, delay: 1.4, options: [.beginFromCurrentState]) { self.hint.alpha = 0 }
        }
    }

    private func press(_ down: Bool) {
        UIView.animate(withDuration: down ? 0.08 : 0.2, delay: 0, options: [.allowUserInteraction, .beginFromCurrentState]) {
            self.disc.transform = down ? CGAffineTransform(scaleX: 0.88, y: 0.88) : .identity
        }
    }

    private func snap() {
        guard live, shutter.isEnabled else { return }
        shutter.isEnabled = false
        UIView.animate(withDuration: 0.08, animations: { self.finder.alpha = 0.25 }) { _ in
            UIView.animate(withDuration: 0.2) { self.finder.alpha = 1 }
        }
        feed.capture(flash: flashOn, angle: rotation?.videoRotationAngleForHorizonLevelCapture) { [weak self] image in
            guard let self else { return }
            self.shutter.isEnabled = true
            if let image { self.onPhoto?(image) }
        }
    }
}
