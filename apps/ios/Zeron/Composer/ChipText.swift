import UIKit

/// A thread, file, skill or command in a draft: one piece in the text, standing for its private link.
final class ChipAttachment: NSTextAttachment {
    let chip: ComposerChip
    private let font: UIFont
    private let traits: UITraitCollection
    private let natural: CGFloat
    private var drawn: (width: CGFloat, image: UIImage)?

    init(chip: ComposerChip, font: UIFont, traits: UITraitCollection) {
        self.chip = chip
        self.font = font
        self.traits = traits
        let label = (chip.label as NSString).size(withAttributes: [.font: font]).width
        natural = ceil(Self.lead(font) + label + Self.tail)
        super.init(data: nil, ofType: nil)
        accessibilityLabel = chip.says
    }

    required init?(coder: NSCoder) { fatalError() }

    private static let tail: CGFloat = 6
    private static func lead(_ font: UIFont) -> CGFloat { ceil(font.lineHeight) + 4 }

    private func bounds(room: CGFloat) -> CGRect {
        CGRect(x: 0, y: font.descender, width: room > 0 ? min(natural, floor(room)) : natural, height: font.lineHeight)
    }

    override func attachmentBounds(for attributes: [NSAttributedString.Key: Any], location: any NSTextLocation, textContainer: NSTextContainer?, proposedLineFragment: CGRect, position: CGPoint) -> CGRect {
        bounds(room: proposedLineFragment.width)
    }

    override func attachmentBounds(for textContainer: NSTextContainer?, proposedLineFragment lineFrag: CGRect, glyphPosition position: CGPoint, characterIndex charIndex: Int) -> CGRect {
        bounds(room: lineFrag.width)
    }

    override func image(for bounds: CGRect, attributes: [NSAttributedString.Key: Any], location: any NSTextLocation, textContainer: NSTextContainer?) -> UIImage? {
        picture(bounds.size)
    }

    override func image(forBounds imageBounds: CGRect, textContainer: NSTextContainer?, characterIndex charIndex: Int) -> UIImage? {
        picture(imageBounds.size)
    }

    private func picture(_ size: CGSize) -> UIImage? {
        if let drawn, drawn.width == size.width { return drawn.image }
        guard size.width > 0, size.height > 0 else { return nil }
        let image = UIGraphicsImageRenderer(size: size, format: UIGraphicsImageRendererFormat(for: traits)).image { _ in
            traits.performAsCurrent { draw(size) }
        }
        drawn = (size.width, image)
        return image
    }

    private func draw(_ size: CGSize) {
        Palette.color(.toolBadge).setFill()
        let pill = CGRect(origin: .zero, size: size).insetBy(dx: 0, dy: 1)
        UIBezierPath(roundedRect: pill, cornerRadius: 5).fill()
        let well = CGRect(x: 1, y: pill.minY + 1, width: pill.height - 2, height: pill.height - 2)
        Palette.color(.toolWell).setFill()
        UIBezierPath(roundedRect: well, cornerRadius: 4).fill()
        if let icon = icon(side: well.width - 4) {
            let fit = min((well.width - 4) / icon.size.width, (well.height - 4) / icon.size.height)
            let s = CGSize(width: icon.size.width * fit, height: icon.size.height * fit)
            icon.draw(in: CGRect(x: well.midX - s.width / 2, y: well.midY - s.height / 2, width: s.width, height: s.height))
        }
        let line = NSMutableParagraphStyle()
        line.lineBreakMode = .byTruncatingTail
        let x = Self.lead(font)
        (chip.label as NSString).draw(
            with: CGRect(x: x, y: 0, width: size.width - x - Self.tail + 1, height: size.height),
            options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine],
            attributes: [.font: font, .foregroundColor: Palette.text, .paragraphStyle: line], context: nil
        )
    }

    private func icon(side: CGFloat) -> UIImage? {
        let ink = Palette.color(.textSoft)
        let image = chip.icon.hasPrefix("mark-")
            ? BrandMarks.image(for: String(chip.icon.dropFirst(5)), side: side)
            : RowView.asset(chip.icon) ?? UIImage(systemName: chip.icon, withConfiguration: UIImage.SymbolConfiguration(pointSize: side * 0.8, weight: .medium))?.withRenderingMode(.alwaysTemplate)
        return image?.renderingMode == .alwaysOriginal ? image : image?.withTintColor(ink, renderingMode: .alwaysOriginal)
    }
}

enum ChipText {
    static func attributed(_ text: String, chips: [ComposerChip], font: UIFont, traits: UITraitCollection) -> NSAttributedString {
        let base: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: Palette.text]
        let out = NSMutableAttributedString(string: text, attributes: base)
        for chip in chips.reversed() {
            var piece = base
            piece[.attachment] = ChipAttachment(chip: chip, font: font, traits: traits)
            out.replaceCharacters(in: NSRange(location: Int(chip.start), length: Int(chip.len)), with: NSAttributedString(string: "\u{FFFC}", attributes: piece))
        }
        return out
    }

    /// The words with each link as its name alone.
    static func named(_ text: String, chips: [ComposerChip]) -> String {
        let out = NSMutableString(string: text)
        for chip in chips.reversed() { out.replaceCharacters(in: NSRange(location: Int(chip.start), length: Int(chip.len)), with: chip.label) }
        return out as String
    }

    static func hasChips(_ text: NSAttributedString) -> Bool {
        text.containsAttachments(in: NSRange(location: 0, length: text.length))
    }

    /// The words with each chip as `piece` of it: its link to send, keep or copy, its name to read.
    static func plain(_ text: NSAttributedString, _ piece: KeyPath<ComposerChip, String> = \.link) -> String {
        guard hasChips(text) else { return text.string }
        let out = NSMutableString(string: text.string)
        text.enumerateAttribute(.attachment, in: NSRange(location: 0, length: text.length), options: .reverse) { value, range, _ in
            if let chip = (value as? ChipAttachment)?.chip { out.replaceCharacters(in: range, with: chip[keyPath: piece]) }
        }
        return out as String
    }
}

final class ChipTextView: UITextView {
    /// Takes the pictures of a paste, by the menu, by the keys or by the keyboard's own suggestion.
    var onPasteImages: (([StagedImage]) -> Void)? {
        didSet {
            let takes = pasteConfiguration ?? UIPasteConfiguration(forAccepting: NSString.self)
            takes.addTypeIdentifiers(forAccepting: UIImage.self)
            pasteConfiguration = takes
        }
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        action == #selector(paste(_:)) && onPasteImages != nil && UIPasteboard.general.hasImages || super.canPerformAction(action, withSender: sender)
    }

    override func paste(_ sender: Any?) {
        let board = UIPasteboard.general
        guard onPasteImages != nil, board.hasImages, !board.hasStrings else { return super.paste(sender) }
        stage(board.itemProviders)
    }

    override func canPaste(_ itemProviders: [NSItemProvider]) -> Bool {
        onPasteImages != nil && itemProviders.contains { $0.canLoadObject(ofClass: UIImage.self) } || super.canPaste(itemProviders)
    }

    override func paste(itemProviders: [NSItemProvider]) {
        guard onPasteImages != nil, itemProviders.contains(where: { $0.canLoadObject(ofClass: UIImage.self) }), !itemProviders.contains(where: { $0.canLoadObject(ofClass: NSString.self) }) else {
            return super.paste(itemProviders: itemProviders)
        }
        stage(itemProviders)
    }

    private func stage(_ providers: [NSItemProvider]) {
        let pictures = providers.filter { $0.canLoadObject(ofClass: UIImage.self) }
        var staged = [StagedImage?](repeating: nil, count: pictures.count)
        let group = DispatchGroup()
        for (i, provider) in pictures.enumerated() {
            group.enter()
            provider.loadObject(ofClass: UIImage.self) { image, _ in
                let one = (image as? UIImage).flatMap { AttachmentPicker.stage(image: $0) }
                DispatchQueue.main.async {
                    staged[i] = one
                    group.leave()
                }
            }
        }
        group.notify(queue: .main) { [weak self] in
            let ready = staged.compactMap { $0 }
            guard !ready.isEmpty else { return Toast.show("Couldn't paste the image", in: self?.window) }
            self?.onPasteImages?(ready)
        }
    }

    private var picked: NSAttributedString? {
        guard selectedRange.length > 0 else { return nil }
        let text = textStorage.attributedSubstring(from: selectedRange)
        return ChipText.hasChips(text) ? text : nil
    }

    override func copy(_ sender: Any?) {
        guard let picked else { return super.copy(sender) }
        UIPasteboard.general.string = ChipText.plain(picked)
    }

    override func cut(_ sender: Any?) {
        guard let picked, let range = selectedTextRange else { return super.cut(sender) }
        UIPasteboard.general.string = ChipText.plain(picked)
        replace(range, withText: "")
    }

    override var accessibilityValue: String? {
        get { ChipText.hasChips(textStorage) ? ChipText.plain(textStorage, \.says) : super.accessibilityValue }
        set { super.accessibilityValue = newValue }
    }
}
