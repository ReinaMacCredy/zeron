import UIKit

final class ImageViewer: UIViewController {
    private let picture: PictureView
    private let load: FileLoad?
    private let status = LoadStatusView(what: "picture", retryId: "image-viewer-retry")
    private let share = Glass.circleButton(symbol: "square.and.arrow.up", size: 44, pointSize: 15)

    init(image: UIImage, source: UIView) {
        picture = PictureView(image: image)
        load = nil
        super.init(nibName: nil, bundle: nil)
        open(from: source)
    }

    /// Opens at once and shows the picture as it comes. Closed, it takes the download along.
    init(load: FileLoad, source: UIView) {
        picture = PictureView(image: nil)
        self.load = load
        super.init(nibName: nil, bundle: nil)
        open(from: source)
    }

    private func open(from source: UIView) {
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
        status.wait { load.progress() }
        share.isHidden = true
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
                if let self, self.picture.image == nil { status.fail(error) }
            }
        }
    }

    private func sharePicture() {
        guard let image = picture.image else { return }
        let vc = UIActivityViewController(activityItems: [image], applicationActivities: nil)
        vc.popoverPresentationController?.sourceView = view
        present(vc, animated: true)
    }
}

/// A picture that fits its view until it is zoomed.
final class PictureView: UIScrollView, UIScrollViewDelegate {
    /// A better copy takes the place of the one shown, zoomed as that is.
    var image: UIImage? {
        didSet { imageView.image = image }
    }
    private let imageView = UIImageView()

    init(image: UIImage?) {
        self.image = image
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
