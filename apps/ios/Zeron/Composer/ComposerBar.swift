import GameController
import PhotosUI
import UIKit
import UniformTypeIdentifiers

/// An image, or a long paste as `Pasted text N.txt`, staged in the composer before sending.
struct StagedImage: Identifiable, Equatable {
    let id: String
    let name: String
    let data: Data
    let thumbnail: UIImage
    var mimeType = "image/jpeg"
    var assetId: String? = nil

    var isImage: Bool { mimeType.hasPrefix("image/") }
    var isVideo: Bool { mimeType.hasPrefix("video/") }

    static func pastedText(_ text: String, name: String) -> StagedImage {
        StagedImage(id: UUID().uuidString, name: name, data: Data(text.utf8), thumbnail: UIImage(systemName: "doc.text") ?? UIImage(), mimeType: "text/plain")
    }

    /// A file of a message that comes back to the composer.
    static func returned(_ data: Data, name: String) -> StagedImage {
        let mime = UTType(filenameExtension: (name as NSString).pathExtension)?.preferredMIMEType ?? "text/plain"
        let picture = mime.hasPrefix("image/") ? UIImage(data: data) : UIImage(systemName: mime.hasPrefix("video/") ? "film" : "doc.text")
        return StagedImage(id: UUID().uuidString, name: name, data: data, thumbnail: picture ?? UIImage(), mimeType: mime)
    }
}

enum DeliveryMode: String {
    case queue
    case steer
    case interrupt
}

struct ComposerControls: Equatable {
    struct Context: Equatable {
        var fraction: Double?
        var label: String
    }

    struct Access: Equatable {
        var title: String
        var warning: Bool
    }

    var harness = "claude-code"
    var model = ""
    var effort: String?
    var context: Context?
    var access: Access?
}

extension ComposerControls.Context {
    init(card: ContextCard) {
        let labels = [card.shortLabel] + card.stops
        self.init(fraction: nil, label: labels.indices.contains(Int(card.position)) ? labels[Int(card.position)] : card.shortLabel)
    }

    static func tone(_ fraction: Double, base: UIColor) -> UIColor {
        fraction >= 0.9 ? Palette.danger : fraction >= 0.75 ? Palette.warning : base
    }

    static func size(_ tokens: UInt64) -> String {
        guard tokens >= 1_000_000 else { return "\(Int((Double(tokens) / 1000).rounded()))K" }
        return (Double(tokens) / 1_000_000).formatted(.number.precision(.fractionLength(0...1))) + "M"
    }
}

final class ComposerBar: UIView, UITextViewDelegate, UIGestureRecognizerDelegate {
    enum Action: Equatable {
        case send
        case queue
        case stop
        case resume
    }

    enum SendResult {
        case sent
        case kept
        case replaced
    }

    var onSend: ((String, [StagedImage], DeliveryMode) -> SendResult)?
    var onStop: (() -> Void)?
    var onModelTap: (() -> Void)?
    var onContextTap: (() -> Void)?
    var onCommentRemove: ((String) -> Void)?
    var onCommentsClear: (() -> Void)?
    var onHeightChange: (() -> Void)?
    var onDraftChange: (() -> Void)?
    var onFocusChange: ((Bool) -> Void)?
    var onActionChange: (() -> Void)?
    /// `@` file search (nil disables mentions).
    var mentionSearch: ((String) async -> [FileMatch])?
    var threadSearch: ((String) -> [ThreadMention])?
    var invocationCatalog: ((Bool) async -> InvocationCatalog?)?
    var onWorkspaceCommand: ((WorkspaceCommand) -> Void)?
    var onWholeDraftPick: ((InvocationEntry) -> Bool)?
    private var slashCatalog: InvocationCatalog?

    var running = false { didSet { if running != oldValue { refreshAction(animated: true) } } }
    var resumable = false { didSet { if resumable != oldValue { refreshAction(animated: true) } } }
    var canSteer = false { didSet { refreshAction(animated: false) } }
    var preferredDelivery: DeliveryMode = .queue { didSet { refreshAction(animated: false) } }
    var placeholder = "Message" { didSet { refreshPlaceholder() } }
    var closed = false {
        didSet {
            guard closed != oldValue else { return }
            textView.isEditable = !closed
            attachButton.isEnabled = !closed
            if closed { textView.resignFirstResponder() }
            refreshPlaceholder()
            refreshAction(animated: true)
        }
    }
    var prediction: String? {
        didSet {
            guard prediction != oldValue else { return }
            refreshPlaceholder()
            refreshRest()
        }
    }
    var controls = ComposerControls() { didSet { if controls != oldValue { syncControls() } } }
    var accessMenu: (() -> UIMenu?)? {
        didSet {
            accessTag.menu = accessMenu?()
            accessTag.showsMenuAsPrimaryAction = accessTag.menu != nil
        }
    }
    var controlsAlwaysVisible = false { didSet { updateMode(animated: false) } }
    var images: [StagedImage] = [] { didSet { syncThumbs(); refreshAction(animated: true); updateMode(animated: true); onDraftChange?() } }
    var quotes: [Quote] = [] {
        didSet {
            guard quotes != oldValue else { return }
            syncThumbs()
            refreshAction(animated: true)
            updateMode(animated: true)
            onQuotesChange?()
        }
    }
    var onQuotesChange: (() -> Void)?
    var comments: SessionChrome.Comments? { didSet { if comments != oldValue { syncThumbs(); refreshAction(animated: true); updateMode(animated: true) } } }
    private var hasComments: Bool { comments?.items.isEmpty == false }
    /// Options picked on the agent's pages (`PagePicks`): the chip opens the tray.
    struct Picks: Equatable {
        var title: String
        var detail: String
        var drafted: Int
    }
    var picks: Picks? { didSet { if picks != oldValue { syncThumbs(); refreshAction(animated: true); updateMode(animated: true) } } }
    var picksMenu: (() -> UIMenu?)?
    var composePicks: ((String) -> String)?
    var onPicksSent: (() -> Void)?
    private var hasPicks: Bool { (picks?.drafted ?? 0) > 0 }
    /// The other threads this message goes to: its picks are on pages of theirs.
    var goesTo: [GoesToLine.Thread] = [] {
        didSet {
            guard goesTo != oldValue else { return }
            syncGoesTo()
            refreshPlaceholder()
            refreshRest()
        }
    }
    var onGoesToOpen: ((String) -> Void)?
    var onGoesToClear: (() -> Void)?
    enum AwayResult {
        /// None of it is for another thread.
        case none
        case all
        case partly
        case failed
    }
    /// The words, what dresses them (their quotes), the pictures and how to deliver.
    var onSendAway: ((String, (String) -> String, [StagedImage], DeliveryMode) -> AwayResult)?

    /// The chips in a draft's words; set it before the words.
    var chipSource: ((String) -> [ComposerChip])?

    var text: String {
        get { ChipText.plain(textView.textStorage) }
        set {
            textView.attributedText = chipped(newValue)
            resetTyping()
            textChanged()
            updateMode(animated: false)
        }
    }

    let textView = ChipTextView()
    private let glass = Glass.surface(interactive: false, radius: 25)
    private let placeholderLabel = UILabel()
    private let acceptBadge = KeyBadge("space")
    private let rest = PredictionRest()
    private let attachButton = UIButton(type: .system)
    private let actionButton = UIButton(type: .system)
    private let thumbs = UIStackView()
    private let thumbsScroll = UIScrollView()
    private var thumbCells: [String: ThumbCell] = [:]
    private var stagingCells: [String: [StagingCell]] = [:]
    private var swappingTiles = false
    private var quoteChip: UIButton?
    private var commentsChipView: UIButton?
    private var picksChip: UIButton?
    private var collapseDelay: TimeInterval = 0
    private let toolbar = UIView()
    private let controlRow = UIStackView()
    private let modelButton = UIButton(type: .system)
    private let contextGauge = ContextGauge()
    private let accessTag = UIButton(type: .system)
    private var textHeight: NSLayoutConstraint!
    private var thumbsHeight: NSLayoutConstraint!
    private let goesToLine = GoesToLine()
    private var goesToHeight: NSLayoutConstraint!
    private var toolbarHeight: NSLayoutConstraint!
    private var compactConstraints: [NSLayoutConstraint] = []
    private var cardConstraints: [NSLayoutConstraint] = []
    private(set) var isCard = false
    private var currentAction: Action = .send
    var isQueueing: Bool { currentAction == .queue }
    private let suggestions = MentionSuggestions()
    private var suggestionsShown = false
    private var mentionQuery: (range: NSRange, query: String)?
    private var mentionTask: Task<Void, Never>?
    private var attachCard: AttachCard?
    private weak var shownCard: ComposerCard?
    private var keyboardFrame: CGRect?
    private var measuredWidth: CGFloat = 0

    private let font = Fonts.ui(.sans, UIFontMetrics(forTextStyle: .body).scaledValue(for: 16.5))
    private var maxLines: Int {
        if !isCard { return 2 }
        return traitCollection.verticalSizeClass == .compact ? 3 : 8
    }
    private static let control: CGFloat = 34
    private static let compactHeight: CGFloat = 50
    static var restHeight: CGFloat { compactHeight }

    override init(frame: CGRect) {
        super.init(frame: frame)
        build()
    }

    required init?(coder: NSCoder) { fatalError() }

    private func build() {
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        let content = glass.contentView
        let tap = UITapGestureRecognizer(target: self, action: #selector(focusFromTap))
        tap.cancelsTouchesInView = false
        tap.delegate = self
        glass.addGestureRecognizer(tap)

        thumbsScroll.showsHorizontalScrollIndicator = false
        thumbsScroll.translatesAutoresizingMaskIntoConstraints = false
        thumbs.axis = .horizontal
        thumbs.spacing = 6
        thumbs.alignment = .center
        thumbs.isLayoutMarginsRelativeArrangement = true
        thumbs.translatesAutoresizingMaskIntoConstraints = false
        thumbsScroll.addSubview(thumbs)
        content.addSubview(thumbsScroll)
        goesToLine.translatesAutoresizingMaskIntoConstraints = false
        goesToLine.onOpen = { [weak self] in self?.onGoesToOpen?($0) }
        goesToLine.onClear = { [weak self] in self?.onGoesToClear?() }
        content.addSubview(goesToLine)

        var attach = UIButton.Configuration.filled()
        attach.image = UIImage(systemName: "plus", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold))
        attach.baseForegroundColor = Palette.text
        attach.baseBackgroundColor = Palette.controlFill
        attach.cornerStyle = .capsule
        attach.contentInsets = .zero
        attachButton.configuration = attach
        attachButton.accessibilityLabel = "Attach"
        attachButton.accessibilityIdentifier = "composer-attach"
        attachButton.translatesAutoresizingMaskIntoConstraints = false
        attachButton.addAction(UIAction { [weak self] _ in self?.toggleAttachCard() }, for: .touchUpInside)
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: ComposerBar, _) in self.refreshChips(redraw: true) }
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardWillChangeFrame), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
        content.addSubview(attachButton)

        textView.font = font
        textView.textColor = Palette.text
        textView.tintColor = Palette.accent
        textView.backgroundColor = .clear
        textView.delegate = self
        textView.onPasteImages = { [weak self] in self?.addImages($0) }
        textView.isScrollEnabled = false
        textView.textContainerInset = UIEdgeInsets(top: 14, left: 0, bottom: 14, right: 0)
        textView.textContainer.lineFragmentPadding = 0
        textView.accessibilityIdentifier = "composer-input"
        textView.translatesAutoresizingMaskIntoConstraints = false
        textView.keyboardDismissMode = .interactive
        textView.inlinePredictionType = .yes
        content.addSubview(textView)

        placeholderLabel.font = font
        placeholderLabel.textColor = Palette.tertiary
        placeholderLabel.text = placeholder
        placeholderLabel.translatesAutoresizingMaskIntoConstraints = false
        placeholderLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        placeholderLabel.accessibilityIdentifier = "composer-placeholder"
        content.addSubview(placeholderLabel)

        acceptBadge.isHidden = true
        acceptBadge.accessibilityIdentifier = "composer-accept-prediction"
        acceptBadge.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(acceptBadge)
        rest.isHidden = true
        rest.font = font
        rest.addAction(UIAction { [weak self] _ in
            guard let self, let prediction, predictionRest != nil else { return }
            text = prediction
        }, for: .touchUpInside)
        textView.addSubview(rest)

        toolbar.translatesAutoresizingMaskIntoConstraints = false
        toolbar.clipsToBounds = true
        content.insertSubview(toolbar, at: 0)
        buildControls()
        toolbar.addSubview(controlRow)

        actionButton.translatesAutoresizingMaskIntoConstraints = false
        actionButton.accessibilityIdentifier = "composer-send"
        actionButton.addAction(UIAction { [weak self] _ in self?.primaryAction() }, for: .touchUpInside)
        actionButton.setContentHuggingPriority(.required, for: .horizontal)
        content.addSubview(actionButton)

        let c = Self.control
        textHeight = textView.heightAnchor.constraint(equalToConstant: Self.compactHeight)
        thumbsHeight = thumbsScroll.heightAnchor.constraint(equalToConstant: 0)
        goesToHeight = goesToLine.heightAnchor.constraint(equalToConstant: 0)
        toolbarHeight = toolbar.heightAnchor.constraint(equalToConstant: 0)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),

            thumbsScroll.topAnchor.constraint(equalTo: content.topAnchor),
            thumbsScroll.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            thumbsScroll.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            thumbsHeight,
            thumbs.topAnchor.constraint(equalTo: thumbsScroll.contentLayoutGuide.topAnchor),
            thumbs.bottomAnchor.constraint(equalTo: thumbsScroll.contentLayoutGuide.bottomAnchor),
            thumbs.leadingAnchor.constraint(equalTo: thumbsScroll.contentLayoutGuide.leadingAnchor),
            thumbs.trailingAnchor.constraint(equalTo: thumbsScroll.contentLayoutGuide.trailingAnchor),
            thumbs.heightAnchor.constraint(equalTo: thumbsScroll.frameLayoutGuide.heightAnchor),

            goesToLine.topAnchor.constraint(equalTo: thumbsScroll.bottomAnchor),
            goesToLine.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            goesToLine.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            goesToHeight,
            textView.topAnchor.constraint(equalTo: goesToLine.bottomAnchor),
            textHeight,
            toolbar.topAnchor.constraint(equalTo: textView.bottomAnchor),
            toolbar.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            toolbar.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            toolbar.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            toolbarHeight,

            placeholderLabel.leadingAnchor.constraint(equalTo: textView.leadingAnchor),
            placeholderLabel.trailingAnchor.constraint(lessThanOrEqualTo: textView.trailingAnchor),
            placeholderLabel.topAnchor.constraint(equalTo: textView.topAnchor, constant: 14),
            acceptBadge.leadingAnchor.constraint(equalTo: placeholderLabel.trailingAnchor, constant: 6),
            acceptBadge.trailingAnchor.constraint(lessThanOrEqualTo: textView.trailingAnchor),
            acceptBadge.centerYAnchor.constraint(equalTo: placeholderLabel.centerYAnchor),

            attachButton.widthAnchor.constraint(equalToConstant: c),
            attachButton.heightAnchor.constraint(equalToConstant: c),
            actionButton.heightAnchor.constraint(equalToConstant: c),
            actionButton.widthAnchor.constraint(greaterThanOrEqualToConstant: c),

            controlRow.leadingAnchor.constraint(equalTo: attachButton.trailingAnchor, constant: 4),
            controlRow.trailingAnchor.constraint(lessThanOrEqualTo: actionButton.leadingAnchor, constant: -6),
            controlRow.centerYAnchor.constraint(equalTo: toolbar.centerYAnchor),
            controlRow.heightAnchor.constraint(equalToConstant: c),
        ])
        compactConstraints = [
            attachButton.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 8),
            attachButton.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -8),
            actionButton.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -8),
            actionButton.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -8),
            textView.leadingAnchor.constraint(equalTo: attachButton.trailingAnchor, constant: 10),
            textView.trailingAnchor.constraint(equalTo: actionButton.leadingAnchor, constant: -8),
        ]
        cardConstraints = [
            attachButton.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 10),
            attachButton.centerYAnchor.constraint(equalTo: toolbar.centerYAnchor),
            actionButton.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -10),
            actionButton.centerYAnchor.constraint(equalTo: toolbar.centerYAnchor),
            textView.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 16),
            textView.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -16),
        ]
        NSLayoutConstraint.activate(compactConstraints)
        controlRow.alpha = 0
        suggestions.isHidden = true
        suggestions.translatesAutoresizingMaskIntoConstraints = false
        suggestions.onPick = { [weak self] pick in self?.insertMention(pick) }
        refreshAction(animated: false)
    }

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        guard hit != nil, !(hit is UIControl), attachButton.isEnabled,
              attachButton.convert(attachButton.bounds, to: self).insetBy(dx: -10, dy: -8).contains(point) else { return hit }
        return attachButton
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        var v = touch.view
        while let view = v, view !== glass {
            if view is UIControl { return false }
            v = view.superview
        }
        return true
    }

    /// The text view's own taps must not starve the one that swaps the attach card back to the keyboard.
    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        true
    }

    @objc private func focusFromTap() {
        if let attachCard { return attachCard.close() }
        if !textView.isFirstResponder { textView.becomeFirstResponder() }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard let root = findViewController()?.view, suggestions.superview !== root else { return }
        root.addSubview(suggestions)
        NSLayoutConstraint.activate([
            suggestions.leadingAnchor.constraint(equalTo: leadingAnchor),
            suggestions.trailingAnchor.constraint(equalTo: trailingAnchor),
            suggestions.bottomAnchor.constraint(equalTo: topAnchor, constant: -8),
            suggestions.topAnchor.constraint(greaterThanOrEqualTo: root.safeAreaLayoutGuide.topAnchor, constant: 8),
        ])
    }

    func owns(_ view: UIView) -> Bool {
        view.isDescendant(of: self) || view.isDescendant(of: suggestions)
    }

    // MARK: Resting ↔ card

    /// The card is for composing: focused, holding photos, or pinned open
    /// (new-session canvas). An unfocused draft rests as the capsule.
    private var wantsCard: Bool {
        controlsAlwaysVisible || textView.isFirstResponder || !images.isEmpty || !stagingCells.isEmpty || !quotes.isEmpty || hasComments || hasPicks || shownCard != nil
    }

    private func updateMode(animated: Bool) {
        let card = wantsCard
        guard card != isCard else { return }
        isCard = card
        let change = {
            if card {
                NSLayoutConstraint.deactivate(self.compactConstraints)
                NSLayoutConstraint.activate(self.cardConstraints)
            } else {
                NSLayoutConstraint.deactivate(self.cardConstraints)
                NSLayoutConstraint.activate(self.compactConstraints)
            }
            self.toolbarHeight.constant = card ? 50 : 0
            self.controlRow.alpha = card ? 1 : 0
            self.textView.textContainerInset = card ? UIEdgeInsets(top: 14, left: 0, bottom: 6, right: 0) : UIEdgeInsets(top: 14, left: 0, bottom: 14, right: 0)
            self.glass.cornerConfiguration = .uniformCorners(radius: .fixed(card ? 26 : 25))
            self.recomputeTextHeight()
            self.onHeightChange?()
            self.superview?.layoutIfNeeded()
        }
        guard animated, window != nil, !UIAccessibility.isReduceMotionEnabled else { return change() }
        UIView.animate(withDuration: 0.42, delay: 0, usingSpringWithDamping: 0.86, initialSpringVelocity: 0, options: [.allowUserInteraction, .beginFromCurrentState], animations: change)
    }

    private func updateMentionQuery() {
        guard mentionSearch != nil || threadSearch != nil || invocationCatalog != nil else { return }
        mentionTask?.cancel()
        if let catalog = invocationCatalog, let q = MentionIndex.invocationQuery(in: textView.text, cursor: textView.selectedRange.location) {
            mentionQuery = (q.range, q.query)
            let loading = Task { [weak self] in
                try? await Task.sleep(for: .milliseconds(150))
                guard !Task.isCancelled, let self, self.mentionQuery?.query == q.query else { return }
                self.suggestions.showLoading()
                self.setSuggestionsVisible(true)
            }
            mentionTask = Task { [weak self] in
                let found = await catalog(q.skill)
                loading.cancel()
                guard let found, !Task.isCancelled, let self, self.mentionQuery?.query == q.query else { return }
                if !q.skill { self.slashCatalog = found }
                let matches = filterInvocations(catalog: found, query: q.query)
                self.suggestions.show(invocations: matches.entries, error: matches.error, empty: matches.empty)
                self.setSuggestionsVisible(!self.suggestions.isEmpty)
            }
            return
        }
        guard mentionSearch != nil || threadSearch != nil else {
            mentionQuery = nil
            setSuggestionsVisible(false)
            return
        }
        mentionQuery = MentionIndex.activeQuery(in: textView.text, cursor: textView.selectedRange.location)
        guard let q = mentionQuery else {
            setSuggestionsVisible(false)
            return
        }
        let threads = threadSearch?(q.query) ?? []
        suggestions.show(threads: threads, files: suggestions.files)
        setSuggestionsVisible(!suggestions.isEmpty)
        mentionTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled, let self, let search = self.mentionSearch else { return }
            let files = await search(q.query)
            guard !Task.isCancelled, self.mentionQuery?.query == q.query else { return }
            self.suggestions.show(threads: threads, files: files)
            self.setSuggestionsVisible(!self.suggestions.isEmpty)
        }
    }

    private func setSuggestionsVisible(_ visible: Bool) {
        guard suggestionsShown != visible else { return }
        suggestionsShown = visible
        if !visible { suggestions.caption = nil }
        if visible && suggestions.isHidden {
            suggestions.alpha = 0
            suggestions.transform = CGAffineTransform(translationX: 0, y: 8)
        }
        suggestions.isHidden = false
        UIView.animate(withDuration: 0.22, delay: 0, options: [.curveEaseOut, .beginFromCurrentState]) {
            self.suggestions.alpha = visible ? 1 : 0
            self.suggestions.transform = visible ? .identity : CGAffineTransform(translationX: 0, y: 8)
        } completion: { _ in
            if !self.suggestionsShown { self.suggestions.isHidden = true }
        }
    }

    private func insertMention(_ pick: MentionPick) {
        guard let q = mentionQuery else { return }
        if case .invocation(let entry) = pick {
            if entry.blocked { return }
            let rest = (textView.text as NSString).replacingCharacters(in: q.range, with: "")
            if rest.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, onWholeDraftPick?(entry) == true {
                textView.text = ""
                mentionQuery = nil
                setSuggestionsVisible(false)
                textChanged()
                return
            }
            if let command = entry.workspaceCommand {
                UISelectionFeedbackGenerator().selectionChanged()
                replaceWords(q.range, with: NSAttributedString())
                mentionQuery = nil
                setSuggestionsVisible(false)
                textChanged()
                onWorkspaceCommand?(command)
                return
            }
        }
        UISelectionFeedbackGenerator().selectionChanged()
        let link: String
        switch pick {
        case .file(let file): link = fileMentionLink(path: file.path, isDir: file.isDir)
        case .thread(let thread): link = thread.link
        case .invocation(let entry): link = entry.link ?? entry.insert
        }
        replaceWords(q.range, with: chipped(link + " "))
        mentionQuery = nil
        setSuggestionsVisible(false)
        textChanged()
    }

    /// The words with their private links drawn as chips.
    func chipped(_ text: String) -> NSAttributedString {
        ChipText.attributed(text, chips: chipSource?(text) ?? [], font: font, traits: traitCollection)
    }

    private func resetTyping() {
        textView.typingAttributes = [.font: font, .foregroundColor: Palette.text]
    }

    /// An edit the keyboard's undo takes back in one step.
    private func replaceWords(_ range: NSRange, with words: NSAttributedString) {
        guard let start = textView.position(from: textView.beginningOfDocument, offset: range.location),
              let end = textView.position(from: start, offset: range.length),
              let target = textView.textRange(from: start, to: end) else { return }
        textView.replace(target, withAttributedText: words)
        textView.selectedRange = NSRange(location: range.location + words.length, length: 0)
        resetTyping()
    }

    /// Chips drawn again: a thread's agent became known, or the colors changed.
    func refreshChips(redraw: Bool = false) {
        guard textView.markedTextRange == nil else { return }
        let storage = textView.textStorage
        storage.enumerateAttribute(.attachment, in: NSRange(location: 0, length: storage.length)) { value, range, _ in
            guard let old = value as? ChipAttachment, let chip = chipSource?(old.chip.link).first, redraw || chip.icon != old.chip.icon else { return }
            storage.addAttribute(.attachment, value: ChipAttachment(chip: chip, font: font, traits: traitCollection), range: range)
        }
    }

    @discardableResult
    override func becomeFirstResponder() -> Bool { textView.becomeFirstResponder() }

    @discardableResult
    override func resignFirstResponder() -> Bool { textView.resignFirstResponder() }

    func textViewDidBeginEditing(_ textView: UITextView) {
        updateMode(animated: true)
        onFocusChange?(true)
        refreshRest()
        prefetchInvocations()
    }

    private func prefetchInvocations() {
        guard let catalog = invocationCatalog else { return }
        Task { _ = await catalog(true) }
        Task { [weak self] in
            guard let found = await catalog(false) else { return }
            self?.slashCatalog = found
        }
    }

    func textViewDidEndEditing(_ textView: UITextView) {
        attachCard?.close()
        setSuggestionsVisible(false)
        updateMode(animated: true)
        textView.setContentOffset(.zero, animated: false)
        refreshRest()
        onFocusChange?(false)
    }

    private func buildControls() {
        controlRow.axis = .horizontal
        controlRow.spacing = 4
        controlRow.alignment = .center
        controlRow.translatesAutoresizingMaskIntoConstraints = false

        var model = UIButton.Configuration.plain()
        model.imagePadding = 6
        model.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 6, bottom: 0, trailing: 8)
        model.titleLineBreakMode = .byTruncatingTail
        model.baseForegroundColor = Palette.text
        modelButton.configuration = model
        modelButton.accessibilityIdentifier = "composer-model"
        modelButton.accessibilityHint = "Model, effort and access"
        modelButton.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        modelButton.addAction(UIAction { [weak self] _ in self?.onModelTap?() }, for: .touchUpInside)

        contextGauge.accessibilityIdentifier = "composer-context"
        contextGauge.addAction(UIAction { [weak self] _ in self?.onContextTap?() }, for: .touchUpInside)
        contextGauge.setContentCompressionResistancePriority(.required, for: .horizontal)

        var access = UIButton.Configuration.filled()
        access.cornerStyle = .capsule
        access.imagePadding = 5
        access.titleLineBreakMode = .byClipping
        access.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 9, bottom: 0, trailing: 9)
        access.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansSemibold, 12.5)
            return a
        }
        accessTag.configuration = access
        accessTag.accessibilityIdentifier = "composer-access"
        accessTag.setContentCompressionResistancePriority(.defaultHigh, for: .horizontal)

        for v in [modelButton, contextGauge, accessTag] as [UIView] {
            v.setContentHuggingPriority(.required, for: .horizontal)
            controlRow.addArrangedSubview(v)
        }
        NSLayoutConstraint.activate([
            modelButton.heightAnchor.constraint(equalToConstant: Self.control),
            contextGauge.heightAnchor.constraint(equalToConstant: 30),
            accessTag.heightAnchor.constraint(equalToConstant: 28),
        ])
        syncControls()
    }

    private func syncControls() {
        let c = controls
        var title = AttributedString(c.model)
        title.font = Fonts.ui(.sansSemibold, 13.5)
        title.foregroundColor = Palette.text
        if let effort = c.effort {
            var tail = AttributedString(" " + effort)
            tail.font = Fonts.ui(.sans, 13.5)
            tail.foregroundColor = Palette.tertiary
            title += tail
        }
        modelButton.configuration?.attributedTitle = title
        modelButton.configuration?.image = BrandMarks.image(for: c.harness, side: 14)
        modelButton.isHidden = c.model.isEmpty
        modelButton.accessibilityLabel = [c.model, c.effort].compactMap { $0 }.joined(separator: ", ")

        contextGauge.isHidden = c.context == nil
        if let context = c.context { contextGauge.show(context) }

        accessTag.isHidden = c.access == nil
        if let access = c.access {
            let ink = access.warning ? Palette.warning : Palette.accent
            accessTag.configuration?.title = access.warning ? (access.title.hasSuffix("Plan") ? "Full · Plan" : "Full") : access.title
            accessTag.configuration?.image = access.warning ? UIImage(systemName: "exclamationmark.triangle", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold)) : nil
            accessTag.configuration?.baseForegroundColor = ink
            accessTag.configuration?.baseBackgroundColor = access.warning ? Palette.warning.withAlphaComponent(0.13) : Palette.accentSoft
            accessTag.accessibilityLabel = "Access: \(access.title)"
        }
    }

    func openModelCard() {
        guard isCard, !modelButton.isHidden else { return }
        onModelTap?()
    }

    enum CardAnchor {
        case model
        case context
    }

    func showCard(_ card: ComposerCard, from anchor: CardAnchor) {
        guard shownCard == nil else { return }
        let refocus = textView.isFirstResponder
        shownCard = card
        card.onClose = { [weak self] in
            guard let self else { return }
            self.shownCard = nil
            self.updateMode(animated: true)
            guard refocus else { return }
            DispatchQueue.main.async {
                guard !self.closed, self.window != nil, !self.textView.isFirstResponder,
                      self.findViewController()?.presentedViewController == nil else { return }
                self.textView.becomeFirstResponder()
            }
        }
        card.present(from: anchor == .model ? modelButton : contextGauge, width: min(bounds.width + 8, 440))
        if card.isSheet { textView.resignFirstResponder() }
    }

    func beginFileMention() {
        beginQuery("@")
    }

    func beginCommands() {
        suggestions.caption = "Type to search commands, skills and files"
        beginQuery("/")
    }

    private func beginQuery(_ prefix: String) {
        let text = text
        let gap = text.isEmpty || text.hasSuffix(" ") || text.hasSuffix("\n") ? "" : " "
        self.text = text + gap + prefix
        textView.selectedRange = NSRange(location: (textView.text as NSString).length, length: 0)
        _ = textView.becomeFirstResponder()
        updateMentionQuery()
    }

    // MARK: Attachments

    private func toggleAttachCard() {
        if let attachCard { return attachCard.close() }
        guard let host = findViewController() else { return }
        let batch = UUID().uuidString
        let picker = AttachmentPicker(host: host, limit: 8 - images.count, attached: images.compactMap(\.assetId)) { [weak self] in
            guard let self else { return }
            self.swappingTiles = self.endStaging(batch)
            self.addImages($0)
            self.swappingTiles = false
        }
        picker.onStaging = { [weak self] in self?.beginStaging(batch, $0) }
        picker.onDrop = { [weak self] ids in
            for img in self?.images ?? [] where img.assetId.map(ids.contains) == true { self?.removeImage(id: img.id) }
        }
        let present = { [weak self] in
            guard let self, let window = self.window, self.attachCard == nil else { return }
            let commands: (() -> Void)? = self.invocationCatalog == nil ? nil : { [weak self] in self?.beginCommands() }
            self.attachCard = AttachCard.present(in: window, anchor: self.attachButton, composer: self, keyboard: self.keyboardFrame, picker: picker, commands: commands) { [weak self] in
                self?.attachCard = nil
            }
        }
        if textView.isFirstResponder { return present() }
        let center = NotificationCenter.default
        var waits: [NSObjectProtocol] = []
        var rising = false
        let go = {
            guard !waits.isEmpty else { return }
            waits.forEach(center.removeObserver)
            waits = []
            present()
        }
        waits = [
            center.addObserver(forName: UIResponder.keyboardWillShowNotification, object: nil, queue: .main) { [weak self] _ in
                rising = true
                for delay in [0, 0.05, 0.1, 0.15, 0.2, 0.3] {
                    DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
                        guard let self, let window = self.window, self.keyboardFrame != nil, KeyboardWindow.over(window) != nil else { return }
                        go()
                    }
                }
            },
            center.addObserver(forName: UIResponder.keyboardDidShowNotification, object: nil, queue: .main) { _ in go() },
        ]
        textView.becomeFirstResponder()
        // On a device the keyboard reports that it is rising a moment after the focus, so only a hardware keyboard opens the card at once.
        if GCKeyboard.coalesced != nil { DispatchQueue.main.async { if !rising { go() } } }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.7, execute: go)
    }

    private func beginStaging(_ batch: String, _ previews: [UIImage?]) {
        let room = max(0, 8 - images.count - stagingCells.values.reduce(0) { $0 + $1.count })
        let cells = previews.prefix(room).map(StagingCell.init)
        guard !cells.isEmpty else { return }
        stagingCells[batch, default: []] += cells
        cells.forEach(thumbs.addArrangedSubview)
        syncThumbs()
        refreshAction(animated: true)
        updateMode(animated: true)
    }

    private func endStaging(_ batch: String) -> Bool {
        guard let cells = stagingCells.removeValue(forKey: batch) else { return false }
        cells.forEach { $0.removeFromSuperview() }
        syncThumbs()
        refreshAction(animated: true)
        updateMode(animated: true)
        return true
    }

    @objc private func keyboardWillChangeFrame(_ note: Notification) {
        guard attachCard == nil, let window, let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect else { return }
        let local = window.convert(frame, from: window.screen.coordinateSpace)
        keyboardFrame = local.minY < window.bounds.height ? local : nil
    }

    /// How many more files the message can take.
    var room: Int { max(0, 8 - images.count) }

    func addImages(_ new: [StagedImage]) {
        images.append(contentsOf: new.prefix(room))
    }

    func clearImages() { images.removeAll() }

    private func commentsChip(_ comments: SessionChrome.Comments) -> UIButton {
        var c = UIButton.Configuration.filled()
        c.title = comments.title
        c.image = UIImage(systemName: "text.bubble", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11.5, weight: .semibold))
        c.imagePadding = 6
        c.baseForegroundColor = Palette.text
        c.baseBackgroundColor = Palette.controlFill
        c.cornerStyle = .capsule
        c.contentInsets = NSDirectionalEdgeInsets(top: 7, leading: 11, bottom: 7, trailing: 11)
        c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansMedium, 13.5)
            return a
        }
        let chip = UIButton(configuration: c)
        chip.accessibilityIdentifier = "composer-comments"
        let rows = comments.items.map { item in
            let remove = UIImage(systemName: "xmark.circle.fill")?
                .withTintColor(item.severity?.ink ?? Palette.secondary, renderingMode: .alwaysOriginal)
            return UIAction(title: item.text, subtitle: item.location, image: remove) { [weak self] _ in self?.onCommentRemove?(item.id) }
        }
        let clear = UIAction(title: comments.clear, image: UIImage(systemName: "xmark"), attributes: .destructive) { [weak self] _ in
            self?.onCommentsClear?()
        }
        chip.menu = UIMenu(children: [UIMenu(options: .displayInline, children: rows), clear])
        chip.showsMenuAsPrimaryAction = true
        return chip
    }

    private func removeImage(id: String) {
        guard let cell = thumbCells.removeValue(forKey: id) else { return }
        let remaining = images.filter { $0.id != id }
        if remaining.isEmpty { collapseDelay = 0.12 }
        if UIAccessibility.isReduceMotionEnabled {
            UIView.animate(withDuration: 0.12) { cell.alpha = 0 } completion: { _ in cell.removeFromSuperview() }
        } else {
            UIView.animate(withDuration: 0.22, delay: 0, options: [.beginFromCurrentState]) {
                cell.isHidden = true
                cell.transform = CGAffineTransform(scaleX: 0.6, y: 0.6)
                self.thumbs.layoutIfNeeded()
            } completion: { _ in cell.removeFromSuperview() }
            UIView.animate(withDuration: 0.15, delay: 0, options: [.beginFromCurrentState]) { cell.alpha = 0 }
        }
        images = remaining
    }

    private func syncGoesTo() {
        if !goesTo.isEmpty { goesToLine.show(goesTo) }
        let height = goesTo.isEmpty ? 0 : GoesToLine.height
        guard height != goesToHeight.constant else { return }
        let resize = {
            self.goesToHeight.constant = height
            self.goesToLine.alpha = height > 0 ? 1 : 0
            self.onHeightChange?()
            self.superview?.layoutIfNeeded()
        }
        if window != nil, !UIAccessibility.isReduceMotionEnabled { Ease.run(0.22, Ease.out, resize) } else { resize() }
    }

    private func syncThumbs() {
        quoteChip?.removeFromSuperview()
        quoteChip = quotes.isEmpty ? nil : makeQuoteChip()
        if let quoteChip { thumbs.insertArrangedSubview(quoteChip, at: 0) }
        commentsChipView?.removeFromSuperview()
        commentsChipView = comments.flatMap { $0.items.isEmpty ? nil : commentsChip($0) }
        if let commentsChipView { thumbs.insertArrangedSubview(commentsChipView, at: quoteChip == nil ? 0 : 1) }
        picksChip?.removeFromSuperview()
        picksChip = picks.map(makePicksChip)
        if let picksChip { thumbs.insertArrangedSubview(picksChip, at: 0) }

        let ids = Set(images.map(\.id))
        for (id, cell) in thumbCells where !ids.contains(id) {
            cell.removeFromSuperview()
            thumbCells[id] = nil
        }
        let wasEmpty = thumbCells.isEmpty
        var added: [ThumbCell] = []
        for img in images where thumbCells[img.id] == nil {
            let cell = ThumbCell(item: img, tile: img.isImage || img.isVideo ? nil : pastedTextTile(img))
            cell.onRemove = { [weak self] in self?.removeImage(id: img.id) }
            cell.onOpen = { [weak self, weak cell] in
                guard let self, let cell else { return }
                if img.isImage || img.isVideo { self.preview(img, from: cell) } else { self.previewPastedText(img) }
            }
            thumbCells[img.id] = cell
            thumbs.addArrangedSubview(cell)
            added.append(cell)
        }
        let pictures = images.filter(\.isImage)
        for (i, img) in pictures.enumerated() {
            thumbCells[img.id]?.accessibilityLabel = "Image \(i + 1) of \(pictures.count)"
        }

        let tiles = !images.isEmpty || !stagingCells.isEmpty
        let height: CGFloat = tiles ? 118 : quotes.isEmpty && !hasComments && picks == nil ? 0 : 46
        thumbs.layoutMargins = !tiles
            ? UIEdgeInsets(top: 12, left: 8, bottom: 0, right: 8)
            : UIEdgeInsets(top: 8, left: 8, bottom: 6, right: 8)
        let animated = window != nil && !UIAccessibility.isReduceMotionEnabled
        if animated, !swappingTiles, !added.isEmpty {
            UIView.performWithoutAnimation {
                for cell in added {
                    cell.alpha = 0
                    cell.transform = CGAffineTransform(scaleX: 0.4, y: 0.4)
                }
                thumbs.layoutIfNeeded()
            }
            for (n, cell) in added.enumerated() {
                let delay = (wasEmpty ? 0.12 : 0) + Double(n) * 0.04
                UIView.animate(withDuration: 0.42, delay: delay, usingSpringWithDamping: 0.86, initialSpringVelocity: 0, options: [.allowUserInteraction, .beginFromCurrentState]) { cell.transform = .identity }
                UIView.animate(withDuration: 0.16, delay: delay, options: [.allowUserInteraction, .beginFromCurrentState]) { cell.alpha = 1 }
            }
        } else if !added.isEmpty, !swappingTiles, window != nil {
            added.forEach { $0.alpha = 0 }
            UIView.animate(withDuration: 0.12) { added.forEach { $0.alpha = 1 } }
        }

        guard height != thumbsHeight.constant else { return }
        let resize = {
            self.thumbsHeight.constant = height
            self.onHeightChange?()
            self.superview?.layoutIfNeeded()
        }
        let delay = collapseDelay
        collapseDelay = 0
        guard animated else { return resize() }
        let spring = {
            UIView.animate(withDuration: 0.42, delay: 0, usingSpringWithDamping: 0.86, initialSpringVelocity: 0, options: [.allowUserInteraction, .beginFromCurrentState], animations: resize)
        }
        if delay > 0 { DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: spring) } else { spring() }
    }

    private func makePicksChip(_ picks: Picks) -> UIButton {
        var c = UIButton.Configuration.filled()
        c.title = picks.title
        c.subtitle = picks.detail
        c.titleLineBreakMode = .byTruncatingTail
        c.image = UIImage(systemName: picks.drafted > 0 ? "checklist.checked" : "checklist", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11.5, weight: .semibold))
        c.imagePadding = 6
        c.baseForegroundColor = Palette.text
        c.baseBackgroundColor = picks.drafted > 0 ? Palette.accent.withAlphaComponent(0.18) : Palette.controlFill
        c.cornerStyle = .capsule
        c.contentInsets = NSDirectionalEdgeInsets(top: 4, leading: 11, bottom: 4, trailing: 11)
        c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansMedium, 12.5)
            return a
        }
        c.subtitleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sans, 11)
            a.foregroundColor = Palette.secondary
            return a
        }
        let chip = UIButton(configuration: c)
        chip.accessibilityIdentifier = "composer-picks"
        chip.widthAnchor.constraint(lessThanOrEqualToConstant: 260).isActive = true
        chip.menu = UIMenu(children: [UIDeferredMenuElement.uncached { [weak self] complete in
            complete(self?.picksMenu?().map { [$0] } ?? [])
        }])
        chip.showsMenuAsPrimaryAction = true
        return chip
    }

    private func makeQuoteChip() -> UIButton {
        var q = UIButton.Configuration.filled()
        q.title = quoteChipLabel(count: UInt32(quotes.count))
        q.image = UIImage(systemName: "text.quote", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11.5, weight: .semibold))
        q.imagePadding = 6
        q.baseForegroundColor = Palette.text
        q.baseBackgroundColor = Palette.controlFill
        q.cornerStyle = .capsule
        q.contentInsets = NSDirectionalEdgeInsets(top: 7, leading: 11, bottom: 7, trailing: 11)
        q.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansMedium, 13.5)
            return a
        }
        let chip = UIButton(configuration: q)
        chip.accessibilityIdentifier = "composer-quotes"
        let previews = quotes.map { UIAction(title: $0.text, attributes: .disabled) { _ in } }
        let remove = UIAction(title: "Remove", image: UIImage(systemName: "xmark"), attributes: .destructive) { [weak self] _ in
            self?.quotes = []
        }
        chip.menu = UIMenu(children: [UIMenu(options: .displayInline, children: previews), remove])
        chip.showsMenuAsPrimaryAction = true
        return chip
    }

    private func pastedTextTile(_ item: StagedImage) -> UIView {
        let text = String(decoding: item.data, as: UTF8.self)
        let info = pastedTextPreview(reference: item.name, text: text)
        let tile = UIView()
        tile.backgroundColor = Palette.controlFill
        let icon = UIImageView(image: UIImage(systemName: "doc.text", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .medium)))
        icon.tintColor = Palette.secondary
        let title = UILabel()
        title.text = info.title
        title.font = Fonts.ui(.sansMedium, 13.5)
        title.textColor = Palette.text
        let subtitle = UILabel()
        subtitle.text = info.subtitle
        subtitle.font = Fonts.ui(.sans, 12)
        subtitle.textColor = Palette.tertiary
        let labels = UIStackView(arrangedSubviews: [title, subtitle])
        labels.axis = .vertical
        labels.spacing = 1
        let row = UIStackView(arrangedSubviews: [icon, labels])
        row.alignment = .center
        row.spacing = 9
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        tile.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: tile.leadingAnchor, constant: 12),
            row.trailingAnchor.constraint(lessThanOrEqualTo: tile.trailingAnchor, constant: -12),
            row.centerYAnchor.constraint(equalTo: tile.centerYAnchor),
        ])
        return tile
    }

    private func previewPastedText(_ item: StagedImage) {
        guard let vc = findViewController() else { return }
        PastedTextPreviewer.present(text: String(decoding: item.data, as: UTF8.self), reference: item.name, from: vc)
    }

    private func preview(_ item: StagedImage, from cell: ThumbCell) {
        guard let vc = findViewController() else { return }
        let peers = images.filter { item.isVideo ? $0.isVideo : $0.isImage }
        let index = peers.firstIndex { $0.id == item.id } ?? 0
        let start = cell.imageArea.convert(cell.imageArea.bounds, to: nil)
        let typing = textView.isFirstResponder
        if typing { textView.resignFirstResponder() }
        let refocus: (() -> Void)? = typing ? { [weak self] in _ = self?.textView.becomeFirstResponder() } : nil
        let preview = AttachmentPreview(item: item, index: index, count: peers.count, source: cell.imageArea, start: start, refocus: refocus) { [weak self] in
            self?.removeImage(id: item.id)
        }
        vc.present(preview, animated: false)
    }

    // MARK: Text

    func textView(_ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
        if text == " ", textView.text.isEmpty, let ghost {
            self.text = ghost
            return false
        }
        guard images.count < 8, pastesAsFile(pasted: text, draft: self.text) else { return !pastesChips(text, in: range) }
        images.append(.pastedText(text, name: nextPastedTextName(staged: images.map(\.name))))
        return false
    }

    private func pastesChips(_ text: String, in range: NSRange) -> Bool {
        guard text.contains("zeron-") else { return false }
        let words = chipped(text)
        guard ChipText.hasChips(words) else { return false }
        replaceWords(range, with: words)
        // (Refused, a paste puts the caret back where it was.)
        let caret = textView.selectedRange
        DispatchQueue.main.async { [weak self] in
            if self?.textView.textStorage.length ?? 0 >= caret.location { self?.textView.selectedRange = caret }
        }
        textChanged()
        return true
    }

    func textViewDidChange(_ textView: UITextView) {
        textChanged()
        updateMentionQuery()
    }

    func textViewDidChangeSelection(_ textView: UITextView) {
        if mentionQuery != nil { updateMentionQuery() }
        refreshRest()
    }

    private func recomputeTextHeight() {
        let preview = !isCard
        let lines = preview ? maxLines : 0
        let breakMode: NSLineBreakMode = preview ? .byTruncatingTail : .byWordWrapping
        if textView.textContainer.maximumNumberOfLines != lines || textView.textContainer.lineBreakMode != breakMode {
            textView.textContainer.maximumNumberOfLines = lines
            textView.textContainer.lineBreakMode = breakMode
        }
        measuredWidth = textView.bounds.width
        let width = max(40, textView.bounds.width)
        let fitting = textView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        let insets = textView.textContainerInset.top + textView.textContainerInset.bottom
        let maxHeight = font.lineHeight * CGFloat(maxLines) + insets
        let minHeight: CGFloat = isCard ? 46 : Self.compactHeight
        textView.isScrollEnabled = !preview && fitting > maxHeight
        if preview { textView.contentOffset = .zero }
        textHeight.constant = preview ? max(minHeight, fitting) : min(max(minHeight, fitting), maxHeight)
    }

    private var ghost: String? {
        closed || !goesTo.isEmpty ? nil : predictionPlaceholder(prediction: prediction, text: textView.text)
    }

    private func refreshPlaceholder() {
        let ghost = ghost
        placeholderLabel.text = goesTo.isEmpty ? ghost ?? placeholder : "Reply to that thread"
        placeholderLabel.isHidden = !textView.text.isEmpty
        acceptBadge.isHidden = ghost == nil
        textView.accessibilityCustomActions = ghost.map { ghost in
            [UIAccessibilityCustomAction(name: "Use suggestion") { [weak self] _ in
                self?.text = ghost
                return true
            }]
        }
    }

    /// What the prediction adds to a draft that begins it. Any case: the keyboard capitalizes the first letter by itself.
    private var predictionRest: String? {
        guard !closed, goesTo.isEmpty, !textView.text.isEmpty, let prediction,
              let typed = prediction.range(of: textView.text, options: [.anchored, .caseInsensitive]),
              typed.upperBound < prediction.endIndex else { return nil }
        return String(prediction[typed.upperBound...])
    }

    /// The rest stands at the caret, on its line, while the caret is at the draft's end.
    private func refreshRest() {
        let words = textView.text ?? ""
        let more = predictionRest
        let keyboard: UITextInlinePredictionType = more != nil || (words.isEmpty && prediction != nil) ? .no : .yes
        // The keyboard reads this again only on a reload, which waits for a word's end so it never lands inside one.
        if textView.inlinePredictionType != keyboard, words.last?.isWhitespace != false {
            textView.inlinePredictionType = keyboard
            if textView.isFirstResponder { textView.reloadInputViews() }
        }
        let end = NSRange(location: (words as NSString).length, length: 0)
        guard let more, textView.isFirstResponder, textView.selectedRange == end, textView.inlinePredictionType == .no else {
            rest.isHidden = true
            return
        }
        textView.layoutIfNeeded()
        let caret = textView.caretRect(for: textView.endOfDocument)
        let room = textView.bounds.width - caret.maxX
        rest.isHidden = !rest.show(more, room: room)
        rest.frame = CGRect(x: caret.maxX, y: caret.minY, width: min(room, rest.width), height: caret.height)
    }

    private func textChanged() {
        refreshPlaceholder()
        defer { refreshRest() }
        let before = textHeight.constant
        updateMode(animated: true)
        recomputeTextHeight()
        if abs(textHeight.constant - before) > 0.5 {
            UIView.animate(withDuration: 0.18, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
                self.onHeightChange?()
                self.superview?.layoutIfNeeded()
            }
        }
        refreshAction(animated: true)
        onDraftChange?()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if textView.bounds.width > 0, !textView.text.isEmpty, abs(textView.bounds.width - measuredWidth) > 0.5 || abs(textView.contentSize.height - textHeight.constant) > 1 {
            recomputeTextHeight()
            refreshRest()
        }
    }

    private var hasContent: Bool {
        !textView.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !images.isEmpty || !quotes.isEmpty || hasComments || hasPicks
    }

    private func refreshAction(animated: Bool) {
        let action: Action = running ? (hasContent ? .queue : .stop) : (resumable && !hasContent ? .resume : .send)
        let enabled = !closed && stagingCells.isEmpty && (action == .stop || action == .resume || hasContent)
        let steering = action == .queue && preferredDelivery == .steer && canSteer
        var config = UIButton.Configuration.filled()
        config.cornerStyle = .capsule
        let symbol: String
        switch action {
        case .send:
            symbol = "arrow.up"
            config.baseBackgroundColor = enabled ? Palette.accent : Palette.controlFill
            config.baseForegroundColor = enabled ? .white : Palette.tertiary
            config.contentInsets = .zero
        case .queue:
            symbol = "arrow.up"
            config.baseBackgroundColor = Palette.accent
            config.baseForegroundColor = .white
            config.contentInsets = .zero
        case .stop:
            symbol = "stop.fill"
            config.baseBackgroundColor = Palette.text
            config.baseForegroundColor = Palette.background
            config.contentInsets = .zero
        case .resume:
            symbol = "play.fill"
            config.baseBackgroundColor = Palette.accent
            config.baseForegroundColor = .white
            config.contentInsets = .zero
        }
        config.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: action == .stop ? 11 : 15, weight: .bold))
        let changed = currentAction != action
        currentAction = action
        let apply = {
            self.actionButton.configuration = config
            self.actionButton.isEnabled = enabled
            self.superview?.layoutIfNeeded()
        }
        if animated, changed, window != nil {
            UIView.animate(withDuration: 0.32, delay: 0, usingSpringWithDamping: 0.8, initialSpringVelocity: 0, options: [.allowUserInteraction, .beginFromCurrentState], animations: apply)
            actionButton.imageView?.addSymbolEffect(.bounce.byLayer, options: .nonRepeating)
        } else {
            apply()
        }
        switch action {
        case .send: actionButton.accessibilityLabel = "Send message"
        case .queue: actionButton.accessibilityLabel = steering ? "Steer" : "Queue message"
        case .stop: actionButton.accessibilityLabel = "Stop response"
        case .resume: actionButton.accessibilityLabel = "Resume"
        }
        if changed { onActionChange?() }
        // Long-press offers the other delivery modes mid-turn.
        if action == .queue {
            var items: [UIMenuElement] = [
                UIAction(title: "Queue for next turn", image: UIImage(systemName: "text.line.last.and.arrowtriangle.forward")) { [weak self] _ in self?.send(.queue) },
            ]
            if canSteer {
                items.append(UIAction(title: "Steer now", subtitle: "Deliver into the running turn", image: UIImage(systemName: "arrow.turn.down.right")) { [weak self] _ in self?.send(.steer) })
            }
            items.append(UIAction(title: "Stop and send", image: UIImage(systemName: "stop.circle"), attributes: .destructive) { [weak self] _ in self?.send(.interrupt) })
            actionButton.menu = UIMenu(title: "While the agent works", children: items)
            actionButton.showsMenuAsPrimaryAction = false
        } else {
            actionButton.menu = nil
        }
    }

    private func primaryAction() {
        switch currentAction {
        case .stop:
            UIImpactFeedbackGenerator(style: .rigid).impactOccurred()
            onStop?()
        case .send:
            send(.queue)
        case .queue:
            send(canSteer ? preferredDelivery : (preferredDelivery == .steer ? .queue : preferredDelivery))
        case .resume:
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
            _ = onSend?(resumePrompt(), [], .queue)
        }
    }

    private func send(_ mode: DeliveryMode) {
        guard hasContent, !closed else { return }
        if let catalog = slashCatalog, let command = typedWorkspaceCommand(catalog: catalog, text: textView.text) {
            textView.text = ""
            setSuggestionsVisible(false)
            textChanged()
            onWorkspaceCommand?(command)
            return
        }
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let quoted = quotes.map(\.text)
        let staged = images
        let away = onSendAway?(words, { withQuotes(text: $0, quotes: quoted) }, staged, mode) ?? .none
        guard away != .failed else { return }
        let body = withQuotes(text: composePicks?(words) ?? words, quotes: quoted)
        let result = away == .all ? .sent : onSend?(body, staged, mode) ?? .sent
        guard result != .kept else { return }
        setSuggestionsVisible(false)
        guard result == .sent else { return }
        text = ""
        images = []
        quotes = []
        onPicksSent?()
        textChanged()
    }

    override var keyCommands: [UIKeyCommand]? {
        [UIKeyCommand(title: "Send", action: #selector(commandReturn), input: "\r", modifierFlags: .command)]
    }

    @objc private func commandReturn() {
        if hasContent { primaryAction() }
    }
}

/// A staged attachment in the composer's row: a 104 pt image (or a pasted
/// text tile) with a remove button, keyed by `StagedImage.id`.
private final class ThumbCell: UIView {
    var onRemove: (() -> Void)?
    var onOpen: (() -> Void)?
    let imageArea: UIView

    init(item: StagedImage, tile: UIView?) {
        if let tile {
            imageArea = tile
        } else {
            let iv = UIImageView(image: item.thumbnail)
            iv.contentMode = .scaleAspectFill
            imageArea = iv
        }
        super.init(frame: .zero)
        imageArea.clipsToBounds = true
        imageArea.layer.cornerRadius = 22
        imageArea.layer.cornerCurve = .continuous
        imageArea.isUserInteractionEnabled = true
        imageArea.translatesAutoresizingMaskIntoConstraints = false
        imageArea.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(open)))
        addSubview(imageArea)

        var x = UIButton.Configuration.filled()
        x.image = UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 9, weight: .bold))
        x.baseBackgroundColor = UIColor.black.withAlphaComponent(0.5)
        x.baseForegroundColor = .white
        x.cornerStyle = .capsule
        x.contentInsets = .zero
        let remove = UIButton(configuration: x)
        remove.accessibilityLabel = item.isImage ? "Remove image" : item.isVideo ? "Remove video" : "Remove pasted text"
        remove.translatesAutoresizingMaskIntoConstraints = false
        remove.addAction(UIAction { [weak self] _ in self?.onRemove?() }, for: .touchUpInside)
        addSubview(remove)

        NSLayoutConstraint.activate([
            imageArea.topAnchor.constraint(equalTo: topAnchor),
            imageArea.bottomAnchor.constraint(equalTo: bottomAnchor),
            imageArea.leadingAnchor.constraint(equalTo: leadingAnchor),
            imageArea.trailingAnchor.constraint(equalTo: trailingAnchor),
            widthAnchor.constraint(equalToConstant: item.isImage || item.isVideo ? 104 : 168),
            heightAnchor.constraint(equalToConstant: 104),
            remove.topAnchor.constraint(equalTo: topAnchor, constant: 6),
            remove.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -6),
            remove.widthAnchor.constraint(equalToConstant: 26),
            remove.heightAnchor.constraint(equalToConstant: 26),
        ])
        imageArea.isAccessibilityElement = true
        imageArea.accessibilityTraits = .button
        imageArea.accessibilityIdentifier = item.isImage ? "composer-image" : item.isVideo ? "composer-video" : "composer-pasted-text"
        if item.isVideo {
            imageArea.accessibilityLabel = item.name
            let play = UIImageView(image: UIImage(systemName: "play.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .bold)))
            play.tintColor = .white
            play.contentMode = .center
            play.backgroundColor = UIColor.black.withAlphaComponent(0.5)
            play.layer.cornerRadius = 13
            play.translatesAutoresizingMaskIntoConstraints = false
            addSubview(play)
            NSLayoutConstraint.activate([
                play.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 6),
                play.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -6),
                play.widthAnchor.constraint(equalToConstant: 26),
                play.heightAnchor.constraint(equalToConstant: 26),
            ])
        } else if !item.isImage { imageArea.accessibilityLabel = pastedTextPreview(reference: item.name, text: String(decoding: item.data, as: UTF8.self)).title }
    }

    required init?(coder: NSCoder) { fatalError() }

    override var accessibilityLabel: String? {
        get { imageArea.accessibilityLabel }
        set { imageArea.accessibilityLabel = newValue }
    }

    @objc private func open() { onOpen?() }
}

private final class StagingCell: UIView {
    init(preview: UIImage?) {
        super.init(frame: .zero)
        let picture = UIImageView(image: preview)
        picture.contentMode = .scaleAspectFill
        picture.backgroundColor = Palette.controlFill
        let shade = UIView()
        shade.backgroundColor = UIColor.black.withAlphaComponent(0.35)
        let spinner = UIActivityIndicatorView(style: .medium)
        spinner.color = .white
        spinner.startAnimating()
        for v in [picture, shade, spinner] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        clipsToBounds = true
        layer.cornerRadius = 22
        layer.cornerCurve = .continuous
        NSLayoutConstraint.activate([
            widthAnchor.constraint(equalToConstant: 104),
            heightAnchor.constraint(equalToConstant: 104),
            picture.topAnchor.constraint(equalTo: topAnchor),
            picture.bottomAnchor.constraint(equalTo: bottomAnchor),
            picture.leadingAnchor.constraint(equalTo: leadingAnchor),
            picture.trailingAnchor.constraint(equalTo: trailingAnchor),
            shade.topAnchor.constraint(equalTo: topAnchor),
            shade.bottomAnchor.constraint(equalTo: bottomAnchor),
            shade.leadingAnchor.constraint(equalTo: leadingAnchor),
            shade.trailingAnchor.constraint(equalTo: trailingAnchor),
            spinner.centerXAnchor.constraint(equalTo: centerXAnchor),
            spinner.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        isAccessibilityElement = true
        accessibilityLabel = "Preparing attachment"
        accessibilityIdentifier = "composer-staging"
    }

    required init?(coder: NSCoder) { fatalError() }
}

final class ContextGauge: UIControl {
    private let ring = Ring()
    private let label = UILabel()

    override init(frame: CGRect) {
        super.init(frame: frame)
        layer.cornerRadius = 15
        layer.cornerCurve = .continuous
        ring.isUserInteractionEnabled = false
        label.font = Fonts.ui(.sansMedium, 12.5)
        let row = UIStackView(arrangedSubviews: [ring, label])
        row.spacing = 5
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            ring.widthAnchor.constraint(equalToConstant: 15),
            ring.heightAnchor.constraint(equalToConstant: 15),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 7),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -9),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityLabel = "Context"
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ context: ComposerControls.Context) {
        let f = context.fraction ?? 0
        let ink = ComposerControls.Context.tone(f, base: Palette.secondary)
        label.text = context.label
        label.textColor = ink
        ring.fraction = min(1, max(0, f))
        ring.ink = ink
        accessibilityValue = context.fraction == nil ? "\(context.label) window" : "\(context.label) used"
    }

    override var isHighlighted: Bool {
        didSet { backgroundColor = isHighlighted ? Palette.controlFill : .clear }
    }

    final class Ring: UIView {
        var rail = Palette.chip
        /// Of a 20 pt ring.
        var line: CGFloat = 2.6
        var fraction: Double = 0 { didSet { if fraction != oldValue { setNeedsDisplay() } } }
        var ink: UIColor = Palette.secondary { didSet { setNeedsDisplay() } }

        override init(frame: CGRect) {
            super.init(frame: frame)
            isOpaque = false
            backgroundColor = .clear
            contentMode = .redraw
        }

        required init?(coder: NSCoder) { fatalError() }

        override func draw(_ rect: CGRect) {
            let width = line * bounds.width / 20
            let radius = 7.5 * bounds.width / 20
            let center = CGPoint(x: bounds.midX, y: bounds.midY)
            let track = UIBezierPath(arcCenter: center, radius: radius, startAngle: 0, endAngle: .pi * 2, clockwise: true)
            track.lineWidth = width
            rail.setStroke()
            track.stroke()
            guard fraction > 0 else { return }
            let start = -CGFloat.pi / 2
            let arc = UIBezierPath(arcCenter: center, radius: radius, startAngle: start, endAngle: start + .pi * 2 * CGFloat(fraction), clockwise: true)
            arc.lineWidth = width
            arc.lineCapStyle = .round
            ink.setStroke()
            arc.stroke()
        }
    }
}
