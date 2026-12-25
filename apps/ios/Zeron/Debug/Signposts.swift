import QuartzCore
import os

enum Signposts {
    static let transcript = OSSignposter(subsystem: "sh.zeron.ios", category: "transcript")
}

enum TranscriptPerf {
    nonisolated(unsafe) static var maxLayoutMs = 0.0
    nonisolated(unsafe) static var maxApplyMs = 0.0
    nonisolated(unsafe) static var maxSyncBuildMs = 0.0
    nonisolated(unsafe) static var syncBuilds = 0
    nonisolated(unsafe) static var asyncBuilds = 0
    nonisolated(unsafe) static var viewsCreated = 0

    static func reset() {
        maxLayoutMs = 0; maxApplyMs = 0; maxSyncBuildMs = 0
        syncBuilds = 0; asyncBuilds = 0; viewsCreated = 0
        #if DEBUG
        sums.removeAll(keepingCapacity: true)
        #endif
    }

    static var json: String {
        String(format: "{\"maxLayoutMs\":%.2f,\"maxApplyMs\":%.2f,\"maxSyncBuildMs\":%.2f,\"syncBuilds\":%d,\"asyncBuilds\":%d,\"viewsCreated\":%d}",
               maxLayoutMs, maxApplyMs, maxSyncBuildMs, syncBuilds, asyncBuilds, viewsCreated)
    }

    /// What the main thread spends on a running chat, added up by a debug build.
    enum Part: String {
        case refresh, composer, pickPages, roster, workspace, apply, layout, rowsIn, configure, widgets, draw
    }

    #if DEBUG
    nonisolated(unsafe) private(set) static var sums: [Part: (count: Int, ms: Double, amount: Double)] = [:]
    #endif

    @inline(__always) static func time<T>(_ part: Part, amount: @autoclosure () -> Double = 0, _ work: () throws -> T) rethrows -> T {
        #if DEBUG
        guard Thread.isMainThread else { return try work() }
        let t0 = CACurrentMediaTime()
        defer {
            var sum = sums[part] ?? (0, 0, 0)
            sum.count += 1
            sum.ms += (CACurrentMediaTime() - t0) * 1000
            sum.amount += amount()
            sums[part] = sum
        }
        #endif
        return try work()
    }
}
