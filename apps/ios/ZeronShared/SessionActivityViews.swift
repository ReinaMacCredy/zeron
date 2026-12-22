import AppIntents
import SwiftUI
import UIKit

enum SessionTone {
    static let accent = dynamic(0x5B43E8, 0x8B7CF6)
    static let ask = dynamic(0xC2478F, 0xF08BC2)
    static let success = dynamic(0x15803D, 0x34D399)
    static let danger = dynamic(0xDC2626, 0xF87171)

    static let text = dynamic(0x1D1D22, 0xFFFFFF)
    static let secondary = dynamic(0x282834, 0xEBEBF5, 0.66, 0.62)
    static let tertiary = dynamic(0x282834, 0xEBEBF5, 0.36, 0.34)
    static let fill = dynamic(0x28283C, 0xFFFFFF, 0.09, 0.12)
    static let main = dynamic(0x27272C, 0xFFFFFF)
    static let onMain = dynamic(0xFFFFFF, 0x111111)
    static let card = dynamic(0xFAFAFD, 0x242428, 0.86, 0.86)
    static let askCard = dynamic(0xFDEEF6, 0x301B26, 0.94, 0.93)

    static func of(_ state: SessionActivityState) -> Color {
        switch state {
        case .working: accent
        case .asking: ask
        case .done: success
        case .failed: danger
        }
    }

    fileprivate static func dynamic(_ light: UInt32, _ dark: UInt32, _ lightAlpha: CGFloat = 1, _ darkAlpha: CGFloat = 1) -> Color {
        Color(UIColor { $0.userInterfaceStyle == .dark ? UIColor(hex: dark, alpha: darkAlpha) : UIColor(hex: light, alpha: lightAlpha) })
    }
}

enum SessionFace {
    static func semibold(_ size: CGFloat) -> Font { .custom("Geist-SemiBold", size: size) }
    static func sans(_ size: CGFloat) -> Font { .custom("Geist-Medium", size: size) }
    static func mono(_ size: CGFloat) -> Font { .custom("GeistMono-Medium", size: size) }
}

/// What sits behind a mark, so its badge and its neighbours can cut into it.
enum SessionSurface {
    case card, askCard, island

    var cut: Color {
        switch self {
        case .card: SessionTone.dynamic(0xF7F7FA, 0x242428)
        case .askCard: SessionTone.dynamic(0xFDEEF6, 0x301B26)
        case .island: .black
        }
    }
}

struct SessionMark: View {
    let agent: String?
    let old: Bool

    var body: some View {
        let mark = agent.flatMap(BrandMark.forHarness)
        if let mark {
            BrandMarkShape(mark: mark)
                .fill(tint, style: FillStyle(eoFill: mark.evenOddFill))
        } else {
            SessionDots(color: tint)
        }
    }

    private var tint: Color {
        if old { return SessionTone.tertiary }
        return agent.flatMap(BrandMark.brandTint).map { Color($0) } ?? SessionTone.text
    }
}

struct SessionDots: View {
    var color = SessionTone.accent

    var body: some View {
        Canvas { context, size in
            let unit = min(size.width / 9, size.height / 14)
            let origin = CGPoint(x: (size.width - 8.6 * unit) / 2, y: (size.height - 14 * unit) / 2)
            for (i, opacity) in [1, 0.85, 0.4, 0.65, 0.4, 0.4].enumerated() {
                let x = origin.x + CGFloat(i % 2) * 5 * unit, y = origin.y + (0.2 + CGFloat(i / 2) * 5) * unit
                context.fill(Path(ellipseIn: CGRect(x: x, y: y, width: 3.6 * unit, height: 3.6 * unit)), with: .color(color.opacity(opacity)))
            }
        }
    }
}

struct SessionCheckShape: Shape {
    func path(in rect: CGRect) -> Path {
        let u = rect.width / 16
        return Path { p in
            p.move(to: CGPoint(x: 3.2 * u, y: 8.6 * u))
            p.addLine(to: CGPoint(x: 6.4 * u, y: 11.8 * u))
            p.addLine(to: CGPoint(x: 12.8 * u, y: 4.4 * u))
        }
    }
}

struct SessionCrossShape: Shape {
    func path(in rect: CGRect) -> Path {
        let u = rect.width / 16
        return Path { p in
            p.move(to: CGPoint(x: 4 * u, y: 4 * u))
            p.addLine(to: CGPoint(x: 12 * u, y: 12 * u))
            p.move(to: CGPoint(x: 12 * u, y: 4 * u))
            p.addLine(to: CGPoint(x: 4 * u, y: 12 * u))
        }
    }
}

struct SessionStateGlyph: View {
    let state: SessionActivityState
    let size: CGFloat

    var body: some View {
        let stroke = StrokeStyle(lineWidth: size * 0.15, lineCap: .round, lineJoin: .round)
        switch state {
        case .working: SessionDots().frame(width: size, height: size)
        case .asking: Circle().fill(SessionTone.ask).frame(width: 8, height: 8)
        case .done: SessionCheckShape().stroke(SessionTone.success, style: stroke).frame(width: size, height: size)
        case .failed: SessionCrossShape().stroke(SessionTone.danger, style: stroke).frame(width: size, height: size)
        }
    }
}

struct SessionTile: View {
    let row: SessionActivityRow
    let size: CGFloat
    let old: Bool
    let surface: SessionSurface

    var body: some View {
        SessionMark(agent: row.agent, old: old)
            .frame(width: size * 0.54, height: size * 0.54)
            .frame(width: size, height: size)
            .background(SessionTone.fill, in: RoundedRectangle(cornerRadius: size * 0.3, style: .continuous))
            .overlay(alignment: .bottomTrailing) {
                Group {
                    if old {
                        Circle().strokeBorder(SessionTone.tertiary, lineWidth: 1.6).frame(width: 8, height: 8)
                    } else {
                        SessionStateGlyph(state: row.state, size: 11)
                    }
                }
                .frame(width: 18, height: 18)
                .background(surface.cut, in: Circle())
                .offset(x: 5, y: 5)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(old ? "No news" : row.state.word)
    }
}

struct SessionFan: View {
    let rows: [SessionActivityRow]
    let size: CGFloat
    let old: Bool
    let surface: SessionSurface
    var limit = 4

    var body: some View {
        HStack(spacing: -4) {
            // By place: an update that replaces a row by id fades its mark out and in again.
            ForEach(Array(rows.prefix(limit).enumerated()), id: \.offset) { _, row in
                SessionMark(agent: row.agent, old: old)
                    .frame(width: size * 0.66, height: size * 0.66)
                    .frame(width: size, height: size)
                    .background(surface == .island ? Color(UIColor(hex: 0x26262A)) : surface.cut, in: Circle())
                    .background(surface.cut, in: Circle().inset(by: -1.5))
                    .transition(.identity)
            }
        }
        .fixedSize()
        .accessibilityHidden(true)
    }
}

struct SessionClock: View {
    let since: Double

    var body: some View {
        Self.text(since)
    }

    static func text(_ since: Double) -> Text {
        let start = Date(timeIntervalSince1970: since)
        return Text(timerInterval: start...start.addingTimeInterval(86_400), countsDown: false)
    }

    /// As wide as the clock gets before the card is drawn again or goes gray.
    static func room(_ since: Double) -> String {
        switch Date().timeIntervalSince1970 - since + 150 {
        case ..<600: "0:00"
        case ..<3600: "00:00"
        default: "0:00:00"
        }
    }
}

struct SessionPill<Action: AppIntent>: View {
    let title: String
    let busy: Bool
    let action: Action

    var body: some View {
        Button(intent: action) {
            Text(title)
                .font(SessionFace.semibold(14))
                .foregroundStyle(SessionTone.text)
                .lineLimit(1)
                .padding(.horizontal, 14)
                .frame(height: 32)
                .background(SessionTone.fill, in: Capsule())
                .opacity(busy ? 0.55 : 1)
                .contentTransition(.opacity)
        }
        .buttonStyle(.plain)
        .disabled(busy)
        .fixedSize()
    }
}

private struct SessionWideFace: View {
    let title: String
    let main: Bool
    let height: CGFloat

    var body: some View {
        Text(title)
            .font(SessionFace.semibold(14.5))
            .foregroundStyle(main ? SessionTone.onMain : SessionTone.text)
            .lineLimit(1)
            .minimumScaleFactor(0.8)
            .padding(.horizontal, 10)
            .frame(maxWidth: .infinity)
            .frame(height: height)
            .background(main ? SessionTone.main : SessionTone.fill, in: Capsule())
    }
}

struct SessionAskText: View {
    let ask: SessionActivityAsk

    var body: some View {
        Text(ask.shown)
            // A size that follows Dynamic Type is rounded up, and the app measures these words before it offers an answer.
            .font(.custom(ask.command ? "GeistMono-Medium" : "Geist-Medium", fixedSize: ask.command ? 12.5 : 13.5))
            .foregroundStyle(SessionTone.secondary)
            .lineLimit(2)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct SessionAskButtons: View {
    let row: SessionActivityRow
    let hides: Bool
    let busy: Bool
    let height: CGFloat

    var body: some View {
        if !hides, let ask = row.ask, let requestId = ask.requestId, !ask.options.isEmpty {
            HStack(spacing: 8) {
                ForEach(ask.options, id: \.label) { option in
                    Button(intent: AnswerSessionIntent(chatId: row.id, requestId: requestId, questionId: ask.questionId, label: option.label)) {
                        SessionWideFace(title: option.title, main: ask.approval && option == ask.options.last, height: height)
                    }
                    .buttonStyle(.plain)
                }
            }
            .opacity(busy ? 0.5 : 1)
            .disabled(busy)
        } else {
            Link(destination: SessionLink.url(row.id)) {
                SessionWideFace(title: "Open to answer", main: true, height: height)
            }
        }
    }
}

/// The Lock Screen card: the one session that matters most, the rest folded into a line.
struct SessionCard: View {
    let state: SessionActivityAttributes.ContentState
    let hides: Bool
    let stale: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let old = state.isOld(stale)
        let asks = state.isAsking(stale)
        ZStack(alignment: .top) {
            if let row = state.lead {
                content(row, asks: asks, old: old)
                    .id(state.look(old))
                    .transition(SessionMotion.swap(reduceMotion))
            }
        }
    }

    private func content(_ row: SessionActivityRow, asks: Bool, old: Bool) -> some View {
        Group {
            if asks {
                ask(row)
            } else {
                calm(row, old: old)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .dynamicTypeSize(...(asks ? DynamicTypeSize.large : .xxLarge))
    }

    private func ask(_ row: SessionActivityRow) -> some View {
        VStack(alignment: .leading, spacing: 11) {
            HStack(spacing: 13) {
                SessionTile(row: row, size: 40, old: false, surface: .askCard)
                heading(row, old: false)
                if !state.others.isEmpty {
                    SessionFan(rows: state.others, size: 22, old: false, surface: .askCard, limit: 3)
                }
            }
            if !hides, let ask = row.ask {
                SessionAskText(ask: ask)
            }
            SessionAskButtons(row: row, hides: hides, busy: state.busy == "answer", height: 34)
        }
    }

    private func calm(_ row: SessionActivityRow, old: Bool) -> some View {
        VStack(alignment: .leading, spacing: 13) {
            HStack(spacing: 13) {
                SessionTile(row: row, size: 40, old: old, surface: .card)
                heading(row, old: old)
                SessionLeadButton(state: state, row: row, old: old)
            }
            SessionOthersLine(state: state, size: 22, old: old, surface: .card)
        }
    }

    private func heading(_ row: SessionActivityRow, old: Bool) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(hides ? row.place : row.title)
                .font(SessionFace.semibold(16))
                .foregroundStyle(SessionTone.text)
            line(row, old: old)
                .font(SessionFace.sans(13.5))
                .foregroundStyle(SessionTone.secondary)
                .contentTransition(.identity)
        }
        .lineLimit(1)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func line(_ row: SessionActivityRow, old: Bool) -> Text {
        if old {
            return Text(state.noNews)
        }
        switch row.state {
        case .working:
            let step = hides ? nil : row.step
            guard let since = row.since else { return Text(step ?? row.state.word) }
            return Text("\(SessionClock.text(since).font(SessionFace.mono(13))) · \(step ?? row.state.word)")
        case .asking:
            let word = Text(row.state.word).foregroundStyle(SessionTone.ask)
            guard let since = row.since else { return word }
            return Text("\(word) · \(SessionClock.text(since).font(SessionFace.mono(13)))")
        case .done:
            let word = Text(row.state.word).foregroundStyle(SessionTone.success)
            return row.tookLabel.map { Text("\(word) in \($0)") } ?? word
        case .failed:
            let word = Text(row.state.word).foregroundStyle(SessionTone.danger)
            return row.tookLabel.map { Text("\(word) after \($0)") } ?? word
        }
    }
}

struct SessionLeadButton: View {
    let state: SessionActivityAttributes.ContentState
    let row: SessionActivityRow
    let old: Bool

    var body: some View {
        if old {
            SessionPill(title: state.busy == "check" ? "Checking" : "Check", busy: state.busy == "check", action: CheckSessionsIntent())
        } else if row.state == .working {
            SessionPill(title: state.busy == "stop" ? "Stopping" : "Stop", busy: state.busy == "stop", action: StopSessionIntent(chatId: row.id))
        }
    }
}

struct SessionOthersLine: View {
    let state: SessionActivityAttributes.ContentState
    let size: CGFloat
    let old: Bool
    let surface: SessionSurface

    var body: some View {
        if !state.others.isEmpty {
            HStack(spacing: 8) {
                SessionFan(rows: state.others, size: size, old: old, surface: surface)
                Text(old ? "\(state.othersCount) more" : state.othersSummary)
                    .font(SessionFace.sans(13.5))
                    .foregroundStyle(SessionTone.secondary)
                    .lineLimit(1)
            }
        }
    }
}

struct SessionCompactLeading: View {
    let state: SessionActivityAttributes.ContentState
    let stale: Bool

    var body: some View {
        SessionMark(agent: state.lead?.agent, old: state.isOld(stale))
            .frame(width: 19, height: 19)
            .accessibilityLabel(state.lead?.title ?? "Zeron")
    }
}

struct SessionCompactTrailing: View {
    let state: SessionActivityAttributes.ContentState
    let stale: Bool

    var body: some View {
        if state.isOld(stale) {
            Text(state.asOfTime ?? "–")
                .font(SessionFace.sans(12.5))
                .foregroundStyle(SessionTone.tertiary)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .frame(maxWidth: 52, alignment: .trailing)
        } else if let row = state.lead {
            switch row.state {
            case .working:
                if let since = row.since {
                    SessionClock(since: since)
                        .font(SessionFace.mono(13))
                        .multilineTextAlignment(.trailing)
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                        .frame(width: Date().timeIntervalSince1970 - since < 3000 ? 40 : 52, alignment: .trailing)
                } else {
                    SessionStateGlyph(state: .working, size: 15)
                }
            case .asking:
                Text("Asks")
                    .font(SessionFace.semibold(13))
                    .foregroundStyle(SessionTone.ask)
            case .done, .failed:
                SessionStateGlyph(state: row.state, size: 16)
                    .accessibilityLabel(row.state.word)
            }
        }
    }
}

struct SessionMinimal: View {
    let state: SessionActivityAttributes.ContentState
    let stale: Bool

    var body: some View {
        let old = state.isOld(stale)
        SessionMark(agent: state.lead?.agent, old: old)
            .frame(width: 19, height: 19)
            .overlay(alignment: .bottomTrailing) {
                if state.lead?.state == .asking, !old {
                    Circle().fill(SessionTone.ask).frame(width: 8, height: 8)
                        .frame(width: 12, height: 12)
                        .background(.black, in: Circle())
                        .offset(x: 6, y: 4)
                }
            }
            .accessibilityLabel(old ? "No news" : state.lead?.state.word ?? "Zeron")
    }
}

struct SessionExpandedLeading: View {
    let state: SessionActivityAttributes.ContentState
    let stale: Bool

    var body: some View {
        if let row = state.lead {
            SessionMark(agent: row.agent, old: state.isOld(stale))
                .frame(width: 20, height: 20)
                .accessibilityHidden(true)
        }
    }
}

struct SessionExpandedTrailing: View {
    let state: SessionActivityAttributes.ContentState
    let stale: Bool

    var body: some View {
        if state.isOld(stale) {
            Text(state.asOfTime ?? "No news")
                .font(SessionFace.sans(13.5))
                .foregroundStyle(SessionTone.secondary)
        } else if let row = state.lead {
            if row.state == .working, let since = row.since {
                SessionClock(since: since)
                    .font(SessionFace.mono(14))
                    .multilineTextAlignment(.trailing)
                    .frame(width: 76, alignment: .trailing)
            } else if row.state == .asking, let since = row.since {
                HStack(spacing: 6) {
                    Circle().fill(SessionTone.ask).frame(width: 7, height: 7)
                    // A running clock takes all the width it is offered, so a still one of its length holds the place.
                    Text(SessionClock.room(since))
                        .hidden()
                        .overlay(alignment: .trailing) {
                            SessionClock(since: since).multilineTextAlignment(.trailing).lineLimit(1).minimumScaleFactor(0.7)
                        }
                        .font(SessionFace.mono(13))
                        .foregroundStyle(SessionTone.ask)
                }
                .fixedSize()
                .accessibilityElement(children: .combine)
                .accessibilityLabel(row.state.word)
            } else {
                Text(row.state.word)
                    .font(SessionFace.sans(13.5))
                    .foregroundStyle(SessionTone.of(row.state))
            }
        }
    }
}

struct SessionExpandedBody: View {
    let state: SessionActivityAttributes.ContentState
    let stale: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let old = state.isOld(stale)
        if let row = state.lead {
            Group {
                if row.state == .asking, !old {
                    // The island stops at 160 pt and cuts the corners of what stands lower.
                    VStack(alignment: .leading, spacing: 9) {
                        VStack(alignment: .leading, spacing: 2) {
                            title(row, 16)
                            if let ask = row.ask {
                                SessionAskText(ask: ask)
                            }
                        }
                        SessionAskButtons(row: row, hides: false, busy: state.busy == "answer", height: 32)
                    }
                } else {
                    VStack(alignment: .leading, spacing: 9) {
                        HStack(spacing: 10) {
                            VStack(alignment: .leading, spacing: 1) {
                                title(row, 16)
                                Text(line(row, old: old))
                                    .font(SessionFace.sans(13.5))
                                    .foregroundStyle(SessionTone.secondary)
                                    .lineLimit(1)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            SessionLeadButton(state: state, row: row, old: old)
                        }
                        SessionOthersLine(state: state, size: 20, old: old, surface: .island)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .id(state.look(old))
            .transition(SessionMotion.swap(reduceMotion))
            .dynamicTypeSize(...DynamicTypeSize.large)
        }
    }

    private func title(_ row: SessionActivityRow, _ size: CGFloat) -> some View {
        Text(row.title)
            .font(SessionFace.semibold(size))
            .foregroundStyle(SessionTone.text)
            .lineLimit(1)
    }

    private func line(_ row: SessionActivityRow, old: Bool) -> String {
        if old { return state.noNews }
        switch row.state {
        case .working: return row.step ?? row.place
        case .done: return row.tookLabel.map { "in \($0)" } ?? row.place
        case .failed: return row.tookLabel.map { "after \($0)" } ?? row.place
        case .asking: return row.place
        }
    }
}

enum SessionMotion {
    static let height = Animation.timingCurve(0.22, 1, 0.3, 1, duration: 0.36)

    static func fade(_ reduced: Bool) -> Animation { .easeOut(duration: reduced ? 0.12 : 0.24) }

    static func swap(_ reduced: Bool) -> AnyTransition {
        (reduced ? .opacity : AnyTransition(.blurReplace)).animation(fade(reduced))
    }
}

extension SessionActivityAttributes.ContentState {
    func isOld(_ stale: Bool) -> Bool {
        guard rows.contains(where: { $0.state == .working || $0.state == .asking }) else { return false }
        return stale || quiet == true || busy == "check"
    }

    var noNews: String { asOfTime.map { "No news since \($0)" } ?? "No news" }

    func isAsking(_ stale: Bool) -> Bool { lead?.state == .asking && !isOld(stale) }

    /// Changes only when the card turns into another card, so a new step or count does not replay the crossfade.
    func look(_ old: Bool) -> String {
        [lead?.id, lead?.state.rawValue, lead?.ask?.requestId, old ? "old" : nil].compactMap { $0 }.joined(separator: "/")
    }
}

extension SessionActivityState {
    var word: String {
        switch self {
        case .working: "Working"
        case .asking: "Needs you"
        case .done: "Done"
        case .failed: "Failed"
        }
    }
}
