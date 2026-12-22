import UIKit

final class ShellOutputViewController: UIViewController {
    private let handle: SessionHandle
    private let shell: ShellRow
    private let onStop: () -> Void
    private let text = UITextView()
    private var timer: Timer?

    init(handle: SessionHandle, shell: ShellRow, onStop: @escaping () -> Void) {
        self.handle = handle
        self.shell = shell
        self.onStop = onStop
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        title = shell.label
        view.backgroundColor = .systemGroupedBackground
        if shell.canStop {
            let stop = UIBarButtonItem(title: "Stop", primaryAction: UIAction { [weak self] _ in
                self?.onStop()
                self?.navigationController?.popViewController(animated: true)
            })
            stop.accessibilityIdentifier = "shell-stop"
            navigationItem.rightBarButtonItem = stop
        }
        text.isEditable = false
        text.font = Fonts.ui(.mono, 12)
        text.textColor = Palette.text
        text.backgroundColor = .secondarySystemGroupedBackground
        text.layer.cornerRadius = 12
        text.textContainerInset = UIEdgeInsets(top: 12, left: 10, bottom: 12, right: 10)
        text.accessibilityIdentifier = "shell-output"
        text.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(text)
        NSLayoutConstraint.activate([
            text.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 12),
            text.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -12),
            text.leadingAnchor.constraint(equalTo: view.layoutMarginsGuide.leadingAnchor),
            text.trailingAnchor.constraint(equalTo: view.layoutMarginsGuide.trailingAnchor),
        ])
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        handle.watchShellOutput(taskId: shell.taskId)
        reload()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.reload() }
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        timer?.invalidate()
        timer = nil
        handle.watchShellOutput(taskId: nil)
    }

    private func reload() {
        let lines = handle.shellOutput(taskId: shell.taskId).joined(separator: "\n")
        guard text.text != lines else { return }
        text.text = lines
        text.scrollRangeToVisible(NSRange(location: (lines as NSString).length, length: 0))
    }
}

enum BackgroundRuns {
    static func stop(_ handle: SessionHandle, taskId: String, delegated: Bool, present: @escaping (UIViewController) -> Void, then reload: @escaping () -> Void) {
        Task { @MainActor in
            do {
                try await handle.stopBackgroundRun(taskId: taskId, delegated: delegated)
                reload()
            } catch {
                let alert = UIAlertController(title: nil, message: "\(error)", preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "OK", style: .default))
                present(alert)
            }
        }
    }
}

func nowMs() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
