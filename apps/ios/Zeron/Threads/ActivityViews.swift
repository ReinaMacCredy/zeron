import UIKit

final class SleepPickerViewController: UIViewController {
    private let chatTitle: String?
    private let onSleep: (Date) -> Void
    private let picker = UIDatePicker()
    private let summary = UILabel()

    init(title chatTitle: String?, onSleep: @escaping (Date) -> Void) {
        self.chatTitle = chatTitle
        self.onSleep = onSleep
        super.init(nibName: nil, bundle: nil)
        title = "Sleep Until"
        modalPresentationStyle = .formSheet
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .cancel, primaryAction: UIAction { [weak self] _ in
            self?.dismiss(animated: true)
        })
        let sleep = UIBarButtonItem(title: "Sleep", primaryAction: UIAction { [weak self] _ in
            guard let self else { return }
            let until = max(self.picker.date, Date().addingTimeInterval(60))
            self.dismiss(animated: true)
            self.onSleep(until)
        })
        sleep.style = .done
        sleep.accessibilityIdentifier = "sleep-confirm"
        navigationItem.rightBarButtonItem = sleep

        let now = Date()
        picker.datePickerMode = .dateAndTime
        picker.preferredDatePickerStyle = .inline
        picker.minimumDate = now.addingTimeInterval(60)
        picker.date = ActivityList.customStart(now: now)
        picker.minuteInterval = 5
        picker.accessibilityIdentifier = "sleep-picker"
        picker.addAction(UIAction { [weak self] _ in self?.updateSummary() }, for: .valueChanged)

        summary.font = .preferredFont(forTextStyle: .footnote)
        summary.textColor = .secondaryLabel
        summary.numberOfLines = 0
        summary.adjustsFontForContentSizeCategory = true

        let card = UIView()
        card.backgroundColor = .secondarySystemGroupedBackground
        card.layer.cornerRadius = 26
        card.layer.cornerCurve = .continuous
        picker.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(picker)
        let stack = UIStackView(arrangedSubviews: [card, summary])
        stack.axis = .vertical
        stack.spacing = 12
        stack.translatesAutoresizingMaskIntoConstraints = false
        let scroll = UIScrollView()
        scroll.alwaysBounceVertical = true
        scroll.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(stack)
        view.addSubview(scroll)
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: view.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 16),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -24),
            stack.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 16),
            stack.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -16),
            picker.topAnchor.constraint(equalTo: card.topAnchor, constant: 8),
            picker.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -8),
            picker.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 8),
            picker.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -8),
        ])
        updateSummary()
        if let sheet = sheetPresentationController ?? navigationController?.sheetPresentationController {
            sheet.detents = [.large()]
            sheet.prefersGrabberVisible = true
        }
    }

    private func updateSummary() {
        let when = picker.date.formatted(.dateTime.weekday(.wide).month(.abbreviated).day().hour().minute())
        let name = chatTitle.map { "“\($0)”" } ?? "This chat"
        summary.text = "\(name) moves to Asleep until \(when), on every device. It wakes early if it asks you something, needs an approval or fails."
    }
}

final class ActivitySettingsViewController: SettingsListViewController {
    private let app: AppModel
    private var token: AnyObject?

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Activity"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        reload()
        token = app.observe { [weak self] in self?.reload() }
    }

    private func reload() {
        let off = !app.activityOn
        let choices = ActivityList.archiveAfterChoices
        show([
            SettingsSection(
                id: "view",
                footer: "One list of the chats that need you, the latest at the top. Working, asleep and archived chats fold away at its end. Also in the Sessions “…” menu.",
                rows: [SettingsRow(id: "activity-view", title: "Activity Sidebar", accessory: .toggle(!off))]
            ),
            SettingsSection(
                id: "activity", header: "Activity",
                footer: "A chat moves into Working while its agent runs, or waits on work that will wake it, and comes back to the top when it’s done or needs you.\n\nSwipe a chat, or touch and hold it, and choose Sleep to put it in Asleep until a time you pick, on every device. It wakes early if it asks you something, needs an approval or fails, and comes back to the top.",
                rows: [
                    SettingsRow(id: "activity-working", title: "Fold Working Chats into Working", accessory: .toggle(app.activityWorkingShelf), disabled: off),
                    SettingsRow(id: "activity-sleep", title: "Sleep", value: "Swipe or touch and hold a chat", accessory: .none, disabled: off),
                ]
            ),
            SettingsSection(
                id: "archiving", header: "Archiving",
                footer: "Chats with nothing new for this long move to Archived. Pinned, working and asleep chats stay, as do chats waiting on you.",
                rows: [SettingsRow(id: "activity-archive-after", title: "Archive Idle Chats", accessory: .menu(choices.map { .init(ActivityList.archiveAfterLabel($0)) }, choices.firstIndex(of: app.activityArchiveAfter) ?? 0), disabled: off)]
            ),
        ])
    }

    override func toggled(_ id: String, _ on: Bool) {
        if id == "activity-view" { app.activityOn = on } else { app.activityWorkingShelf = on }
    }

    override func picked(_ id: String, _ index: Int) { app.activityArchiveAfter = ActivityList.archiveAfterChoices[index] }
}
