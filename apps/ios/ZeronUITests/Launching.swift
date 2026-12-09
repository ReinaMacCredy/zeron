import XCTest

extension XCUIApplication {
    // After a reinstall iOS starts the app by itself, without arguments, for a Live Activity an earlier demo run left; a launch that lands on that instance shows the sign-in page.
    func launchFresh() {
        launch()
        guard buttons["sign-in"].exists else { return }
        terminate()
        launch()
    }
}
