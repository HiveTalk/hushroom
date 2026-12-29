import XCTest

/// A script-driven UI driver: fetches a JSON step list from a tiny server on
/// the host mac (the simulator shares the mac network stack, so 127.0.0.1
/// reaches it), executes the steps, and PUTs a result log back. Steps are
/// data, so iterating on a scenario never needs a rebuild — only the JSON
/// file served by the host changes.
///
/// Step shapes:
///   {"tap": [x, y]}            — normalized coordinates 0..1 of the screen
///   {"tapPts": [x, y]}         — absolute points
///   {"type": "text"}           — types into the focused element
///   {"key": "return"|"space"|"tab"}
///   {"sleep": seconds}
///   {"launch": "bundle.id"}    — terminates the current app, launches this one
///   {"terminate": true}
///   {"allow": true}            — taps Allow/OK on a system dialog if present
///   {"swipe": [x1, y1, x2, y2]} — normalized drag
///   {"note": "text"}           — recorded in the result log
final class HushroomDriver: XCTestCase {

    private let base = "http://127.0.0.1:8711"
    private var lines: [String] = []
    private var shots: [String: String] = [:]

    private func log(_ line: String) {
        lines.append(line)
        NSLog("[HushroomDriver] \(line)")
    }

    private func fetchSteps() -> [[String: Any]]? {
        guard let url = URL(string: base + "/steps.json"),
              let data = try? Data(contentsOf: url),
              let steps = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
            return nil
        }
        return steps
    }

    private func uploadResult() {
        guard let url = URL(string: base + "/result.json") else { return }
        let payload: [String: Any] = [
            "finished": true,
            "log": lines,
            "shots": shots,
        ]
        guard let body = try? JSONSerialization.data(withJSONObject: payload) else { return }
        var request = URLRequest(url: url)
        request.httpMethod = "PUT"
        request.httpBody = body
        let semaphore = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: request) { _, _, _ in semaphore.signal() }.resume()
        _ = semaphore.wait(timeout: .now() + 5)
    }

    /// Screenshot capture uploads immediately: XCUITest event-synthesis
    /// failures are Objective-C exceptions that unwind past Swift `defer`,
    /// so anything not yet uploaded when a step hard-fails is lost.
    private func captureShot(_ name: String, label: String) {
        let png = XCUIScreen.main.screenshot().pngRepresentation
        shots[name] = png.base64EncodedString()
        log("ok \(label) — \(png.count) bytes")
        uploadResult()
    }

    func testDrive() throws {
        // A driver step that fails to synthesize (a missed tap, an unfocused
        // field) must not strand the rest of the script or the result upload:
        // keep going, record the failure in the log, and always PUT back
        // whatever screenshots accumulated.
        continueAfterFailure = true
        defer { uploadResult() }
        guard let steps = fetchSteps() else {
            throw XCTSkip("no step script served by the host")
        }

        var app = XCUIApplication(bundleIdentifier: "org.hivetalk.hushroom")
        var launched = false

        for (index, step) in steps.enumerated() {
            let label = "step \(index): \(step)"
            if let pair = step["tap"] as? [CGFloat], pair.count == 2 {
                if !launched { app.launch(); launched = true }
                app.coordinate(withNormalizedOffset: CGVector(dx: pair[0], dy: pair[1])).tap()
                log("ok \(label)")
            } else if let pair = step["tapPts"] as? [CGFloat], pair.count == 2 {
                if !launched { app.launch(); launched = true }
                let origin = app.coordinate(withNormalizedOffset: .zero)
                origin.withOffset(CGVector(dx: pair[0], dy: pair[1])).tap()
                log("ok \(label)")
            } else if let text = step["type"] as? String {
                app.typeText(text)
                log("ok \(label)")
            } else if let key = step["key"] as? String {
                switch key {
                case "return": app.typeText("\n")
                case "space": app.typeText(" ")
                case "tab": app.typeText("\t")
                default: log("unknown key \(key)")
                }
                log("ok \(label)")
            } else if let seconds = step["sleep"] as? Double {
                Thread.sleep(forTimeInterval: seconds)
                log("ok \(label)")
            } else if let bundle = step["launch"] as? String {
                if launched { app.terminate() }
                app = XCUIApplication(bundleIdentifier: bundle)
                app.launch()
                launched = true
                log("ok \(label)")
            } else if step["terminate"] as? Bool == true {
                app.terminate()
                launched = false
                log("ok \(label)")
            } else if let orient = step["rotate"] as? String {
                XCUIDevice.shared.orientation = orient == "landscape" ? .landscapeLeft : .portrait
                log("ok \(label)")
            } else if step["home"] as? Bool == true {
                XCUIDevice.shared.press(.home)
                log("ok \(label)")
            } else if step["activate"] as? Bool == true {
                app.activate()
                launched = true
                log("ok \(label)")
            } else if step["allow"] as? Bool == true {
                let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
                let allow = springboard.buttons["Allow"]
                if allow.waitForExistence(timeout: 1.5) {
                    allow.tap()
                    log("ok \(label) — tapped Allow")
                } else if springboard.buttons["OK"].exists {
                    springboard.buttons["OK"].tap()
                    log("ok \(label) — tapped OK")
                } else {
                    log("ok \(label) — no dialog present")
                }
            } else if let quad = step["swipe"] as? [CGFloat], quad.count == 4 {
                if !launched { app.launch(); launched = true }
                let start = app.coordinate(withNormalizedOffset: CGVector(dx: quad[0], dy: quad[1]))
                let end = app.coordinate(withNormalizedOffset: CGVector(dx: quad[2], dy: quad[3]))
                start.press(forDuration: 0.05, thenDragTo: end)
                log("ok \(label)")
            } else if let name = step["shot"] as? String {
                captureShot(name, label: label)
            } else if let note = step["note"] as? String {
                log("note: \(note)")
            } else {
                log("skipped unrecognized \(label)")
            }
        }

    }
}
