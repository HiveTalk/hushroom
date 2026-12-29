import UIKit

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {

    func application(_ application: UIApplication,
                     didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?) -> Bool {
        return true
    }

    func applicationDidBecomeActive(_ application: UIApplication) {
        gpui_ios_did_become_active(nil)
    }

    func applicationWillResignActive(_ application: UIApplication) {
        gpui_ios_will_resign_active(nil)
    }

    // Cold deep links on scene-based apps still arrive here when no scene
    // exists to take them; scene(_:openURLContexts:) covers the rest.
    func application(_ application: UIApplication, open url: URL,
                     options: [UIApplication.OpenURLOptionsKey: Any] = [:]) -> Bool {
        forwardToGpui(url)
        return true
    }
}

func forwardToGpui(_ url: URL) {
    let urlString = url.absoluteString as NSString
    gpui_ios_handle_open_url(Unmanaged.passUnretained(urlString).toOpaque())
}

/// iOS 26+ traps at launch without scene lifecycle adoption; the window is
/// created here rather than in the app delegate.
final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession,
               options connectionOptions: UIScene.ConnectionOptions) {
        guard let windowScene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: windowScene)
        window.rootViewController = HushroomContainerController()
        window.makeKeyAndVisible()
        self.window = window

        if let url = connectionOptions.urlContexts.first?.url {
            forwardToGpui(url)
        }
    }

    func scene(_ scene: UIScene, openURLContexts contexts: Set<UIOpenURLContext>) {
        if let url = contexts.first?.url {
            forwardToGpui(url)
        }
    }

    func sceneDidEnterBackground(_ scene: UIScene) {
        gpui_ios_did_enter_background(nil)
    }

    func sceneWillEnterForeground(_ scene: UIScene) {
        gpui_ios_will_enter_foreground(nil)
    }
}

/// Hosts the GPUI window's view controller full-bleed. Hushroom draws its
/// own chrome and handles safe-area insets inside GPUI, so the container
/// pins to the view bounds rather than the safe area; only the keyboard
/// reshapes the surface, via the keyboard layout guide.
final class HushroomContainerController: UIViewController {
    private var gpuiWindow: UnsafeMutableRawPointer?
    private var displayLink: CADisplayLink?
    private var contentController: UIViewController?

    private var attachTimer: Timer?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0.07, green: 0.07, blue: 0.11, alpha: 1.0)

        gpui_ios_set_embedded()
        hushroom_ios_register_app()
        gpui_ios_run_demo()

        // Hushroom's boot reaches open_window through a chain of executor
        // tasks (keychain unlock, store setup), so unlike a demo that opens
        // its window inside the run callback, no window exists yet when
        // gpui_ios_run_demo returns. The dispatcher keeps pumping main-thread
        // work on later runloop turns, so the window appears shortly after;
        // poll for it rather than assuming either ordering.
        attachGpuiWindow()
        if gpuiWindow == nil {
            var attempts = 0
            attachTimer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] timer in
                guard let self else { timer.invalidate(); return }
                attempts += 1
                self.attachGpuiWindow()
                if self.gpuiWindow != nil || attempts > 200 {
                    timer.invalidate()
                    self.attachTimer = nil
                }
            }
        }
    }

    private func attachGpuiWindow() {
        guard gpuiWindow == nil,
              let window = gpui_ios_get_window(),
              let controllerPtr = gpui_ios_view_controller(window) else { return }
        gpuiWindow = window
        let controller = Unmanaged<UIViewController>.fromOpaque(controllerPtr).takeUnretainedValue()
        contentController = controller

        addChild(controller)
        controller.view.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(controller.view)
        controller.didMove(toParent: self)

        NSLayoutConstraint.activate([
            controller.view.topAnchor.constraint(equalTo: view.topAnchor),
            controller.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            controller.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            controller.view.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
        ])
        gpui_ios_layout_view(window)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        let link = CADisplayLink(target: self, selector: #selector(renderFrame))
        // Let ProMotion iPhones run above 60 Hz. This needs
        // CADisableMinimumFrameDurationOnPhone in Info.plist; the system clamps
        // the range to what the display supports.
        let maxFPS = Float(view.window?.windowScene?.screen.maximumFramesPerSecond ?? 120)
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: maxFPS, preferred: maxFPS)
        link.add(to: .main, forMode: .common)
        displayLink = link
        if let window = gpuiWindow {
            // GPUI reports after each frame whether it wants another; the link
            // pauses in between and the waker resumes it, so an idle screen
            // costs no CPU.
            gpui_ios_set_frame_waker(window, { context in
                guard let context else { return }
                let container = Unmanaged<HushroomContainerController>.fromOpaque(context).takeUnretainedValue()
                container.displayLink?.isPaused = false
            }, Unmanaged.passUnretained(self).toOpaque())
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        displayLink?.invalidate()
        displayLink = nil
        super.viewWillDisappear(animated)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        guard let window = gpuiWindow,
              let content = contentController,
              content.view.bounds.width > 0, content.view.bounds.height > 0 else { return }
        gpui_ios_layout_view(window)
    }

    @objc private func renderFrame() {
        guard let window = gpuiWindow else { return }
        if !gpui_ios_request_frame(window) {
            displayLink?.isPaused = true
        }
    }

    override var preferredStatusBarStyle: UIStatusBarStyle { .lightContent }
}
