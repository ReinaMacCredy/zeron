import ImageIO
import UIKit

final class ImageViewer: UIViewController {
    private let picture: PictureView
    private var load: FileLoad? {
        didSet { picture.load = load }
    }
    private var fit = PictureFit.screen
    private let name: String?
    private let status = LoadStatusView(what: "picture", retryId: "image-viewer-retry")
    private let share = Glass.circleButton(symbol: "square.and.arrow.up", size: 44, pointSize: 15)

    /// Opens at once, with the picture where one is on screen already, and shows a better one as it comes. Closed, it
    /// takes the download along. A file is shared under its `name`.
    init(image: UIImage? = nil, load: FileLoad?, source: UIView?, name: String? = nil) {
        picture = PictureView(image: image, load: load)
        self.load = load
        self.name = name
        super.init(nibName: nil, bundle: nil)
        let zoom = UIViewController.Transition.ZoomOptions()
        // The zoom's swipe down closes the picture; zoomed in, the drag pans it.
        zoom.interactiveDismissShouldBegin = { [weak picture] _ in
            guard let picture else { return true }
            return picture.zoomScale <= picture.minimumZoomScale
        }
        preferredTransition = .zoom(options: zoom) { [weak source] _ in source }
        modalPresentationStyle = .fullScreen
    }

    deinit { load?.cancel() }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        picture.frame = view.bounds
        picture.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(picture)
        status.frame = view.bounds
        status.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        status.onRetry = { [weak self] in self?.start() }
        status.isHidden = true
        status.overrideUserInterfaceStyle = .dark
        view.addSubview(status)

        let close = Glass.circleButton(symbol: "xmark", size: 44, pointSize: 15, action: UIAction { [weak self] _ in self?.dismiss(animated: true) })
        close.accessibilityLabel = "Close image preview"
        share.addAction(UIAction { [weak self] _ in self?.sharePicture() }, for: .touchUpInside)
        share.accessibilityLabel = "Share image"
        for b in [close, share] { view.addSubview(b) }
        NSLayoutConstraint.activate([
            close.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 16),
            close.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 8),
            share.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -16),
            share.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 8),
        ])
        if load != nil { start() }
    }

    override func viewWillTransition(to size: CGSize, with coordinator: UIViewControllerTransitionCoordinator) {
        super.viewWillTransition(to: size, with: coordinator)
        coordinator.animate(alongsideTransition: nil) { [weak self] _ in self?.fitAgain() }
    }

    /// Turned, the device may show a picture larger than its copy is. One that is not there yet comes as it was asked
    /// for: it may be the whole file.
    private func fitAgain() {
        let screen = PictureFit.screen
        guard let load, picture.image != nil, screen != fit else { return }
        fit = screen
        guard picture.isSmaller(than: screen) else { return }
        // Who shares waits for the old one.
        if share.configuration?.showsActivityIndicator != true { load.cancel() }
        self.load = load.fitting(fit: screen)
        start()
    }

    private func start() {
        guard let load else { return }
        if picture.image == nil {
            status.wait { load.progress() }
            share.isHidden = true
        }
        Task { @MainActor [weak self] in
            do {
                while let data = try await load.next() {
                    let image = await UIImage(data: data)?.byPreparingForDisplay()
                    guard let self, self.load === load else { return }
                    guard let image else { throw CoreError.Unsupported(message: "not a picture") }
                    picture.image = image
                    picture.play(data)
                    status.done()
                    share.isHidden = false
                    fitAgain()
                }
            } catch {
                guard let self, self.load === load else { return }
                if picture.image == nil { status.fail(error) } else { Toast.show("Couldn't load the current picture. This copy may be old or blurred.", in: view.window) }
            }
        }
    }

    private func sharePicture() {
        guard let load else {
            if let shown = picture.image { present(sharing: shown) }
            return
        }
        share.configuration?.showsActivityIndicator = true
        Task { @MainActor [weak self] in
            let whole = try? await load.original()
            guard let self else { return }
            share.configuration?.showsActivityIndicator = false
            if let whole, let name {
                FileViewerController.share(whole, named: (name as NSString).lastPathComponent, from: self)
            } else if let image = whole.flatMap(UIImage.init(data:)) {
                present(sharing: image)
            } else {
                Toast.show("Couldn't load the picture to share", in: view.window)
            }
        }
    }

    private func present(sharing image: UIImage) {
        let vc = UIActivityViewController(activityItems: [image], applicationActivities: nil)
        vc.popoverPresentationController?.sourceView = view
        present(vc, animated: true)
    }
}

extension PictureFit {
    /// The largest a picture is shown before it is zoomed, with the device as it is held.
    @MainActor static var screen: PictureFit {
        let (size, scale) = (UIScreen.main.bounds.size, UIScreen.main.nativeScale)
        return PictureFit(width: UInt32(size.width * scale), height: UInt32(size.height * scale))
    }
}

/// A picture that fits its view until it is zoomed, and then is fetched as it is.
final class PictureView: UIScrollView, UIScrollViewDelegate {
    /// A better copy takes the place of the one shown, zoomed as that is.
    var image: UIImage? {
        didSet { imageView.image = image }
    }
    private let imageView = UIImageView()
    var load: FileLoad?
    /// The file itself is shown, or on its way.
    private var closer = false
    private var played = 0

    init(image: UIImage?, load: FileLoad?) {
        self.image = image
        self.load = load
        super.init(frame: .zero)
        delegate = self
        maximumZoomScale = 5
        showsVerticalScrollIndicator = false
        showsHorizontalScrollIndicator = false
        contentInsetAdjustmentBehavior = .never
        imageView.image = image
        imageView.contentMode = .scaleAspectFit
        addSubview(imageView)
        let doubleTap = UITapGestureRecognizer(target: self, action: #selector(toggleZoom(_:)))
        doubleTap.numberOfTapsRequired = 2
        addGestureRecognizer(doubleTap)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard zoomScale == 1, imageView.frame.size != bounds.size else { return }
        imageView.frame = CGRect(origin: .zero, size: bounds.size)
        contentSize = bounds.size
    }

    /// Whether a copy that fits the screen may show more.
    func isSmaller(than screen: PictureFit) -> Bool {
        guard !closer, let size = image?.size else { return false }
        return size.width < CGFloat(screen.width) && size.height < CGFloat(screen.height)
    }

    /// A picture of several frames moves until this is gone or plays another. Only the file itself has them.
    func play(_ data: Data) {
        played += 1
        guard let source = CGImageSourceCreateWithData(data as CFData, nil), CGImageSourceGetCount(source) > 1 else { return }
        closer = true
        CGAnimateImageDataWithBlock(data as CFData, nil) { [weak self, played] _, frame, stop in
            guard let self, self.played == played else { return stop.pointee = true }
            image = UIImage(cgImage: frame)
        }
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? { imageView }

    func scrollViewDidZoom(_ scrollView: UIScrollView) {
        guard zoomScale > 1, !closer, let load else { return }
        closer = true
        Task { @MainActor [weak self] in
            let image = try? await UIImage(data: load.original())?.byPreparingForDisplay()
            guard let self else { return }
            if let image { self.image = image } else { closer = false }
        }
    }

    @objc private func toggleZoom(_ tap: UITapGestureRecognizer) {
        if zoomScale > 1 {
            setZoomScale(1, animated: true)
        } else {
            let p = tap.location(in: imageView)
            let size = CGSize(width: bounds.width / 2.5, height: bounds.height / 2.5)
            zoom(to: CGRect(x: p.x - size.width / 2, y: p.y - size.height / 2, width: size.width, height: size.height), animated: true)
        }
    }
}
