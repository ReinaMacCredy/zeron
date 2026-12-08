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
        var url = folder.appendingPathComponent(name)
        try data.write(to: url)
        if !QLPreviewController.canPreview(url as NSURL) {
            let text = folder.appendingPathComponent(name + ".txt")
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

    static func open(_ url: URL, from vc: UIViewController, fetch: ((String) async throws -> Data)?) {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        guard let path = items.first(where: { $0.name == "path" })?.value,
              let name = items.first(where: { $0.name == "name" })?.value,
              let fetch
        else { return }
        Toast.show("Opening \(name)", in: vc.view.window)
        Task { @MainActor [weak vc] in
            do {
                let data = try await fetch(path)
                guard let vc, vc.presentedViewController == nil else { return }
                vc.present(try FilePreviewController(name: name, data: data), animated: true)
            } catch {
                Toast.show("\(name) has no preview on the phone", in: vc?.view.window)
            }
        }
    }
}
