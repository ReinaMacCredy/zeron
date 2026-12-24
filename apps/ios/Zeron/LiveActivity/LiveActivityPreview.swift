import SwiftUI
import UIKit

@Observable
final class LiveActivityPreviewModel {
    var prefs = LiveActivityPrefs.current
    /// Kept here because the list drops the view when it scrolls away.
    var look = LiveActivityPreview.Look.working
    var expanded = false
}

/// The card and the island as iOS draws them, over a stand-in Lock Screen.
struct LiveActivityPreview: View {
    enum Look: String, CaseIterable {
        case working = "Working", asking = "Needs you", done = "Done", quiet = "No news"
    }

    @Bindable var model: LiveActivityPreviewModel
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let width: CGFloat = 371
    private static let height: CGFloat = 256

    var body: some View {
        VStack(spacing: 0) {
            GeometryReader { geo in
                let scale = geo.size.width / (Self.width + 26)
                stage
                    .frame(width: geo.size.width / scale, height: Self.height)
                    .scaleEffect(scale, anchor: .topLeading)
            }
            .frame(height: Self.height * 0.876)
            .background(wall)
            .clipped()
            Picker("State", selection: $model.look) {
                ForEach(Look.allCases, id: \.self) { Text($0.rawValue) }
            }
            .pickerStyle(.segmented)
            .padding(12)
            .accessibilityIdentifier("live-activity-look")
        }
        .animation(reduceMotion ? .easeOut(duration: 0.12) : SessionMotion.height, value: model.look)
        .animation(reduceMotion ? .easeOut(duration: 0.12) : SessionMotion.height, value: model.prefs)
    }

    @ViewBuilder private var stage: some View {
        if let state = shown {
            ZStack(alignment: .top) {
                island(state)
                    .padding(.top, 12)
                    .zIndex(1)
                if !model.expanded {
                    SessionCard(state: state, hides: model.prefs.lockHide, stale: model.look == .quiet)
                        .background(state.isAsking(model.look == .quiet) ? SessionTone.askCard : SessionTone.card)
                        .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
                        .frame(width: Self.width)
                        .allowsHitTesting(false)
                        .frame(maxHeight: .infinity, alignment: .bottom)
                        .padding(.bottom, 13)
                        .transition(.opacity.combined(with: .offset(y: 14)))
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .transition(.opacity)
        } else {
            Text(why)
                .font(SessionFace.sans(15))
                .foregroundStyle(scheme == .dark ? .white : Color(UIColor(hex: 0x2B2750)))
                .opacity(0.8)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .transition(.opacity)
        }
    }

    private func island(_ state: SessionActivityAttributes.ContentState) -> some View {
        let stale = model.look == .quiet
        return Group {
            if model.expanded {
                VStack(spacing: 6) {
                    HStack {
                        SessionExpandedLeading(state: state, stale: stale)
                        Spacer()
                        SessionExpandedTrailing(state: state, stale: stale)
                    }
                    .frame(height: 26)
                    SessionExpandedBody(state: state, stale: stale)
                }
                .padding(EdgeInsets(top: 11, leading: 20, bottom: 16, trailing: 20))
                .frame(width: Self.width)
            } else {
                HStack {
                    SessionCompactLeading(state: state, stale: stale)
                    Spacer()
                    SessionCompactTrailing(state: state, stale: stale)
                }
                .padding(.horizontal, 10)
                .frame(width: 230, height: 37)
            }
        }
        .allowsHitTesting(false)
        .transition(.opacity)
        .background(.black, in: RoundedRectangle(cornerRadius: model.expanded ? 42 : 18.5, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: model.expanded ? 42 : 18.5, style: .continuous))
        .environment(\.colorScheme, .dark)
        .contentShape(Rectangle())
        .onTapGesture {
            withAnimation(reduceMotion ? .easeOut(duration: 0.12) : .timingCurve(0.3, 1.2, 0.4, 1, duration: 0.42)) { model.expanded.toggle() }
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("live-activity-island")
    }

    private var wall: some View {
        let dark = scheme == .dark
        func c(_ hex: UInt32) -> Color { Color(UIColor(hex: hex)) }
        // Fading to .clear leaves a gray line round the edge.
        func fade(_ hex: UInt32) -> [Color] { [c(hex), c(hex).opacity(0)] }
        return LinearGradient(colors: dark ? [c(0x1C1836), c(0x0D1420)] : [c(0xEFEAFD), c(0xDFE6F3)], startPoint: .top, endPoint: .bottom)
            .overlay(EllipticalGradient(colors: fade(dark ? 0x1D5F7A : 0xBFE3EE), center: UnitPoint(x: 1, y: 0.8), endRadiusFraction: 0.65))
            .overlay(EllipticalGradient(colors: fade(dark ? 0x4A3D8C : 0xC9BFF5), center: UnitPoint(x: 0.1, y: 0), endRadiusFraction: 0.8))
    }

    private var why: String {
        if !model.prefs.enabled { return "Live Activity is off" }
        return model.look == .done && model.prefs.endAfter == .now ? "Goes away when the last session ends" : "Appears when a session needs you"
    }

    private var shown: SessionActivityAttributes.ContentState? {
        guard model.prefs.enabled, model.look != .done || model.prefs.endAfter != .now else { return nil }
        let rows = Self.sample(model.look).prefix(model.prefs.which == .pinned ? 2 : 5).filter { model.prefs.which != .asking || $0.state == .asking }
        guard !rows.isEmpty else { return nil }
        func count(_ state: SessionActivityState) -> Int { rows.filter { $0.state == state }.count }
        return .init(rows: Array(rows), running: count(.working), asking: count(.asking), failed: 0, done: count(.done), asOf: Self.now - 180)
    }

    private static let now = Date().timeIntervalSince1970

    private static func sample(_ look: Look) -> [SessionActivityRow] {
        func row(_ id: String, _ agent: String, _ title: String, _ step: String, _ ago: Double, _ state: SessionActivityState = .working, took: Double? = nil, ask: SessionActivityAsk? = nil) -> SessionActivityRow {
            SessionActivityRow(id: id, title: title, project: "shop", branch: "main", state: state, since: took == nil ? now - ago : nil, step: step, agent: agent, took: took, ask: ask)
        }
        let cart = row("a", "claude-code", "Guest cart after sign-in", "Running the checkout tests", 312)
        let coupons = row("b", "codex", "Coupon rules on merge", "Reading cart/merge.ts", 95)
        let pages = row("c", "devin", "Check every page of the shop", "Opening the next page", 7262)
        switch look {
        case .working, .quiet:
            return [cart, coupons, pages, row("d", "claude-code", "Cut the release branch", "Writing the changelog", 44), row("e", "codex", "Audit the parser", "Reading the grammar", 640)]
        case .asking:
            let ask = SessionActivityAsk(requestId: "preview", questionId: "q", text: "cargo fuzz run parse", approval: true, command: true, options: [.init(label: "No", title: "Deny"), .init(label: "Yes", title: "Allow")])
            return [row("e", "codex", "Audit the parser", "", 35, .asking, ask: ask), cart, coupons, pages, row("d", "claude-code", "Cut the release branch", "", 0, .done, took: 240)]
        case .done:
            return [
                row("a", "claude-code", "Guest cart after sign-in", "", 0, .done, took: 720),
                row("b", "codex", "Coupon rules on merge", "", 0, .done, took: 180),
                row("d", "claude-code", "Cut the release branch", "", 0, .done, took: 240),
            ]
        }
    }
}
