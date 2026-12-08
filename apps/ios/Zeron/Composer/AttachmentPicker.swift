import AVFoundation
import PhotosUI
import UIKit
import UniformTypeIdentifiers
import VisionKit

/// The attach card's actions (Camera / Photos / Files / Paste, plus the
/// inline grid's picks) turning into `StagedImage`s: HEIC→JPEG, long side
/// ≤ 2560px, ≤ 24 MB.
final class AttachmentPicker: NSObject, PHPickerViewControllerDelegate, UIImagePickerControllerDelegate, UINavigationControllerDelegate, UIDocumentPickerDelegate, VNDocumentCameraViewControllerDelegate {
    private weak var host: UIViewController?
    let limit: Int
    let attached: [String]
    let gridLimit: Int
    var onDrop: (([String]) -> Void)?
    var onStaging: (([UIImage?]) -> Void)?
    private let completion: ([StagedImage]) -> Void
    private var retainSelf: AttachmentPicker?

    init(host: UIViewController, limit: Int, attached: [String] = [], completion: @escaping ([StagedImage]) -> Void) {
        self.host = host
        self.limit = max(1, limit)
        self.attached = attached
        gridLimit = max(1, limit + attached.count)
        self.completion = completion
    }

    var canTakePhoto: Bool { UIImagePickerController.isSourceTypeAvailable(.camera) }
    var canPaste: Bool { UIPasteboard.general.hasImages }
    var canScan: Bool { VNDocumentCameraViewController.isSupported }

    func pasteImages() {
        completion(UIPasteboard.general.images?.compactMap { AttachmentPicker.stage(image: $0) } ?? [])
    }

    func presentPhotos() {
        var config = PHPickerConfiguration(photoLibrary: .shared())
        config.filter = .any(of: [.images, .videos])
        config.selectionLimit = limit
        config.preferredAssetRepresentationMode = .current
        let picker = PHPickerViewController(configuration: config)
        picker.delegate = self
        retainSelf = self
        host?.present(picker, animated: true)
    }

    /// The inline recent-photos grid's selection: photos it no longer holds
    /// leave the composer, new ones are attached in selection order.
    func attach(_ ids: [String], previews: [String: UIImage] = [:]) {
        let dropped = attached.filter { !ids.contains($0) }
        if !dropped.isEmpty { onDrop?(dropped) }
        let new = ids.filter { !attached.contains($0) }
        var found: [String: PHAsset] = [:]
        PHAsset.fetchAssets(withLocalIdentifiers: new, options: nil).enumerateObjects { asset, _, _ in found[asset.localIdentifier] = asset }
        let assets = new.compactMap { found[$0] }
        if !assets.isEmpty { onStaging?(assets.map { previews[$0.localIdentifier] }) }
        let options = PHImageRequestOptions()
        options.isNetworkAccessAllowed = true
        options.deliveryMode = .highQualityFormat
        options.version = .current
        var staged = [StagedImage?](repeating: nil, count: assets.count)
        var oversize = false
        let group = DispatchGroup()
        for (i, asset) in assets.enumerated() {
            group.enter()
            if asset.mediaType == .video {
                let video = PHVideoRequestOptions()
                video.isNetworkAccessAllowed = true
                video.version = .current
                PHImageManager.default().requestAVAsset(forVideo: asset, options: video) { av, _, _ in
                    let url = (av as? AVURLAsset)?.url
                    DispatchQueue.global(qos: .userInitiated).async {
                        let s = url.flatMap { AttachmentPicker.stage(video: $0, assetId: asset.localIdentifier) }
                        DispatchQueue.main.async {
                            staged[i] = s
                            if url != nil, s == nil { oversize = true }
                            group.leave()
                        }
                    }
                }
                continue
            }
            PHImageManager.default().requestImageDataAndOrientation(for: asset, options: options) { data, _, _, _ in
                DispatchQueue.global(qos: .userInitiated).async {
                    let s = data.flatMap(UIImage.init(data:)).flatMap { AttachmentPicker.stage(image: $0, assetId: asset.localIdentifier) }
                    DispatchQueue.main.async {
                        staged[i] = s
                        group.leave()
                    }
                }
            }
        }
        group.notify(queue: .main) { [self] in
            completion(staged.compactMap { $0 })
            if oversize { refuseVideo() }
        }
    }

    func take(_ image: UIImage) {
        onStaging?([image])
        DispatchQueue.global(qos: .userInitiated).async { [completion] in
            let staged = AttachmentPicker.stage(image: image)
            DispatchQueue.main.async { completion(staged.map { [$0] } ?? []) }
        }
    }

    func presentScanner() {
        let scanner = VNDocumentCameraViewController()
        scanner.delegate = self
        retainSelf = self
        host?.present(scanner, animated: true)
    }

    func documentCameraViewController(_ controller: VNDocumentCameraViewController, didFinishWith scan: VNDocumentCameraScan) {
        controller.dismiss(animated: true)
        let pages = (0..<min(scan.pageCount, limit)).map(scan.imageOfPage(at:))
        completion(pages.compactMap { AttachmentPicker.stage(image: $0) })
        retainSelf = nil
    }

    func documentCameraViewControllerDidCancel(_ controller: VNDocumentCameraViewController) {
        controller.dismiss(animated: true)
        retainSelf = nil
    }

    func documentCameraViewController(_ controller: VNDocumentCameraViewController, didFailWithError error: Error) {
        controller.dismiss(animated: true)
        retainSelf = nil
    }

    func presentCamera() {
        let picker = UIImagePickerController()
        picker.sourceType = .camera
        picker.delegate = self
        retainSelf = self
        host?.present(picker, animated: true)
    }

    func presentFiles() {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.image, .movie], asCopy: true)
        picker.allowsMultipleSelection = true
        picker.delegate = self
        retainSelf = self
        host?.present(picker, animated: true)
    }

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        if !results.isEmpty { onStaging?(results.map { _ in nil }) }
        let group = DispatchGroup()
        var staged: [(Int, StagedImage)] = []
        let lock = NSLock()
        var oversize = false
        for (i, result) in results.enumerated() {
            group.enter()
            if result.itemProvider.hasItemConformingToTypeIdentifier(UTType.movie.identifier) {
                result.itemProvider.loadFileRepresentation(forTypeIdentifier: UTType.movie.identifier) { url, _ in
                    defer { group.leave() }
                    guard let url else { return }
                    let s = AttachmentPicker.stage(video: url)
                    lock.lock()
                    if let s { staged.append((i, s)) } else { oversize = true }
                    lock.unlock()
                }
                continue
            }
            result.itemProvider.loadDataRepresentation(forTypeIdentifier: UTType.image.identifier) { data, _ in
                defer { group.leave() }
                guard let data, let image = UIImage(data: data), let s = AttachmentPicker.stage(image: image, assetId: result.assetIdentifier) else { return }
                lock.lock()
                staged.append((i, s))
                lock.unlock()
            }
        }
        group.notify(queue: .main) { [self] in
            completion(staged.sorted { $0.0 < $1.0 }.map(\.1))
            if oversize { refuseVideo() }
            retainSelf = nil
        }
    }

    private func refuseVideo() {
        Toast.show("That video stays over 24 MB even compressed, the most a message can carry.", in: host?.view.window)
    }

    func imagePickerController(_ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]) {
        picker.dismiss(animated: true)
        if let image = info[.originalImage] as? UIImage, let s = AttachmentPicker.stage(image: image) { completion([s]) }
        retainSelf = nil
    }

    func imagePickerControllerDidCancel(_ picker: UIImagePickerController) {
        picker.dismiss(animated: true)
        retainSelf = nil
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        onStaging?(urls.map { _ in nil })
        DispatchQueue.global(qos: .userInitiated).async { [self] in
            var oversize = false
            let staged = urls.compactMap { url -> StagedImage? in
                if UTType(filenameExtension: url.pathExtension)?.conforms(to: .movie) == true {
                    let s = AttachmentPicker.stage(video: url)
                    if s == nil { oversize = true }
                    return s
                }
                guard let data = try? Data(contentsOf: url), let image = UIImage(data: data) else { return nil }
                return AttachmentPicker.stage(image: image, name: url.deletingPathExtension().lastPathComponent)
            }
            DispatchQueue.main.async { [self] in
                completion(staged)
                if oversize { refuseVideo() }
                retainSelf = nil
            }
        }
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { retainSelf = nil }

    static func stage(video url: URL, assetId: String? = nil) -> StagedImage? {
        let cap = 24 * 1024 * 1024
        let size = { (file: URL) in (try? file.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0 }
        var file = url
        var shrunk: URL?
        defer { if let shrunk { try? FileManager.default.removeItem(at: shrunk) } }
        if size(url) > cap {
            for preset in [AVAssetExportPreset1280x720, AVAssetExportPresetMediumQuality, AVAssetExportPresetLowQuality] {
                guard let out = export(url, preset: preset) else { continue }
                if let old = shrunk { try? FileManager.default.removeItem(at: old) }
                shrunk = out
                if size(out) <= cap { break }
            }
            guard let shrunk, size(shrunk) <= cap else { return nil }
            file = shrunk
        }
        guard size(file) > 0, let data = try? Data(contentsOf: file) else { return nil }
        let frames = AVAssetImageGenerator(asset: AVURLAsset(url: file))
        frames.appliesPreferredTrackTransform = true
        frames.maximumSize = CGSize(width: 312, height: 312)
        let poster = (try? frames.copyCGImage(at: .zero, actualTime: nil)).map(UIImage.init(cgImage:)) ?? UIImage(systemName: "film") ?? UIImage()
        let name = shrunk == nil ? url.lastPathComponent : url.deletingPathExtension().lastPathComponent + ".mp4"
        let mime = UTType(filenameExtension: file.pathExtension)?.preferredMIMEType ?? "video/mp4"
        return StagedImage(id: UUID().uuidString.lowercased(), name: name, data: data, thumbnail: poster, mimeType: mime, assetId: assetId)
    }

    private static func export(_ url: URL, preset: String) -> URL? {
        guard let session = AVAssetExportSession(asset: AVURLAsset(url: url), presetName: preset) else { return nil }
        let out = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".mp4")
        session.outputURL = out
        session.outputFileType = .mp4
        session.shouldOptimizeForNetworkUse = true
        let done = DispatchSemaphore(value: 0)
        session.exportAsynchronously { done.signal() }
        done.wait()
        return session.status == .completed ? out : nil
    }

    static func stage(image: UIImage, name: String? = nil, assetId: String? = nil) -> StagedImage? {
        let maxSide: CGFloat = 2560
        let size = image.size
        let scale = min(1, maxSide / max(size.width, size.height))
        let target = CGSize(width: (size.width * scale).rounded(), height: (size.height * scale).rounded())
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let resized = scale < 1 ? UIGraphicsImageRenderer(size: target, format: format).image { _ in image.draw(in: CGRect(origin: .zero, size: target)) } : image
        guard let data = resized.jpegData(compressionQuality: 0.86), data.count <= 24 * 1024 * 1024 else { return nil }
        let fill = min(1, 312 / max(1, min(target.width, target.height)))
        let thumb = resized.preparingThumbnail(of: CGSize(width: (target.width * fill).rounded(), height: (target.height * fill).rounded())) ?? resized
        let id = UUID().uuidString.lowercased()
        return StagedImage(id: id, name: "\(name ?? "image-\(id.prefix(8))").jpg", data: data, thumbnail: thumb, assetId: assetId)
    }
}
