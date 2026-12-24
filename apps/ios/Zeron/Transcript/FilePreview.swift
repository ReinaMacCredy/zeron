import ImageIO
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
        modalPresentationStyle = .pageSheet
    }

    required init?(coder: NSCoder) { fatalError() }

    deinit {
        try? FileManager.default.removeItem(at: folder)
    }

    func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }

    func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> QLPreviewItem { item }

    static func open(_ url: URL, from vc: UIViewController, source: UIView? = nil, fetch: ((String) async throws -> Data)?) {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        guard let path = items.first(where: { $0.name == "path" })?.value,
              let name = items.first(where: { $0.name == "name" })?.value,
              let fetch
        else { return }
        open(name: name, path: path, from: vc, source: source, fetch: fetch) { [weak vc] text in
            guard let vc else { return }
            FileViewerController.present(title: name, path: path, text: text, from: vc)
        }
    }

    static func open(name: String, path: String, from vc: UIViewController, source: UIView? = nil, fetch: @escaping (String) async throws -> Data, showText: @escaping (String) -> Void) {
        Toast.show("Opening \(name)", in: vc.view.window)
        Task { @MainActor [weak vc] in
            do {
                let data = try await fetch(path)
                guard let vc, vc.presentedViewController == nil else { return }
                // Quick Look shows these as a page or a picture, as the desktop's panel does.
                let quickLook = ["html", "htm", "svg"].contains((name as NSString).pathExtension.lowercased())
                // An animated picture stays in Quick Look, which plays it.
                let still = CGImageSourceCreateWithData(data as CFData, nil).map { CGImageSourceGetCount($0) == 1 } ?? false
                if !quickLook, still, let image = UIImage(data: data) {
                    vc.present(ImageViewer(image: image, source: source, file: (name, data)), animated: true)
                } else if !quickLook, let text = String(data: data, encoding: .utf8) {
                    showText(text)
                } else {
                    vc.present(try FilePreviewController(name: name, data: data), animated: true)
                }
            } catch {
                Toast.show("\(name) has no preview on the phone", in: vc?.view.window)
            }
        }
    }
}

final class FileViewerController: UIViewController {
    private let path: String
    private let text: String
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
            self?.share()
        })
        return items
    }

    private func share() {
        let name = (path as NSString).lastPathComponent
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(name.isEmpty ? "file.txt" : name)
        do {
            try text.write(to: url, atomically: true, encoding: .utf8)
        } catch {
            return Toast.show("Couldn't share \(name)", in: view.window)
        }
        let sheet = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        sheet.popoverPresentationController?.sourceItem = navigationItem.rightBarButtonItem
        present(sheet, animated: true)
    }
}
