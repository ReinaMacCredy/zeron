import UIKit
import WebKit

final class HtmlPageView: UIView, WKNavigationDelegate, WKUIDelegate, UIGestureRecognizerDelegate {
    var onHeight: ((CGFloat) -> Void)?
    var openURL: ((URL) -> Void)?
    var onLoad: (() -> Void)?
    /// A tap on one of the page's options, or the options it reported once loaded.
    var onPageMessage: ((PageMessage) -> Void)?
    /// The marks for its options (`pagePicksScript`), put back after every load.
    var picksState: String? {
        didSet { if picksState != oldValue { applyPicks() } }
    }
    var onQuote: ((String) -> Void)? {
        didSet { web.onQuote = onQuote == nil ? nil : { [weak self] in self?.quoteSelection() } }
    }
    var scrolls = false {
        didSet { web.scrollView.isScrollEnabled = scrolls }
    }
    private let web: PageWebView
    private let source: () async throws -> String
    private(set) var html: String?
    private let status = UIView()
    private let spinner = UIActivityIndicatorView(style: .medium)
    private let message = UILabel()
    private let retry: UIButton
    private var loadedOnce = false
    private var crashes = 0
    private var rendered: (UIUserInterfaceStyle, Float)?
    // zeron_proto PAGE_BASE_URL: a host that never resolves, so relative references fail closed while import.meta.url resolves.
    private static let pageBase = URL(string: "https://page.zeron.invalid/")!
    // The pick script's own world: the page's scripts see the same DOM but not its channel or functions.
    private static let pickWorld = WKContentWorld.world(name: "zeron-picks")
    private static let pickScript = WKUserScript(source: htmlPickScript(), injectionTime: .atDocumentStart, forMainFrameOnly: true, in: pickWorld)

    init(source: @escaping () async throws -> String) {
        self.source = source
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        config.allowsInlineMediaPlayback = true
        config.dataDetectorTypes = []
        config.userContentController.addUserScript(Self.pickScript)
        web = PageWebView(frame: .zero, configuration: config)
        var retryStyle = UIButton.Configuration.gray()
        retryStyle.title = "Retry"
        retryStyle.image = UIImage(systemName: "arrow.clockwise", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .medium))
        retryStyle.imagePadding = 6
        retryStyle.cornerStyle = .capsule
        retryStyle.baseForegroundColor = Palette.text
        retryStyle.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
            var a = a
            a.font = Fonts.ui(.sansMedium, 14)
            return a
        }
        retry = UIButton(configuration: retryStyle)
        super.init(frame: .zero)
        config.userContentController.add(HeightRelay(self), name: "zeron")
        config.userContentController.add(PickRelay(self), contentWorld: Self.pickWorld, name: "zeronPicks")
        web.isOpaque = false
        web.backgroundColor = .clear
        web.scrollView.backgroundColor = .clear
        web.scrollView.isScrollEnabled = false
        web.scrollView.contentInsetAdjustmentBehavior = .never
        web.scrollView.showsVerticalScrollIndicator = false
        web.allowsLinkPreview = false
        web.navigationDelegate = self
        web.uiDelegate = self
        web.frame = bounds
        web.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        web.accessibilityIdentifier = "html-render-page"
        let press = UILongPressGestureRecognizer(target: self, action: #selector(pressed(_:)))
        press.cancelsTouchesInView = false
        press.delaysTouchesBegan = false
        press.minimumPressDuration = 0.3
        press.delegate = self
        web.addGestureRecognizer(press)
        addSubview(web)
        addStatus()
        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitPreferredContentSizeCategory.self]) { (self: HtmlPageView, _) in
            self.render()
        }
        load()
    }

    private func addStatus() {
        status.backgroundColor = Palette.controlFill
        status.layer.cornerRadius = 10
        status.layer.cornerCurve = .continuous
        status.frame = bounds
        status.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        spinner.color = Palette.tertiary
        message.font = Fonts.ui(.sans, 13)
        message.textColor = Palette.secondary
        message.textAlignment = .center
        message.numberOfLines = 0
        retry.accessibilityIdentifier = "html-render-retry"
        retry.addAction(UIAction { [weak self] _ in self?.load() }, for: .touchUpInside)
        let stack = UIStackView(arrangedSubviews: [spinner, message, retry])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false
        status.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: status.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: status.centerYAnchor),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: status.leadingAnchor, constant: 16),
            stack.topAnchor.constraint(greaterThanOrEqualTo: status.topAnchor, constant: 8),
        ])
        addSubview(status)
    }

    private func load() {
        status.isHidden = false
        spinner.startAnimating()
        spinner.isHidden = false
        message.text = "Loading page"
        retry.isHidden = true
        let source = self.source
        Task { @MainActor [weak self] in
            let loaded: Result<String, Error>
            do { loaded = .success(try await source()) } catch { loaded = .failure(error) }
            guard let self else { return }
            spinner.stopAnimating()
            spinner.isHidden = true
            switch loaded {
            case let .failure(error):
                message.text = Self.failure(error)
                retry.isHidden = false
            case let .success(html):
                status.isHidden = true
                self.html = html
                render()
                onLoad?()
            }
        }
    }

    private static func failure(_ error: Error) -> String {
        switch error as? CoreError {
        case let .HostUnavailable(detail)? where detail.hasSuffix("timed out"):
            "The computer this page is on is taking too long to answer. The connection may be slow."
        case .HostUnavailable?:
            "The computer this page is on isn't reachable. It may be asleep or offline."
        case .Network?:
            "This device is offline."
        case .Unsupported?:
            "The computer this page is on needs a newer Zeron to show it."
        case .Auth?:
            "Sign in again to load this page."
        case .NotFound?, .HostError?:
            "The computer this page is on couldn't read it."
        default:
            "Couldn't load this page."
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    deinit {
        web.configuration.userContentController.removeScriptMessageHandler(forName: "zeron")
        web.configuration.userContentController.removeScriptMessageHandler(forName: "zeronPicks", contentWorld: Self.pickWorld)
    }

    private func applyPicks() {
        guard let picksState, html != nil else { return }
        web.evaluateJavaScript(picksState, in: nil, in: Self.pickWorld) { _ in }
    }

    // A selection's menu shows only once the composer gives up focus.
    @objc private func pressed(_ g: UILongPressGestureRecognizer) {
        guard g.state == .began else { return }
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        true
    }

    private func quoteSelection() {
        web.evaluateJavaScript(htmlSelectionCall(), in: nil, in: Self.pickWorld) { [weak self] result in
            guard case let .success(value) = result, let text = value as? String,
                  !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { return }
            self?.onQuote?(text)
        }
    }

    fileprivate func received(_ body: Any) {
        guard let text = body as? String, let message = pageMessage(body: text) else { return }
        if case .ready = message { applyPicks() }
        onPageMessage?(message)
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        render()
    }

    private func render() {
        guard let html, window != nil else { return }
        let key = (traitCollection.userInterfaceStyle, Float(UIFontMetrics(forTextStyle: .body).scaledValue(for: 17) / 17))
        if let rendered, rendered == key { return }
        rendered = key
        loadedOnce = false
        web.loadHTMLString(htmlRenderDocument(html: html, dark: key.0 == .dark, textScale: key.1), baseURL: Self.pageBase)
    }

    fileprivate func report(_ body: Any) {
        guard let text = body as? String, let data = text.data(using: .utf8),
              let message = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let height = (message["height"] as? NSNumber)?.doubleValue
        else { return }
        onHeight?(CGFloat(height))
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
        let url = action.request.url
        let address = url?.absoluteString ?? ""
        guard let frame = action.targetFrame else { return decisionHandler(.cancel) }
        if !frame.isMainFrame { return decisionHandler(url?.isFileURL == true ? .cancel : .allow) }
        if !loadedOnce {
            loadedOnce = true
            return decisionHandler(address == Self.pageBase.absoluteString ? .allow : .cancel)
        }
        if address.hasPrefix(Self.pageBase.absoluteString + "#") { return decisionHandler(.allow) }
        if action.navigationType == .linkActivated, let url, Self.leavesForBrowser(url) { openURL?(url) }
        decisionHandler(.cancel)
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse, decisionHandler: @escaping @MainActor (WKNavigationResponsePolicy) -> Void) {
        decisionHandler(response.canShowMIMEType ? .allow : .cancel)
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if action.navigationType == .linkActivated, let url = action.request.url, Self.leavesForBrowser(url) { openURL?(url) }
        return nil
    }

    func webView(_ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin, initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType, decisionHandler: @escaping @MainActor (WKPermissionDecision) -> Void) {
        decisionHandler(.deny)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        crashes += 1
        guard crashes <= 2 else { return }
        rendered = nil
        render()
    }

    private static func leavesForBrowser(_ url: URL) -> Bool {
        (url.scheme == "http" || url.scheme == "https") && url.host() != nil && url.host() != pageBase.host() && url.user == nil && url.password == nil
    }
}

/// Adds "Quote in reply" to the menu over a selection in the page.
private final class PageWebView: WKWebView {
    var onQuote: (() -> Void)?

    override func buildMenu(with builder: UIMenuBuilder) {
        super.buildMenu(with: builder)
        guard let onQuote, builder.system == .context else { return }
        let quote = UIAction(title: "Quote in reply", image: UIImage(systemName: "text.quote")) { _ in onQuote() }
        builder.insertChild(UIMenu(options: .displayInline, children: [quote]), atStartOfMenu: .root)
    }
}

private final class PickRelay: NSObject, WKScriptMessageHandler {
    weak var page: HtmlPageView?

    init(_ page: HtmlPageView) { self.page = page }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame else { return }
        page?.received(message.body)
    }
}

private final class HeightRelay: NSObject, WKScriptMessageHandler {
    weak var page: HtmlPageView?

    init(_ page: HtmlPageView) { self.page = page }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame else { return }
        page?.report(message.body)
    }
}
