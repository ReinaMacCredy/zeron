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
    private let source: FileLoad?
    private(set) var html: String?
    private let status = LoadStatusView(what: "page", retryId: "html-render-retry")
    private var loadedOnce = false
    private var crashes = 0
    private var rendered: (UIUserInterfaceStyle, Float)?
    // zeron_proto PAGE_BASE_URL: a host that never resolves, so relative references fail closed while import.meta.url resolves.
    private static let pageBase = URL(string: "https://page.zeron.invalid/")!
    // The pick script's own world: the page's scripts see the same DOM but not its channel or functions.
    private static let pickWorld = WKContentWorld.world(name: "zeron-picks")
    private static let pickScript = WKUserScript(source: htmlPickScript(), injectionTime: .atDocumentStart, forMainFrameOnly: true, in: pickWorld)

    init(load: FileLoad?) {
        source = load
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        config.allowsInlineMediaPlayback = true
        config.dataDetectorTypes = []
        config.userContentController.addUserScript(Self.pickScript)
        web = PageWebView(frame: .zero, configuration: config)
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
        self.load()
    }

    private func addStatus() {
        status.backgroundColor = Palette.controlFill
        status.layer.cornerRadius = 10
        status.layer.cornerCurve = .continuous
        status.frame = bounds
        status.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        status.onRetry = { [weak self] in self?.load() }
        addSubview(status)
    }

    private func load() {
        guard let source else { return status.fail(CancellationError()) }
        status.wait { source.progress() }
        Task { @MainActor [weak self] in
            do {
                while let data = try await source.next() {
                    guard let html = String(data: data, encoding: .utf8) else { throw CoreError.HostError(message: "not UTF-8 text") }
                    guard let self else { return }
                    status.done()
                    self.html = html
                    rendered = nil
                    render()
                    onLoad?()
                }
            } catch {
                if let self, self.html == nil { status.fail(error) }
            }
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
