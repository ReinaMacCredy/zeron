#if DEBUG
import UIKit
import WebKit

/// What one stretch of a running chat costs: frames that came late, CPU time, and the parts `TranscriptPerf` adds up.
@MainActor
final class LiveMeter: NSObject {
    private var link: CADisplayLink?
    private var last: CFTimeInterval = 0
    private var frames = 0, late = 0, lateMs = 0.0, worstMs = 0.0
    private var began = (wall: 0.0, main: UInt64(0), process: UInt64(0))

    func start() {
        TranscriptPerf.reset()
        began = (CACurrentMediaTime(), clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID), clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID))
        let link = CADisplayLink(target: self, selector: #selector(tick(_:)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    @objc private func tick(_ link: CADisplayLink) {
        if last > 0 {
            let gap = link.timestamp - last, budget = link.targetTimestamp - link.timestamp
            frames += 1
            worstMs = max(worstMs, gap * 1000)
            if gap > budget * 1.5 {
                late += 1
                lateMs += (gap - budget) * 1000
            }
        }
        last = link.timestamp
    }

    func stop(_ name: String, batches: Int, list: UIView) -> [String: Any] {
        link?.invalidate()
        let seconds = CACurrentMediaTime() - began.wall
        let main = Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - began.main) / 1e6
        let process = Double(clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - began.process) / 1e6
        func short(_ v: Double) -> Double { (v * 1000).rounded() / 1000 }
        var parts: [String: Any] = [:]
        for (part, sum) in TranscriptPerf.sums {
            parts[part.rawValue] = ["n": sum.count, "ms": short(sum.ms), "amount": sum.amount.rounded()]
        }
        let canvas = Self.canvases(in: list.layer)
        return [
            "name": name, "batches": batches, "seconds": short(seconds), "mainMs": short(main), "processMs": short(process),
            "frames": frames, "late": late, "lateMsPerS": short(lateMs / seconds), "worstMs": short(worstMs), "parts": parts,
            "canvases": canvas.count, "canvasMB": short(canvas.pixels * 4 / 1_048_576), "footprintMB": short(Self.footprint()),
        ]
    }

    private static func canvases(in layer: CALayer) -> (count: Int, pixels: Double) {
        var sum = (count: 0, pixels: 0.0)
        if layer.delegate is RowCanvas, layer.contents != nil {
            sum = (1, Double(layer.bounds.width * layer.bounds.height * layer.contentsScale * layer.contentsScale))
        }
        for child in layer.sublayers ?? [] {
            let inner = canvases(in: child)
            sum = (sum.count + inner.count, sum.pixels + inner.pixels)
        }
        return sum
    }

    private static func footprint() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let code = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        return code == KERN_SUCCESS ? Double(info.phys_footprint) / 1_048_576 : 0
    }
}

/// Rocks the list between its end and `reach` above it, on a fixed path.
@MainActor
private final class Sway: NSObject {
    private weak var list: TranscriptListView?
    private var link: CADisplayLink?
    private let since = CACurrentMediaTime()
    private let reach: CGFloat = 1100

    init(_ list: TranscriptListView) {
        self.list = list
        super.init()
        list.releaseFollow()
        let link = CADisplayLink(target: self, selector: #selector(tick(_:)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    @objc private func tick(_ link: CADisplayLink) {
        guard let list else { return link.invalidate() }
        list.contentOffset.y = list.maxOffsetY - reach * (1 - cos(2 * .pi * (link.targetTimestamp - since) / 3)) / 2
    }

    func stop() { link?.invalidate() }
}

/// How long the main thread goes without a rest. The last to be told before it rests, so what Core Animation lays out and commits then counts.
private final class BusyMeter {
    private(set) var longest = 0.0
    private(set) var busy = 0.0
    private var since = CACurrentMediaTime()
    private var observer: CFRunLoopObserver?

    init() {
        observer = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.afterWaiting.rawValue | CFRunLoopActivity.beforeWaiting.rawValue, true, .max) { [weak self] _, activity in
            guard let self else { return }
            let now = CACurrentMediaTime()
            if activity == .beforeWaiting {
                longest = max(longest, now - since)
                busy += now - since
            }
            since = now
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }

    deinit { CFRunLoopRemoveObserver(CFRunLoopGetMain(), observer, .commonModes) }

    func reset() { (longest, busy) = (0, 0) }
}

enum LiveBench {
    static func asked(_ name: String) -> Bool { ProcessInfo.processInfo.arguments.contains(name) }

    static func number(_ name: String) -> Int? {
        let args = ProcessInfo.processInfo.arguments
        return args.firstIndex(of: name).flatMap { $0 + 1 < args.count ? Int(args[$0 + 1]) : nil }
    }

    static func save(_ report: Any, as name: String) {
        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        guard let data = try? JSONSerialization.data(withJSONObject: report, options: [.sortedKeys]) else { return }
        try? data.write(to: docs.appendingPathComponent(name), options: .atomic)
    }

    static func pause(_ seconds: Double) async { try? await Task.sleep(for: .seconds(seconds)) }

    /// The phases of `-lab -heavy`: words, then tool calls, each with the list at its end and with it in motion.
    @MainActor
    static func run(list: TranscriptListView, heavy: HeavyTranscript, say: @escaping (String) -> Void, show: @escaping () -> Void) async {
        var word = 0
        func words(_ count: Int) -> String {
            let next = (0..<count).map { HeavyTranscript.stream[(word + $0) % HeavyTranscript.stream.count] }.joined(separator: " ")
            word += count
            return next + " "
        }
        @MainActor func phase(_ name: String, batches: Int, moving: Bool, _ batch: () -> Void) async -> [String: Any] {
            if !moving { list.scrollToBottom(animated: false) }
            await pause(1)
            let sway = moving ? Sway(list) : nil
            let meter = LiveMeter()
            meter.start()
            for _ in 0..<batches {
                batch()
                await pause(0.05)
            }
            await pause(0.4)
            let result = meter.stop(name, batches: batches, list: list)
            sway?.stop()
            return result
        }
        await pause(3)
        say("")
        if asked("-heavystill") {
            for _ in 0..<150 { say(words(4)); await pause(0.05) }
            // The words end inside a code block: one box over several sheets.
            say("\n" + (0..<60).map { "    let row\($0) = rows[\($0)].height;\n" }.joined())
            await pause(0.5)
            heavy.startGroup(lines: 12)
            for _ in 0..<28 { heavy.grow(); show(); await pause(0.05) }
            await pause(2)
            let end = list.maxOffsetY
            for i in 0..<18 {
                list.releaseFollow()
                list.contentOffset.y = max(0, end - CGFloat(i) * 700)
                await pause(2.5)
                let picture = UIGraphicsImageRenderer(bounds: list.bounds).image { _ in list.drawHierarchy(in: list.bounds, afterScreenUpdates: true) }
                let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
                try? picture.pngData()?.write(to: docs.appendingPathComponent(String(format: "still-%02d.png", i)))
            }
            save(["height": end], as: "still.json")
            return
        }
        var phases: [[String: Any]] = []
        for moving in [false, true] {
            phases.append(await phase(moving ? "text-moving" : "text-rest", batches: 120, moving: moving) { say(words(4)) })
        }
        for moving in [false, true] {
            heavy.startGroup(lines: 12)
            show()
            phases.append(await phase(moving ? "tools-moving" : "tools-rest", batches: 48, moving: moving) {
                heavy.grow()
                show()
            })
        }
        list.scrollToBottom(animated: false)
        await pause(1)
        let meter = LiveMeter(), fling = ScrollBench(list: list)
        meter.start()
        await withCheckedContinuation { done in fling.run(passes: 2) { _ in done.resume() } }
        phases.append(meter.stop("fling", batches: 0, list: list))
        save(["messages": heavy.entries.count, "phases": phases], as: "heavy.json")
    }

    /// `-lab -heavy -pageprobe`: whether a page's scripts run on while nobody sees it. The page notes the time of each
    /// drawn frame and timer; they are counted per stage at the end, so asking does not wake it.
    @MainActor
    static func probePage(list: TranscriptListView) async {
        await pause(5)
        list.releaseFollow()
        while web(in: list) == nil, list.contentOffset.y > 0 {
            list.contentOffset.y = max(0, list.contentOffset.y - 600)
            await pause(0.4)
        }
        guard let first = web(in: list), let page = first.superview else { return save(["error": "no page"], as: "page.json") }
        let vc = list.findViewController()
        @MainActor func ask(_ script: String) async -> Any? {
            await withCheckedContinuation { done in first.evaluateJavaScript(script) { value, _ in done.resume(returning: value) } }
        }
        list.contentOffset.y = page.convert(page.bounds, to: list).midY - list.bounds.height / 2
        await pause(1)
        let born = await ask("window.born") as? Double
        let home = list.contentOffset.y, off = page.convert(page.bounds, to: list).minY - list.bounds.height - 500, far = home > 7000 ? home - 6000 : home + 6000
        var stages: [(String, Double, Double)] = []
        @MainActor func stage(_ name: String, enter: () -> Void, leave: () -> Void) async {
            enter()
            await pause(2.5)
            let from = Date().timeIntervalSince1970 * 1000
            await pause(4)
            stages.append((name, from, Date().timeIntervalSince1970 * 1000))
            leave()
            await pause(1.5)
        }
        await stage("shown", enter: {}, leave: {})
        await stage("just off screen", enter: { list.contentOffset.y = off }, leave: { list.contentOffset.y = home })
        await stage("far away", enter: { list.contentOffset.y = far }, leave: { list.contentOffset.y = home })
        let settled = ink(of: page)
        var back: [[Double]] = []
        for away in [off, far] {
            list.contentOffset.y = away
            await pause(4)
            list.contentOffset.y = home
            let start = CACurrentMediaTime()
            var seen: [Double] = []
            while CACurrentMediaTime() - start < 0.6 {
                await pause(0.016)
                seen.append((ink(of: page) / max(settled, 1) * 100).rounded())
            }
            back.append(seen)
            await pause(1)
        }
        await stage("under another screen", enter: { vc?.navigationController?.pushViewController(UIViewController(), animated: false) }, leave: { vc?.navigationController?.popViewController(animated: false) })
        await stage("under a sheet", enter: { vc?.present(UIViewController(), animated: false) }, leave: { vc?.dismiss(animated: false) })
        await stage("shown again", enter: {}, leave: {})
        let ticks = await ask("window.ticks") as? [[Any]] ?? []
        let after = await ask("window.born") as? Double
        save([
            "sameDocument": born != nil && born == after,
            "paintedAfterReturn": back,
            "stages": stages.map { name, from, to -> [String: Any] in
                let inside = ticks.filter { ($0.last as? Double).map { $0 >= from && $0 < to } ?? false }
                let perSecond = { (kind: String) in Double(inside.filter { $0.first as? String == kind }.count) / ((to - from) / 1000) }
                return ["name": name, "framesPerS": perSecond("f").rounded(), "timersPerS": perSecond("t").rounded()]
            },
        ], as: "page.json")
    }

    /// `-demo -openbench [chats]`: what the main thread does when a loaded chat is opened from another one, on an account
    /// with that many chats more and a wallpaper behind them.
    @MainActor
    static func openIfAsked(app: AppModel, router: AppRouter?) {
        guard asked("-openbench"), let router, let client = app.client else { return }
        Task {
            let ids = ["chat-veil", "chat-picker"], count = number("-openbench") ?? 1700
            await pause(3)
            let size = CGSize(width: 1200, height: 1600)
            let art = UIGraphicsImageRenderer(size: size).image { ctx in
                for i in 0..<600 {
                    UIColor(hue: CGFloat(i % 97) / 97, saturation: 0.6, brightness: 0.8, alpha: 1).setFill()
                    ctx.fill(CGRect(x: CGFloat(i * 193 % 1200), y: CGFloat(i * 389 % 1600), width: 160, height: 160))
                }
            }
            WallpaperStore.set(art, name: "Lab")
            WallpaperStore.chatBackground.enabled = true
            guard let host = client.sessionRow(chatId: ids[0])?.deviceId else { return save(["error": "no chat"], as: "open.json") }
            let config = client.sessionConfig(chatId: ids[0])
            await Task.detached {
                for i in 0..<count {
                    _ = try? client.createSession(newSession: NewSession(target: .projectless(deviceId: host), config: config, branch: nil, cwd: nil, title: "Lab \(i)"))
                }
            }.value
            for id in ids {
                router.openSession(id)
                await pause(4)
            }
            let meter = BusyMeter()
            @MainActor func open(_ id: String) async -> [String: Any] {
                let unread = app.row(id)?.unseen == true
                meter.reset()
                let start = CACurrentMediaTime()
                router.openSession(id)
                let tap = CACurrentMediaTime() - start
                var read: Double?
                while CACurrentMediaTime() - start < 2 {
                    await pause(0.01)
                    if unread, read == nil, app.row(id)?.unseen == false { read = CACurrentMediaTime() - start }
                }
                var report: [String: Any] = ["tapMs": (tap * 1000).rounded(), "longestMs": (meter.longest * 1000).rounded(), "busyMs": (meter.busy * 1000).rounded()]
                if let read { report["dotGoneMs"] = (read * 1000).rounded() }
                return report
            }
            var opens: [[String: Any]] = [], stills: [Double] = []
            for i in 0..<8 {
                opens.append(await open(ids[i % 2]))
                stills.append(pageStill())
                save(["opens": opens, "pageStillMs": stills], as: "open-part.json")
            }
            let new = app.frontPage.sessions.first { $0.unseen }?.id
            let first = if let new { await open(new) } else { [String: Any]() }
            WallpaperStore.chatBackground.enabled = false
            WallpaperStore.remove()
            save(["chats": client.workspace().projects.count, "added": count, "opens": opens, "unread": first, "pageStillMs": stills], as: "open.json")
        }
    }

    // MARK: The chat list

    /// An account of a size like a real one: open chats, a shelf of settled ones, archived ones and groups. Returns the open ones.
    @MainActor
    private static func growAccount(_ client: CoreClient, by count: Int, like chat: String) async -> [String] {
        guard let host = client.sessionRow(chatId: chat)?.deviceId else { return [] }
        let config = client.sessionConfig(chatId: chat)
        return await Task.detached {
            var open: [String] = [], archived: [String] = []
            let groups = (0..<16).compactMap { try? client.createSection(name: "Group \($0)") }
            for i in 0..<count {
                guard let id = try? client.createSession(newSession: NewSession(target: .projectless(deviceId: host), config: config, branch: nil, cwd: nil, title: "Lab \(i)")) else { continue }
                switch i % 20 {
                case 0..<8:
                    open.append(id)
                    if i % 40 < 5, !groups.isEmpty { try? client.assignSection(chatId: id, sectionId: groups[i / 40 % groups.count]) }
                case 8..<15: try? client.setSessionSettled(chatId: id, settled: true)
                default: archived.append(id)
                }
            }
            try? client.archiveSessions(load: ArchiveLoad(threads: UInt32(archived.count), chatIds: archived, sectionIds: []), archived: true)
            return open
        }.value
    }

    /// `-demo -listbench [chats]`: what a change of one chat costs the main thread, with a chat open and with the list on screen.
    @MainActor
    static func listIfAsked(app: AppModel, router: AppRouter?) {
        guard asked("-listbench"), let router, let client = app.client else { return }
        Task {
            await pause(3)
            let count = number("-listbench") ?? 1700
            let open = await growAccount(client, by: count, like: "chat-veil")
            let loose = open.filter { client.sessionRow(chatId: $0)?.sectionId == nil }
            guard loose.count > 40 else { return save(["error": "no chats"], as: "list.json") }
            router.openSession("chat-veil")
            await pause(6)
            guard let view = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first else { return }
            let busy = BusyMeter()
            var phases: [[String: Any]] = []
            var turn = 0
            @MainActor func phase(_ name: String, _ changes: Int = 24, _ change: @escaping @MainActor (Int) -> Void) async {
                let meter = LiveMeter()
                busy.reset()
                meter.start()
                for _ in 0..<changes {
                    turn += 1
                    change(turn)
                    await pause(0.35)
                }
                var report = meter.stop(name, batches: changes, list: view)
                report["busyMs"] = (busy.busy * 1000).rounded()
                report["longestMs"] = (busy.longest * 10_000).rounded() / 10
                phases.append(report)
                save(["chats": app.sessionRows.count, "phases": phases], as: "list-part.json")
                await pause(1)
            }
            @MainActor func elsewhere(_ work: @escaping @Sendable () -> Void) { Task.detached { work() } }
            let rename: @MainActor (Int) -> Void = { n in elsewhere { try? client.renameSession(chatId: loose[20 + n % 8], title: "Renamed \(n)") } }
            let shift: @MainActor (Int) -> Void = { n in elsewhere { try? client.setSessionSettled(chatId: loose[30 + n / 2 % 8], settled: n % 2 == 0) } }
            let own: @MainActor (Int) -> Void = { n in
                try? client.renameSession(chatId: loose[20 + n % 8], title: "Mine \(n)")
                app.workspaceDidChange()
            }
            await phase("rest") { _ in }
            await phase("chat open, a row changes", 24, rename)
            await phase("chat open, a row moves", 24, shift)
            await phase("chat open, own action", 24, own)
            if let handle = client.session(chatId: "chat-veil") {
                _ = try? handle.send(request: SendRequest(text: "Show the streaming path again.", attachments: [], worktree: nil, busy: .queue))
                await pause(2)
                await phase("chat answers", 16) { _ in }
                await phase("chat answers, a row changes", 16, rename)
                try? handle.interrupt()
                await pause(2)
            }
            let tabs = router as? MainTabController ?? (router as? UISplitViewController)?.viewController(for: .compact) as? MainTabController
            tabs?.showDrawer()
            await pause(2)
            await phase("list on screen, at rest") { _ in }
            await phase("list on screen, a row changes", 24, rename)
            await phase("list on screen, a row moves", 24, shift)
            let first = app.frontPage.sessions.prefix(4).map(\.id)
            guard first.count == 4, let list = ListCheck.list(under: router as? UIViewController), let path = list.dataSource.indexPath(for: .session(first[0])) else { return }
            list.collectionView.scrollToItem(at: path, at: .top, animated: false)
            await pause(1)
            await phase("list on screen, its first row changes", 24) { n in elsewhere { try? client.renameSession(chatId: first[0], title: "First \(n)") } }
            await phase("list on screen, its fourth row moves", 24) { n in elsewhere { try? client.setSessionSettled(chatId: first[3], settled: n % 2 == 0) } }
            save(["chats": app.sessionRows.count, "phases": phases], as: "list.json")
        }
    }

    /// A picture of the whole page as the drawer's blur takes it.
    @MainActor
    private static func pageStill() -> Double {
        guard let page = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first?.rootViewController?.view else { return 0 }
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1.5
        format.opaque = true
        format.preferredRange = .standard
        let start = CACurrentMediaTime()
        _ = UIGraphicsImageRenderer(size: page.bounds.size, format: format).image { _ in page.drawHierarchy(in: page.bounds, afterScreenUpdates: true) }
        return ((CACurrentMediaTime() - start) * 10_000).rounded() / 10
    }

    /// How many points of the page show its colored square.
    @MainActor
    private static func ink(of page: UIView) -> Double {
        guard let window = page.window else { return 0 }
        let rect = page.convert(page.bounds, to: window)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let picture = UIGraphicsImageRenderer(size: rect.size, format: format).image { _ in
            window.drawHierarchy(in: CGRect(origin: CGPoint(x: -rect.minX, y: -rect.minY), size: window.bounds.size), afterScreenUpdates: false)
        }
        guard let image = picture.cgImage else { return 0 }
        var bytes = [UInt8](repeating: 0, count: image.width * image.height * 4)
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let ctx = CGContext(data: &bytes, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: image.width * 4, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return 0 }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        return Double(stride(from: 0, to: bytes.count, by: 4).count { i in
            let rgb = bytes[i...i + 2]
            return Int(rgb.max()!) - Int(rgb.min()!) > 40
        })
    }

    @MainActor
    private static func web(in view: UIView) -> WKWebView? {
        if let web = view as? WKWebView { return web }
        return view.subviews.lazy.compactMap { web(in: $0) }.first
    }

    /// `-demo -turns N -route chat:chat-veil -sessionbench`: the whole session screen while its chat answers.
    @MainActor
    static func sessionIfAsked(app: AppModel) {
        guard asked("-sessionbench") else { return }
        Task {
            let chat = "chat-veil"
            while SessionViewController.live(chat)?.view.window == nil { await pause(0.2) }
            await pause(4)
            guard let list = SessionViewController.live(chat)?.transcript as? TranscriptListView, let handle = app.client?.session(chatId: chat) else { return }
            var phases: [[String: Any]] = []
            for moving in [false, true] {
                _ = try? handle.send(request: SendRequest(text: "Show the streaming path again.", attachments: [], worktree: nil, busy: .queue))
                await pause(2)
                let sway = moving ? Sway(list) : nil
                let meter = LiveMeter()
                meter.start()
                for _ in 0..<16 {
                    await pause(0.5)
                    app.workspaceDidChange()
                }
                phases.append(meter.stop(moving ? "session-moving" : "session-rest", batches: TranscriptPerf.sums[.apply]?.count ?? 0, list: list))
                sway?.stop()
                list.scrollToBottom(animated: false)
                try? handle.interrupt()
                await pause(1.5)
            }
            save(["turns": number("-turns") ?? 0, "rows": list.current?.rowCount() ?? 0, "phases": phases], as: "session.json")
        }
    }
}
#endif
