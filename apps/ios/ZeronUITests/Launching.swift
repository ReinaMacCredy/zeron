import XCTest

extension XCUIApplication {
    // After a reinstall iOS starts the app by itself, without arguments, for a Live Activity an earlier demo run left; a launch that lands on that instance shows the sign-in page.
    func launchFresh() {
        // The What's New card lies over the last rows of the sidebar on a simulator that last ran an older version.
        launchArguments += ["-whatsNewLastSeen", "99.0"]
        launch()
        guard buttons["sign-in"].exists else { return }
        terminate()
        launch()
    }
}
