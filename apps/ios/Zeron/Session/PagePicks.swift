import UIKit

/// The page a chat is being opened at.
@MainActor
struct PageLanding {
    var chatId: String
    var card: String
    static var next: PageLanding?
}

/// Options picked on the agent's pages in one chat (`data-zeron-pick`): the draft the next
/// message carries, the menus the pages reported, and the marks each live page shows.
@MainActor
final class PagePicks {
    var onChange: (() -> Void)?
    var closePage: ((String) -> Void)?
    private(set) var pages: [PickPage] = []
    private(set) var draft: [DraftPick] = []
    private var menus: [String: [PickMenuGroup]] = [:]
    private var views: [String: NSHashTable<HtmlPageView>] = [:]
    private var focus: String?
    private var carried = false

    /// A page view showing `card` (inline or in the sheet): its taps land here and its marks follow the draft.
    func attach(_ view: HtmlPageView, card: String) {
        let live = views[card] ?? .weakObjects()
        live.add(view)
        views[card] = live
        view.onPageMessage = { [weak self] message in self?.received(message, card: card) }
        view.picksState = script(card)
    }

    /// Picks sent to other threads from this phone, by card, until that thread's word on them arrives.
    private static var answered: [String: [DraftPick]] = [:]

    func update(pages: [PickPage]) {
        let pages = pages.map { page in
            guard page.thread != nil, let picks = Self.answered[page.card] else { return page }
            let waiting = picks.filter { p in !page.sent.contains { $0.group == p.group && $0.code == p.code } }
            Self.answered[page.card] = waiting.isEmpty ? nil : waiting
            return pageAnswered(page: page, picks: waiting)
        }
        guard pages != self.pages else { return }
        self.pages = pages
        let cards = Set(pages.map(\.card))
        draft.removeAll { !cards.contains($0.card) || page($0.card)?.closed == true }
        changed()
    }

    /// The prompt with the draft's picks and the open pages' note (zeron_proto `with_picks`, `with_open_pages`).
    func compose(_ words: String) -> String {
        carried = !draft.isEmpty
        guard !shown.isEmpty else { return words }
        return withPagePicks(words: words, pages: shown, draft: draft, menus: pageMenus)
    }

    /// After a send: the draft went with it if `compose` put it there.
    func sent() {
        guard carried else { return }
        carried = false
        draft = []
        focus = nil
        changed()
    }

    /// The other threads the draft's picks go to.
    var threads: [PickThread] {
        var out: [PickThread] = []
        for pick in draft {
            if let thread = page(pick.card)?.thread, !out.contains(where: { $0.chatId == thread.chatId }) { out.append(thread) }
        }
        return out
    }

    /// Whether the draft also picks on a page of this chat's own.
    var picksHere: Bool {
        draft.contains { page($0.card)?.thread == nil }
    }

    func answers(_ words: String) -> [PageAnswer] {
        pageAnswers(words: words, pages: pages, draft: draft, menus: pageMenus)
    }

    func answerSent(_ answer: PageAnswer) {
        let cards = Set(answer.cards)
        for card in cards { Self.answered[card, default: []] += draft.filter { $0.card == card } }
        pages = pages.map { cards.contains($0.card) ? pageAnswered(page: $0, picks: Self.answered[$0.card] ?? []) : $0 }
        draft.removeAll { cards.contains($0.card) }
        focus = nil
        changed()
    }

    func clearAway() {
        draft.removeAll { page($0.card)?.thread != nil }
        changed()
    }

    var waiting: WaitingPage? {
        waitingPage(pages: shown, draft: draft, menus: pageMenus, focus: focus)
    }

    // (Desktop `Pages.shown`: only a page loaded here since the chat opened waits or rides the open pages' note.)
    private var shown: [PickPage] {
        pages.filter { menus[$0.card] != nil }
    }

    var drafted: Int { draft.count }

    /// The tray: each group of the waiting page with its options, a tick on what is picked or sent.
    func menu() -> UIMenu? {
        guard let waiting, let page = page(waiting.card) else { return nil }
        let groups = menus[page.card] ?? []
        var items: [UIMenuElement] = []
        for (i, group) in groups.enumerated() where !group.options.isEmpty {
            let locked = page.locked.contains(group.code)
            let current = draft.first { $0.card == page.card && $0.group == group.code }?.code
                ?? page.sent.last { $0.group == group.code }?.code
            let options = group.options.map { option in
                UIAction(title: option.label, subtitle: option.desc.isEmpty ? nil : option.desc, attributes: locked ? .disabled : [], state: option.code == current ? .on : .off) { [weak self] _ in
                    self?.pick(card: page.card, title: page.title, group: group.code, code: option.code, label: option.label)
                }
            }
            let picked = group.options.first { $0.code == current }?.label ?? "Not picked"
            items.append(UIMenu(title: "\(i + 1)/\(groups.count) \(group.name)", subtitle: locked ? "Sent: \(picked)" : picked, children: options))
        }
        if items.isEmpty {
            items.append(UIAction(title: "Pick on the page", attributes: .disabled) { _ in })
        }
        var tail: [UIMenuElement] = []
        if draft.contains(where: { $0.card == page.card }) {
            tail.append(UIAction(title: "Clear picks", image: UIImage(systemName: "xmark")) { [weak self] _ in
                self?.draft.removeAll { $0.card == page.card }
                self?.changed()
            })
        }
        tail.append(UIAction(title: "Skip this page", image: UIImage(systemName: "forward"), attributes: .destructive) { [weak self] _ in
            self?.draft.removeAll { $0.card == page.card }
            self?.changed()
            self?.closePage?(page.title)
        })
        return UIMenu(title: page.title, options: .displayInline, children: [UIMenu(options: .displayInline, children: items), UIMenu(options: .displayInline, children: tail)])
    }

    private var pageMenus: [PageMenu] {
        menus.map { PageMenu(card: $0.key, groups: $0.value) }
    }

    private func page(_ card: String) -> PickPage? {
        pages.first { $0.card == card }
    }

    private func received(_ message: PageMessage, card: String) {
        switch message {
        case let .ready(menu):
            if !menu.isEmpty, menus[card] != menu {
                menus[card] = menu
                changed()
            }
        case let .pick(group, code, label, menu):
            if !menu.isEmpty { menus[card] = menu }
            guard let page = page(card) else { return }
            pick(card: card, title: page.title, group: group, code: code, label: label)
        }
    }

    private func pick(card: String, title: String, group: String, code: String, label: String) {
        guard let page = page(card) else { return }
        let next = placePick(draft: draft, page: page, pick: DraftPick(card: card, title: title, group: group, code: code, label: label))
        guard next != draft else { return }
        UISelectionFeedbackGenerator().selectionChanged()
        draft = next
        focus = card
        changed()
    }

    private func script(_ card: String) -> String? {
        page(card).map { pagePicksScript(page: $0, draft: draft, menu: menus[card] ?? []) }
    }

    private func changed() {
        for (card, live) in views {
            let state = script(card)
            for view in live.allObjects { view.picksState = state }
        }
        onChange?()
    }
}
