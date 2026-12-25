import XCTest
@testable import Zeron

final class ComputerSurfacesTests: XCTestCase {
    func testEnablePrefixesTheDraftOnceLikeTheMac() {
        let cases: [(String, String)] = [
            ("", "/computer-use "),
            ("  \n", "/computer-use "),
            ("open Calculator", "/computer-use open Calculator"),
            ("/computer-use open Calculator", "/computer-use open Calculator"),
            ("/computer-use ", "/computer-use "),
            ("/COMPUTER-USE x", "/COMPUTER-USE x"),
            ("   /computer-use", "   /computer-use"),
            ("/computer-use\nline two", "/computer-use\nline two"),
            ("    /computer-use", "/computer-use     /computer-use"),
            ("/computer-used", "/computer-use /computer-used"),
        ]
        for (draft, expected) in cases {
            XCTAssertEqual(computerUseEnablingDraft(draft: draft), expected, draft)
        }
    }

    func testCardButtonsCarryTheCoresAccessibilityIdentifiers() {
        let consent = CardAction.consent(requestId: "r", questionId: "consent", answer: "Deny", identifier: "computer-consent-deny")
        XCTAssertEqual(CardButtonControl.identifier(consent), "computer-consent-deny", "the core names each button")
        XCTAssertEqual(CardButtonControl.identifier(.enableComputer), "computer-denied-enable")
    }

    func testAPageFillsTheWidthAndAnAppsWindowShowsWhole() {
        let area = CGRect(x: 0, y: 0, width: 328, height: 200)
        XCTAssertEqual(ControlPictureView.fit(CGSize(width: 656, height: 1000), in: area, app: false), CGRect(x: 0, y: 0, width: 328, height: 500))
        XCTAssertEqual(ControlPictureView.fit(CGSize(width: 300, height: 344), in: area, app: true), CGRect(x: 89, y: 14, width: 150, height: 172))
        XCTAssertEqual(ControlPictureView.fit(.zero, in: area, app: true), area)
    }
}
