import QuickLook
import UIKit

final class FilePreviewController: QLPreviewController, QLPreviewControllerDataSource {
    private final class Item: NSObject, QLPreviewItem {
        let previewItemURL: URL?
        let previewItemTitle: String?

        init(url: URL, title: String) {
            previewItemURL = url
            previewItemTitle = title
        }
    }

    private let item: Item
    private let folder: URL

    init(name: String, data: Data) throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("file-preview-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // The name comes from a link in the transcript: only its extension, letters and digits, reaches the disk.
        let ext = String((name as NSString).pathExtension.filter { $0.isLetter || $0.isNumber }.prefix(16))
        var url = folder.appendingPathComponent(ext.isEmpty ? "file" : "file.\(ext)")
        try data.write(to: url, options: .withoutOverwriting)
        if !QLPreviewController.canPreview(url as NSURL) {
            let text = folder.appendingPathComponent("preview.txt")
            try FileManager.default.moveItem(at: url, to: text)
            url = text
        }
        item = Item(url: url, title: name)
        super.init(nibName: nil, bundle: nil)
        dataSource = self
    }

    required init?(coder: NSCoder) { fatalError() }

    deinit {
        try? FileManager.default.removeItem(at: folder)
    }

    func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }

    func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> QLPreviewItem { item }
}

/// Opens at once and shows a file as it comes. Closed, it takes the download along.
final class FileOpenController: UIViewController {
    private let name: String
    private let path: String
    private let load: FileLoad
    private let status = LoadStatusView(what: "file", retryId: "file-open-retry")
    private weak var picture: PictureView?
    private weak var text: FileViewerController?
    private var shown = false

    init(name: String, path: String, load: FileLoad) {
        self.name = name
        self.path = path
        self.load = load
        super.init(nibName: nil, bundle: nil)
        title = name
    }

    required init?(coder: NSCoder) { fatalError() }

    deinit { load.cancel() }

    static func open(_ url: URL, from vc: UIViewController, source: UIView?, load: ((String) -> FileLoad?)?) {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        guard let path = items.first(where: { $0.name == "path" })?.value,
              let name = items.first(where: { $0.name == "name" })?.value,
              let load = load?(path)
        else { return }
        open(name: name, path: path, load: load, from: vc, source: source)
    }

    /// A picture opens over the screen, out of what was tapped, and closes with a swipe down; the rest is a page.
    static func open(name: String, path: String, load: FileLoad, from vc: UIViewController, source: UIView? = nil, show: ((UIViewController) -> Void)? = nil) {
        if ["png", "jpg", "jpeg", "heic", "heif", "webp", "tif", "tiff", "bmp"].contains((name as NSString).pathExtension.lowercased()) {
            return vc.present(ImageViewer(load: load, source: source, name: name), animated: true)
        }
        let page = FileOpenController(name: name, path: path, load: load)
        if let show { return show(page) }
        vc.present(UINavigationController(rootViewController: page), animated: true)
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        if navigationController?.viewControllers.first === self {
            let close = UIBarButtonItem(systemItem: .close, primaryAction: UIAction { [weak self] _ in
                self?.dismiss(animated: true)
            })
            close.accessibilityIdentifier = "file-viewer-close"
            navigationItem.leftBarButtonItem = close
        }
        fill(status)
        status.onRetry = { [weak self] in self?.start() }
        start()
    }

    private func start() {
        status.wait { [load] in load.progress() }
        // Quick Look shows these as a page or a picture, as the desktop's panel does.
        let quickLook = ["html", "htm", "svg", "gif"].contains((name as NSString).pathExtension.lowercased())
        Task { @MainActor [weak self, load] in
            do {
                while let data = try await load.next() {
                    let image = await quickLook ? nil : UIImage(data: data)?.byPreparingForDisplay()
                    guard let self else { return }
                    if let image {
                        show(image)
                    } else if !quickLook, let text = String(data: data, encoding: .utf8) {
                        show(text)
                    } else {
                        try preview(data)
                    }
                    shown = true
                    status.done()
                }
            } catch {
                guard let self else { return }
                if shown { Toast.show("Couldn't load the current file. This copy may be old.", in: view.window) } else { status.fail(error) }
            }
        }
    }

    private func show(_ image: UIImage) {
        if let picture { return picture.image = image }
        let picture = PictureView(image: image, load: load)
        picture.accessibilityIdentifier = "file-picture"
        picture.isAccessibilityElement = true
        picture.accessibilityTraits = .image
        fill(picture)
        self.picture = picture
        navigationItem.rightBarButtonItem = shareItem()
    }

    private func show(_ text: String) {
        if let shown = self.text { return shown.show(text) }
        let viewer = FileViewerController(title: name, path: path, text: text)
        embed(viewer)
        self.text = viewer
        navigationItem.rightBarButtonItem = viewer.navigationItem.rightBarButtonItem
        setContentScrollView(viewer.contentScrollView(for: .top), for: .top)
    }

    private func preview(_ data: Data) throws {
        let next = try FilePreviewController(name: name, data: data)
        for child in children {
            child.willMove(toParent: nil)
            child.view.removeFromSuperview()
            child.removeFromParent()
        }
        embed(next)
        navigationItem.rightBarButtonItem = shareItem()
    }

    private func embed(_ child: UIViewController) {
        addChild(child)
        fill(child.view)
        child.didMove(toParent: self)
    }

    private func fill(_ v: UIView) {
        v.frame = view.bounds
        v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(v)
    }

    private func shareItem() -> UIBarButtonItem {
        let share = UIBarButtonItem(systemItem: .action, primaryAction: UIAction { [weak self] _ in self?.share() })
        share.accessibilityIdentifier = "file-viewer-share"
        return share
    }

    private func share() {
        let spinner = UIActivityIndicatorView(style: .medium)
        spinner.startAnimating()
        navigationItem.rightBarButtonItem = UIBarButtonItem(customView: spinner)
        Task { @MainActor [weak self, load] in
            let whole = try? await load.original()
            guard let self else { return }
            navigationItem.rightBarButtonItem = shareItem()
            guard let whole else { return Toast.show("Couldn't load \(name) to share", in: view.window) }
            FileViewerController.share(whole, named: (path as NSString).lastPathComponent, from: self)
        }
    }
}

final class FileViewerController: UIViewController {
    private let path: String
    private var text: String
    private lazy var relay = FrameRelay { [weak self] in self?.applyFrame() }
    private lazy var engine = TranscriptView(text: TextEngine.shared, listener: relay)
    private lazy var list = TranscriptListView(engine: engine)
    private var source = false
    private var toTop = false

    init(title: String, path: String, text: String) {
        self.path = path
        self.text = text
        super.init(nibName: nil, bundle: nil)
        self.title = title
    }

    required init?(coder: NSCoder) { fatalError() }

    static func present(title: String, path: String, text: String, from vc: UIViewController) {
        vc.present(UINavigationController(rootViewController: FileViewerController(title: title, path: path, text: text)), animated: true)
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        list.startsAtTop = true
        list.frame = view.bounds
        list.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        list.accessibilityIdentifier = "file-viewer"
        view.addSubview(list)
        setContentScrollView(list, for: .top)
        navigationItem.largeTitleDisplayMode = .never
        MathSettings.apply(to: engine)
        engine.setDocument(path: path, text: text, source: source)
        let close = UIBarButtonItem(systemItem: .close, primaryAction: UIAction { [weak self] _ in
            self?.dismiss(animated: true)
        })
        close.accessibilityIdentifier = "file-viewer-close"
        navigationItem.leftBarButtonItem = close
        let more = UIBarButtonItem(image: UIImage(systemName: "ellipsis"), menu: UIMenu(children: [
            UIDeferredMenuElement.uncached { [weak self] done in done(self?.menuItems() ?? []) },
        ]))
        more.accessibilityIdentifier = "file-viewer-more"
        navigationItem.rightBarButtonItem = more
    }

    func show(_ text: String) {
        self.text = text
        engine.setDocument(path: path, text: text, source: source)
    }

    private func applyFrame() {
        list.apply(engine.frame())
        if toTop {
            toTop = false
            list.contentOffset.y = -list.adjustedContentInset.top
        }
    }

    private func menuItems() -> [UIMenuElement] {
        var items: [UIMenuElement] = []
        if fileIsMarkdown(path: path) {
            items.append(UIAction(
                title: source ? "Show Preview" : "Show Source",
                image: UIImage(systemName: source ? "doc.richtext" : "chevron.left.forwardslash.chevron.right")
            ) { [weak self] _ in
                guard let self else { return }
                self.source.toggle()
                self.toTop = true
                self.engine.setDocument(path: self.path, text: self.text, source: self.source)
            })
        }
        items.append(UIAction(title: "Select Text", image: UIImage(systemName: "character.cursor.ibeam")) { [weak self] _ in
            guard let self else { return }
            self.navigationController?.pushViewController(SelectTextViewController(text: self.text, title: self.title ?? "", mono: true), animated: true)
        })
        items.append(UIAction(title: "Copy", image: UIImage(systemName: "doc.on.doc")) { [weak self] _ in
            UIPasteboard.general.string = self?.text
        })
        items.append(UIAction(title: "Share", image: UIImage(systemName: "square.and.arrow.up")) { [weak self] _ in
            guard let self else { return }
            Self.share(Data(self.text.utf8), named: (self.path as NSString).lastPathComponent, from: self)
        })
        return items
    }

    static func share(_ data: Data, named name: String, from vc: UIViewController) {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(name.isEmpty ? "file.txt" : name)
        do {
            try data.write(to: url, options: .atomic)
        } catch {
            return Toast.show("Couldn't share \(name)", in: vc.view.window)
        }
        let sheet = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        sheet.popoverPresentationController?.sourceItem = vc.navigationItem.rightBarButtonItem
        vc.present(sheet, animated: true)
    }
}
