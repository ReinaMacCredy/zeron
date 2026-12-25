import AuthenticationServices
import UIKit

/// Signs a computer's MCP server in from the phone: the page opens here, and the core hands what comes back to the computer.
@MainActor
final class McpSignInFlow: NSObject, ASWebAuthenticationPresentationContextProviding {
    private var session: ASWebAuthenticationSession?
    private weak var window: UIWindow?
    private var closed = false

    /// Throws `CancellationError` when the person closed the page or called it off.
    func run(_ server: String, on device: String, client: CoreClient, from window: UIWindow?) async throws {
        self.window = window
        session?.cancel()
        closed = false
        let started = try await client.signInMcpServer(deviceId: device, id: server, doneUrl: ProviderSignIn.doneURL)
        // The demo's pages don't exist.
        if !client.isDemo() { open(started.url) }
        defer {
            session?.cancel()
            session = nil
        }
        do {
            let end = Date().addingTimeInterval(10 * 60)
            while Date() < end {
                switch try await client.pollMcpSignIn(deviceId: device, flowId: started.flowId) {
                case .done: return
                case .cancelled: throw CancellationError()
                case let .failed(message): throw ManageFailure.Failed(message: message)
                case .waiting: break
                }
                if closed { throw CancellationError() }
                try await Task.sleep(for: .milliseconds(1500))
            }
            throw ManageFailure.Failed(message: "Sign-in timed out. Try again when you're ready.")
        } catch {
            await client.cancelMcpSignIn(deviceId: device, flowId: started.flowId)
            throw error
        }
    }

    func cancel() {
        closed = true
        session?.cancel()
    }

    private func open(_ address: String) {
        guard let url = URL(string: address) else { return closed = true }
        let page = ASWebAuthenticationSession(url: url, callback: .customScheme("zeron")) { [weak self] _, error in
            // Back at the app by itself it is done with, and the computer says how it went.
            if error != nil { self?.closed = true }
        }
        page.presentationContextProvider = self
        page.prefersEphemeralWebBrowserSession = false
        session = page
        if !page.start() { closed = true }
    }

    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor { window ?? ASPresentationAnchor() }
}
