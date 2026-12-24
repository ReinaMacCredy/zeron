import UIKit

final class ImageViewer: UIViewController {
    private let picture: PictureView
    private let load: FileLoad?
    private let status = LoadStatusView(what: "picture", retryId: "image-viewer-retry")
    private let share = Glass.circleButton(symbol: "square.and.arrow.up", size: 44, pointSize: 15)

    /// Opens at once, with the picture where one is on screen already, and shows a better one as it comes. Closed, it
    /// takes the download along.
    init(image: UIImage? = nil, load: FileLoad?, source: UIView) {
        picture = PictureView(image: image, load: load)
        self.load = load
        super.init(nibName: nil, bundle: nil)
        preferredTransition = .zoom { [weak source] _ in source }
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
                    guard let self else { return }
                    guard let image else { throw CoreError.Unsupported(message: "not a picture") }
                    picture.image = image
                    status.done()
                    share.isHidden = false
                }
            } catch {
                guard let self else { return }
                if picture.image == nil { status.fail(error) } else { Toast.show("Couldn't load the sharp picture", in: view.window) }
            }
        }
    }

    private func sharePicture() {
        guard let shown = picture.image else { return }
        guard let load else { return present(sharing: shown) }
        share.configuration?.showsActivityIndicator = true
        Task { @MainActor [weak self] in
            let image = try? await UIImage(data: load.original())
            guard let self else { return }
            share.configuration?.showsActivityIndicator = false
            if let image { present(sharing: image) } else { Toast.show("Couldn't load the picture to share", in: view.window) }
        }
    }

    private func present(sharing image: UIImage) {
        let vc = UIActivityViewController(activityItems: [image], applicationActivities: nil)
        vc.popoverPresentationController?.sourceView = view
        present(vc, animated: true)
    }
}

extension PictureFit {
    /// The largest a picture is shown before it is zoomed.
    @MainActor static var screen: PictureFit {
        let pixels = UIScreen.main.nativeBounds.size
        return PictureFit(width: UInt32(pixels.width), height: UInt32(pixels.height))
    }
}

/// A picture that fits its view until it is zoomed, and then is fetched as it is.
final class PictureView: UIScrollView, UIScrollViewDelegate {
    /// A better copy takes the place of the one shown, zoomed as that is.
    var image: UIImage? {
        didSet { imageView.image = image }
    }
    private let imageView = UIImageView()
    private let load: FileLoad?
    private var closer = false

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
