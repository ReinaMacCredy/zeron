import AVKit
import UIKit

/// Full-screen preview of a staged image or video: it zooms out of its
/// composer thumbnail, and back into it on close; Remove drops it.
final class AttachmentPreview: UIViewController {
    private let item: StagedImage
    private let index: Int
    private let count: Int
    private weak var source: UIView?
    private let start: CGRect
    private let refocus: (() -> Void)?
    private let onRemove: () -> Void
    private let stage = UIView()
    private var player: AVPlayerViewController?
    private var movie: URL?
    private var closeTop = NSLayoutConstraint()
    private let backdrop = UIView()
    private let imageView = UIImageView()
    private let countLabel = UILabel()
    private let removeControl = UIControl()
    private var controls: [UIView] = []
    private var leaving = false

    private var reduceMotion: Bool { UIAccessibility.isReduceMotionEnabled }

    private var kind: String { item.isVideo ? "Video" : "Image" }

    init(item: StagedImage, index: Int, count: Int, source: UIView, start: CGRect, refocus: (() -> Void)?, onRemove: @escaping () -> Void) {
        self.item = item
        self.index = index
        self.count = count
        self.source = source
        self.start = start
        self.refocus = refocus
        self.onRemove = onRemove
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .overFullScreen
        modalPresentationCapturesStatusBarAppearance = true
        overrideUserInterfaceStyle = .dark
    }

    required init?(coder: NSCoder) { fatalError() }

    deinit {
        if let movie { try? FileManager.default.removeItem(at: movie) }
    }

    override var preferredStatusBarStyle: UIStatusBarStyle { .lightContent }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        stage.frame = view.bounds
        stage.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(stage)
        backdrop.backgroundColor = .black
        backdrop.alpha = 0
        backdrop.frame = stage.bounds
        backdrop.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        stage.addSubview(backdrop)

        imageView.image = item.thumbnail
        imageView.contentMode = .scaleAspectFill
        imageView.clipsToBounds = true
        imageView.layer.cornerCurve = .continuous
        imageView.isAccessibilityElement = true
        imageView.accessibilityLabel = "\(kind) \(index + 1) of \(count)"
        imageView.accessibilityTraits = .image
        stage.addSubview(imageView)
        if item.isImage {
            let data = item.data
            Task.detached(priority: .userInitiated) {
                guard let full = UIImage(data: data)?.preparingForDisplay() else { return }
                await MainActor.run { [weak self] in self?.imageView.image = full }
            }
        }

        let close = Glass.circleButton(symbol: "xmark", size: 48, pointSize: 17, action: UIAction { [weak self] _ in self?.dismissToThumbnail() })
        close.accessibilityLabel = "Close preview"
        close.accessibilityIdentifier = "attachment-preview-close"
        stage.addSubview(close)

        countLabel.text = "\(index + 1) / \(count)"
        countLabel.font = UIFont.preferredFont(forTextStyle: .subheadline)
        countLabel.adjustsFontForContentSizeCategory = true
        countLabel.textColor = UIColor.white.withAlphaComponent(0.7)
        countLabel.accessibilityLabel = "\(kind) \(index + 1) of \(count)"
        countLabel.translatesAutoresizingMaskIntoConstraints = false
        stage.addSubview(countLabel)

        let circle = UIView()
        circle.backgroundColor = UIColor(red: 60 / 255, green: 60 / 255, blue: 64 / 255, alpha: 0.8)
        circle.layer.cornerRadius = 28
        circle.isUserInteractionEnabled = false
        circle.translatesAutoresizingMaskIntoConstraints = false
        let trash = UIImageView(image: UIImage(systemName: "trash", withConfiguration: UIImage.SymbolConfiguration(pointSize: 21, weight: .regular)))
        trash.tintColor = .white
        trash.translatesAutoresizingMaskIntoConstraints = false
        circle.addSubview(trash)
        let label = UILabel()
        label.text = "Remove"
        label.font = UIFont.preferredFont(forTextStyle: .subheadline)
        label.adjustsFontForContentSizeCategory = true
        label.textColor = .white
        label.translatesAutoresizingMaskIntoConstraints = false
        removeControl.addSubview(circle)
        removeControl.addSubview(label)
        removeControl.isAccessibilityElement = true
        removeControl.accessibilityLabel = item.isVideo ? "Remove video" : "Remove image"
        removeControl.accessibilityTraits = .button
        removeControl.accessibilityIdentifier = "attachment-preview-remove"
        removeControl.addAction(UIAction { [weak self] _ in self?.removeImage() }, for: .touchUpInside)
        removeControl.translatesAutoresizingMaskIntoConstraints = false
        stage.addSubview(removeControl)

        closeTop = close.topAnchor.constraint(equalTo: stage.topAnchor, constant: 4)
        NSLayoutConstraint.activate([
            close.leadingAnchor.constraint(equalTo: stage.leadingAnchor, constant: 16),
            closeTop,
            countLabel.centerXAnchor.constraint(equalTo: stage.centerXAnchor),
            countLabel.centerYAnchor.constraint(equalTo: close.centerYAnchor),
            circle.topAnchor.constraint(equalTo: removeControl.topAnchor),
            circle.centerXAnchor.constraint(equalTo: removeControl.centerXAnchor),
            circle.widthAnchor.constraint(equalToConstant: 56),
            circle.heightAnchor.constraint(equalToConstant: 56),
            trash.centerXAnchor.constraint(equalTo: circle.centerXAnchor),
            trash.centerYAnchor.constraint(equalTo: circle.centerYAnchor),
            label.topAnchor.constraint(equalTo: circle.bottomAnchor, constant: 8),
            label.centerXAnchor.constraint(equalTo: removeControl.centerXAnchor),
            label.bottomAnchor.constraint(equalTo: removeControl.bottomAnchor),
            removeControl.widthAnchor.constraint(greaterThanOrEqualTo: circle.widthAnchor),
            removeControl.widthAnchor.constraint(greaterThanOrEqualTo: label.widthAnchor),
            removeControl.centerXAnchor.constraint(equalTo: stage.centerXAnchor),
            removeControl.bottomAnchor.constraint(equalTo: stage.bottomAnchor, constant: -56),
        ])
        controls = [close, countLabel, removeControl]
        controls.forEach { $0.alpha = 0 }
    }

    override func accessibilityPerformEscape() -> Bool {
        dismissToThumbnail()
        return true
    }

    private var sourceFrame: CGRect {
        guard let source, source.window != nil else { return fittedFrame }
        let tile = source.layer.presentation() ?? source.layer
        return tile.convert(tile.bounds, to: stage.layer.presentation() ?? stage.layer)
    }

    private var fittedFrame: CGRect {
        let size = item.thumbnail.size
        let ratio = size.height > 0 ? size.width / size.height : 1
        let top = (controls.first?.frame.maxY ?? stage.safeAreaInsets.top) + 12
        let bottom = removeControl.frame.minY - 12
        let h = min(stage.bounds.width / ratio, 640, bottom - top)
        let w = h * ratio
        let y = min(max((stage.bounds.height - h) / 2, top), bottom - h)
        return CGRect(x: (stage.bounds.width - w) / 2, y: y, width: w, height: h)
    }

    override func viewIsAppearing(_ animated: Bool) {
        super.viewIsAppearing(animated)
        closeTop.constant = (view.window?.safeAreaInsets.top ?? view.safeAreaInsets.top) + 4
        stage.setNeedsLayout()
        stage.layoutIfNeeded()
        if reduceMotion {
            imageView.frame = fittedFrame
            stage.alpha = 0
            backdrop.alpha = 1
            controls.forEach { $0.alpha = 1 }
            source?.alpha = 0
            UIView.animate(withDuration: 0.12) { self.stage.alpha = 1 } completion: { _ in self.playMovie() }
            UIAccessibility.post(notification: .screenChanged, argument: imageView)
            return
        }
        imageView.frame = stage.convert(start, from: nil)
        imageView.layer.cornerRadius = 22
        source?.alpha = 0
        UIView.animate(withDuration: 0.45, delay: 0, usingSpringWithDamping: 0.88, initialSpringVelocity: 0, options: [.allowUserInteraction]) {
            self.imageView.frame = self.fittedFrame
            self.imageView.layer.cornerRadius = 0
        } completion: { _ in self.playMovie() }
        UIView.animate(withDuration: 0.25) { self.backdrop.alpha = 1 }
        UIView.animate(withDuration: 0.2, delay: 0.15, options: [.allowUserInteraction]) { self.controls.forEach { $0.alpha = 1 } }
        UIAccessibility.post(notification: .screenChanged, argument: imageView)
    }

    private func playMovie() {
        guard item.isVideo, !leaving, movie == nil else { return }
        let ext = (item.name as NSString).pathExtension
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("preview-\(item.id).\(ext.isEmpty ? "mp4" : ext)")
        movie = url
        let data = item.data
        Task.detached(priority: .userInitiated) {
            guard (try? data.write(to: url)) != nil else { return }
            await MainActor.run { [weak self] in self?.show(movie: url) }
        }
    }

    private func show(movie url: URL) {
        guard !leaving else { return }
        let vc = AVPlayerViewController()
        vc.player = AVPlayer(url: url)
        vc.view.backgroundColor = .clear
        vc.view.frame = imageView.frame
        vc.view.accessibilityIdentifier = "attachment-preview-video"
        addChild(vc)
        stage.insertSubview(vc.view, aboveSubview: imageView)
        vc.didMove(toParent: self)
        vc.player?.play()
        player = vc
    }

    // Leaves the presentation before animating out, so the composer can refocus while the picture flies back.
    private func detach() {
        if let player {
            player.player?.pause()
            player.willMove(toParent: nil)
            player.view.removeFromSuperview()
            player.removeFromParent()
        }
        if let window = view.window {
            stage.frame = window.bounds
            window.addSubview(stage)
        }
        dismiss(animated: false)
        refocus?()
    }

    private func dismissToThumbnail() {
        guard !leaving else { return }
        leaving = true
        detach()
        let finish = {
            self.source?.alpha = 1
            self.stage.removeFromSuperview()
        }
        if reduceMotion {
            UIView.animate(withDuration: 0.12) { self.stage.alpha = 0 } completion: { _ in finish() }
            return
        }
        UIView.animate(withDuration: 0.12) { self.controls.forEach { $0.alpha = 0 } }
        UIView.animate(withDuration: 0.22) { self.backdrop.alpha = 0 }
        UIView.animate(withDuration: 0.4) { self.imageView.layer.cornerRadius = 22 }
        ComposerGlide.run(view: imageView, from: imageView.frame, duration: 0.45, target: { [weak self] in self?.sourceFrame ?? .zero }, done: finish)
    }

    private func removeImage() {
        guard !leaving else { return }
        leaving = true
        detach()
        onRemove()
        UIView.animate(withDuration: 0.12) { self.controls.forEach { $0.alpha = 0 } }
        UIView.animate(withDuration: reduceMotion ? 0.12 : 0.22) { self.backdrop.alpha = 0 }
        UIView.animate(withDuration: reduceMotion ? 0.12 : 0.2) {
            self.imageView.alpha = 0
            if !self.reduceMotion { self.imageView.transform = CGAffineTransform(scaleX: 0.92, y: 0.92) }
        } completion: { _ in self.stage.removeFromSuperview() }
    }
}
