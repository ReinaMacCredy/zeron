import UIKit

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private let delegate = UIApplication.shared.delegate as! AppDelegate
    private var app: AppModel { delegate.app }

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let scene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: scene)
        window.overrideUserInterfaceStyle = UIUserInterfaceStyle(rawValue: UserDefaults.standard.integer(forKey: "appearance")) ?? .unspecified
        window.tintColor = Palette.accent
        self.window = window
        let push = PushNotifications.shared
        push.install(app: app)
        push.openChat = { [weak self] chatId in
            guard let router = self?.window?.rootViewController as? AppRouter else { return false }
            router.openSession(chatId)
            return true
        }
        app.onSignedIn = { [weak self] in
            self?.showRoot(animated: true)
            self?.shellShown()
            self?.showOnboardingIfNeeded(animated: false)
        }
        app.onSignOut = { [weak self] in
            guard let self else { return }
            push.signingOut(client: self.app.client)
            self.app.signOutLocally()
            self.showRoot(animated: true)
        }
        let args = ProcessInfo.processInfo.arguments
        if let i = args.firstIndex(of: "-wallpaper"), i + 1 < args.count {
            if args[i + 1] == "none" {
                WallpaperStore.remove()
            } else if let image = UIImage(contentsOfFile: args[i + 1]) {
                WallpaperStore.set(image, name: (args[i + 1] as NSString).lastPathComponent)
            }
        }
        if let i = args.firstIndex(of: "-wallpaper-effect"), i + 1 < args.count,
           let effect = WallpaperStore.allEffects.first(where: { WallpaperStore.key($0) == args[i + 1] }) {
            WallpaperStore.effect = effect
        }
        if args.contains("-lab") {
            window.rootViewController = MainTabController.nav(TranscriptLabViewController())
        } else {
            showRoot(animated: false)
        }
        window.makeKeyAndVisible()
        if !args.contains("-lab") { shellShown() }
        delegate.sessionActivity.attach()
        if let url = connectionOptions.urlContexts.first?.url {
            DispatchQueue.main.async { [weak self] in self?.open(url) }
        }

        #if DEBUG
        if args.contains("-voice-preview") {
            app.voice.preview()
            if args.contains("-voice-stage") {
                DispatchQueue.main.async { [app] in window.rootViewController?.presentVoiceStage(app: app, source: nil) }
            }
        }
        #endif
        showOnboardingIfNeeded()
        #if DEBUG
        TerminalProbe.runIfAsked(app: app, router: window.rootViewController as? AppRouter)
        LiveBench.sessionIfAsked(app: app)
        LiveBench.openIfAsked(app: app, router: window.rootViewController as? AppRouter)
        LiveBench.listIfAsked(app: app, router: window.rootViewController as? AppRouter)
        ListCheck.runIfAsked(app: app, router: window.rootViewController as? AppRouter)
        #endif
        if let router = window.rootViewController as? AppRouter, let i = args.firstIndex(of: "-route"), i + 1 < args.count {
            let route = args[i + 1]
            DispatchQueue.main.async { [app] in
                let tabs = router as? MainTabController ?? (router as? UISplitViewController)?.viewController(for: .compact) as? MainTabController
                let needs = route.hasSuffix("/needs-you") || route == "needs-you"
                let chat = route.hasPrefix("chat:") ? String(route.dropFirst(5).prefix { $0 != "/" }) : nil
                if let chat { router.openSession(chat) }
                if needs {
                    DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                        var top = window.rootViewController
                        while let next = top?.presentedViewController { top = next }
                        if let top { NeedsYou.present(app: app, from: top, excluding: chat) }
                    }
                }
                if route == "new" { router.presentNewSession(prompt: nil) }
                if route == "more" { router.showSettings() }
                if route == "search" { router.showSearch() }
                if route == "drawer", let tabs, tabs.view.window != nil { tabs.showDrawer() }
                if route == "grid", let tabs, tabs.view.window != nil { tabs.showTab("more") }
                #if DEBUG
                if route.hasPrefix("cloud") || route.hasPrefix("providers") || route.hasPrefix("accounts") || route == "billing" || route == "welcome" { self.openCloudRoute(route) }
                #endif
                if route == "prs" { router.showPullRequests(git: false, history: false) }
                if route == "git" { router.showPullRequests(git: true, history: false) }
                if route == "git-history" { router.showPullRequests(git: true, history: true) }
                if route.hasPrefix("pr:") { router.openPullRequest(url: String(route.dropFirst(3)), deviceId: nil) }
                if route.hasPrefix("bots"), let tabs {
                    tabs.showBots(String(route.dropFirst(5)))
                }
                if route.hasPrefix("tasks"), let tabs {
                    tabs.showTasks(String(route.dropFirst(6)))
                }
                if route.hasPrefix("page:") || route.hasPrefix("doc:") || route == "whatsnew" || route == "live-activity" {
                    guard let tabs, tabs.view.window != nil else { return router.showSettings() }
                    if route == "whatsnew" {
                        tabs.presentSettings(animated: false) { WhatsNewViewController.present(from: $0) }
                        return
                    }
                    let nav = tabs.presentSettings(animated: false)
                    if route == "live-activity" { return nav.pushViewController(LiveActivitySettingsViewController(), animated: false) }
                    if route.hasPrefix("doc:") {
                        return nav.pushViewController(DocArticleViewController(id: String(route.dropFirst(4)), title: "Docs"), animated: false)
                    }
                    let spec = route.dropFirst(5).split(separator: "@", maxSplits: 1).map(String.init)
                    let page = spec.first ?? "mac"
                    guard let host = spec.count > 1 ? app.hostOptions.first(where: { $0.name == spec[1] }) : app.hostOptions.first else { return }
                    nav.pushViewController(HostPageViewController(app: app, deviceId: host.id, page: "mac", title: host.name), animated: false)
                    if page != "mac" { nav.pushViewController(HostPageViewController(app: app, deviceId: host.id, page: page, title: ""), animated: false) }
                }
            }
        }
    }

    @MainActor private func showOnboardingIfNeeded(animated: Bool = true) {
        let args = ProcessInfo.processInfo.arguments
        let forced = args.firstIndex(of: "-onboarding")
        guard app.isSignedIn, forced != nil || OnboardingViewController.shouldShow(for: app) else { return }
        var step = OnboardingViewController.Step.github
        if let i = forced, i + 1 < args.count {
            step = OnboardingViewController.Step(name: args[i + 1]) ?? .github
        }
        let onboarding = OnboardingViewController(app: app, step: step)
        onboarding.onFinish = { [weak self] startSession in
            guard startSession, let router = self?.window?.rootViewController as? AppRouter else { return }
            router.presentNewSession(prompt: nil)
        }
        DispatchQueue.main.async { [weak self] in
            self?.window?.rootViewController?.present(onboarding, animated: animated && !args.contains("-onboarding"))
        }
    }

    #if DEBUG
    @MainActor private func openCloudRoute(_ route: String) {
        guard let root = window?.rootViewController else { return }
        let parts = route.split(separator: ":").map(String.init)
        if parts.first == "providers" {
            return root.present(UINavigationController(rootViewController: ProvidersViewController(app: app, target: parts.dropFirst().first)), animated: false)
        }
        if parts.first == "accounts", let harness = parts.dropFirst().first, let host = app.hostOptions.first {
            let nav = UINavigationController(rootViewController: ProvidersViewController(app: app, target: host.id))
            nav.pushViewController(
                AgentAccountsViewController(app: app, target: .device(id: host.id, name: host.name, harness: harness, label: harness)),
                animated: false
            )
            return root.present(nav, animated: false)
        }
        if parts.first == "welcome" {
            let welcome = SignInViewController(app: app)
            welcome.modalPresentationStyle = .fullScreen
            return root.present(welcome, animated: false)
        }
        if parts.first == "billing" {
            return root.present(UINavigationController(rootViewController: BillingViewController(app: app)), animated: false)
        }
        let settings = CloudSettingsViewController(app: app)
        let nav = UINavigationController(rootViewController: settings)
        switch parts.dropFirst().first {
        case "billing": nav.pushViewController(BillingViewController(app: app), animated: false)
        case "agent":
            if let h = parts.dropFirst(2).first, let agent = CloudStore.agents.first(where: { $0.harness == h }) {
                nav.pushViewController(AgentAccountsViewController(app: app, target: .cloud(agent)), animated: false)
            }
        case "repos":
            root.present(UINavigationController(rootViewController: CloudRepoPickerViewController(app: app)), animated: false)
            return
        case "github":
            root.present(GitHubConnectViewController.sheet(app: app), animated: false)
            return
        default: break
        }
        root.present(nav, animated: false)
    }
    #endif

    private func shellShown() {
        guard app.isSignedIn else { return }
        if !app.isDemo { PushNotifications.shared.signedIn() }
        PushNotifications.shared.shellReady()
    }

    private func showRoot(animated: Bool) {
        guard let window else { return }
        let root: UIViewController = !app.isSignedIn ? SignInViewController(app: app) : SplitRootController(app: app)
        if let old = window.rootViewController, old.presentedViewController != nil {
            old.dismiss(animated: false)
        }
        guard animated, window.rootViewController != nil else {
            window.rootViewController = root
            return
        }
        UIView.transition(with: window, duration: 0.35, options: [.transitionCrossDissolve, .allowAnimatedContent]) {
            window.rootViewController = root
        }
    }

    func scene(_ scene: UIScene, openURLContexts URLContexts: Set<UIOpenURLContext>) {
        URLContexts.forEach { open($0.url) }
    }

    private func open(_ url: URL) {
        guard url.scheme == "zeron", let root = window?.rootViewController else { return }
        if url.host == "voice", app.voice.live {
            root.presentVoiceStage(app: app, source: nil)
        } else if url.host == "session", let chatId = url.pathComponents.dropFirst().first, let router = root as? AppRouter {
            router.openSession(chatId)
        }
    }

    func sceneDidEnterBackground(_ scene: UIScene) {
        app.didEnterBackground()
    }

    func sceneWillEnterForeground(_ scene: UIScene) {
        app.willEnterForeground()
    }
}
