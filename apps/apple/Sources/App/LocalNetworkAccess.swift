import Network
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// Whether the person turned Local Network access off for Couchjet. With it off every search
/// comes back empty, which reads as "no consoles" unless the app says what is really wrong.
///
/// There is no API that answers this (Apple TN3179). What Apple recommends instead: browse for
/// a Bonjour service and watch for the browser waiting on "policy denied". The browser also
/// retries by itself, so it reports the moment access is turned back on. Nothing answers to
/// the service name; only the browser's state is used. It must be listed under
/// `NSBonjourServices` in both Info.plists.
@Observable @MainActor
final class LocalNetworkAccess {
    /// Local Network is off for Couchjet in the system's privacy settings.
    private(set) var isDenied: Bool
    /// Runs when access comes back after `isDenied`.
    @ObservationIgnored var allowedAgain: (() -> Void)?

    private static let serviceType = "_couchjet._tcp"
    /// `kDNSServiceErr_PolicyDenied`.
    private nonisolated static let policyDenied: Int32 = -65570

    /// False keeps it off the network: tests and the mock engine.
    private let isLive: Bool
    @ObservationIgnored private var browser: NWBrowser?
    @ObservationIgnored private var verdict: Task<Void, Never>?

    init(isLive: Bool, initiallyDenied: Bool = false) {
        self.isLive = isLive
        isDenied = initiallyDenied
    }

    /// Starts watching; nothing new while a watch is running and access isn't denied. Denied,
    /// it asks afresh. The first call can bring up the system's Local Network question, so it
    /// waits for the first search.
    func watch() {
        if browser == nil || isDenied { restart() }
    }

    /// A fresh ask, for "Search Again".
    func restart() {
        guard isLive else { return }
        stop()
        let browser = NWBrowser(for: .bonjour(type: Self.serviceType, domain: nil), using: .tcp)
        browser.stateUpdateHandler = { [weak self, weak browser] state in
            let denied: Bool?
            switch state {
            case .ready: denied = false
            case .waiting(.dns(let code)) where code == Self.policyDenied: denied = true
            // Stopped by the system (the app went to the background): the next `watch` starts over.
            case .failed: denied = nil
            default: return
            }
            Task { @MainActor in
                guard let self, let browser, browser === self.browser else { return }
                if let denied { self.heard(denied: denied) } else { self.stop() }
            }
        }
        browser.start(queue: .main)
        self.browser = browser
    }

    /// Stops watching, once the library has a console or its empty page is gone.
    func stop() {
        browser?.cancel()
        browser = nil
        verdict?.cancel()
        // Unknown again until the next watch; a stale denial would misreport a failed Add.
        isDenied = false
    }

    private func heard(denied: Bool) {
        verdict?.cancel()
        guard denied else {
            let was = isDenied
            isDenied = false
            if was { allowedAgain?() }
            return
        }
        // The system may refuse while its question is still on screen. On iPad the question
        // takes the app out of front, so the answer is believed only once the app is back.
        verdict = Task { [weak self] in
            if !AppActivity.isActive {
                let back = NotificationCenter.default.notifications(named: AppActivity.didBecomeActive).map { _ in () }
                for await _ in back { break }
            }
            try? await Task.sleep(for: .milliseconds(600))
            if !Task.isCancelled { self?.isDenied = true }
        }
    }

    #if os(macOS)
    static let settingsTitle = String(localized: "Open System Settings")
    #else
    static let settingsTitle = String(localized: "Open Settings")
    #endif

    /// Opens the place where Local Network can be turned on: Couchjet's own page in Settings on
    /// iPad, the Local Network list in System Settings on the Mac.
    func openSettings() {
        #if os(macOS)
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork") {
            NSWorkspace.shared.open(url)
        }
        #else
        if let url = URL(string: UIApplication.openSettingsURLString) {
            UIApplication.shared.open(url)
        }
        #endif
    }
}
