#if os(iOS)
import SwiftUI

/// Updates on iPad. iPadOS installs apps only from the App Store or TestFlight, so a Couchjet
/// installed any other way can't update itself: it reads the project's update feed
/// (updates.json, `CouchjetUpdateFeed` in Info.plist, set by the release workflow) and says when
/// a newer version is out, with a link to its release page. A build of your own has no feed and
/// never checks.
@MainActor
@Observable
final class UpdateNotice {
    struct Release: Identifiable {
        let version: String
        let build: Int
        let page: URL
        var id: Int { build }
    }

    /// A newer version to tell the person about; set to nil when they answer.
    var prompt: Release?
    /// The newest version the feed listed on the last check, if newer than this one.
    private(set) var newer: Release?
    private(set) var isChecking = false
    private(set) var failed = false

    private static let every: TimeInterval = 6 * 60 * 60

    private let feed: URL?
    private let installed: Int
    private let defaults: UserDefaults

    init(bundle: Bundle = .main, defaults: UserDefaults = .standard) {
        let address = bundle.object(forInfoDictionaryKey: "CouchjetUpdateFeed") as? String ?? ""
        feed = address.hasPrefix("https://") ? URL(string: address) : nil
        installed = Int(bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "") ?? 0
        self.defaults = defaults
    }

    var isAvailable: Bool { feed != nil }

    /// On launch and on return to the app: at most every 6 hours, if the person wants to know.
    func checkIfDue() async {
        guard isAvailable, defaults.object(forKey: SettingKey.updateChecks) as? Bool ?? true else { return }
        let last = defaults.double(forKey: SettingKey.updateChecked)
        guard Date.now.timeIntervalSince1970 - last >= Self.every else { return }
        await check(manual: false)
    }

    /// "Check Now" in Settings, and the scheduled check.
    func check(manual: Bool) async {
        guard let feed, !isChecking else { return }
        isChecking = true
        defer { isChecking = false }
        do {
            var request = URLRequest(url: feed, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 15)
            request.setValue("Couchjet", forHTTPHeaderField: "User-Agent")
            let (data, response) = try await URLSession.shared.data(for: request)
            guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
            failed = false
            defaults.set(Date.now.timeIntervalSince1970, forKey: SettingKey.updateChecked)
            newer = Self.parse(data).flatMap { $0.build > installed ? $0 : nil }
            guard let newer else { return }
            if manual || defaults.integer(forKey: SettingKey.updateSkipped) < newer.build { prompt = newer }
        } catch {
            failed = manual
        }
    }

    /// Not now: asked again only for a newer version (Settings still shows this one).
    func skip(_ release: Release) {
        defaults.set(release.build, forKey: SettingKey.updateSkipped)
        prompt = nil
    }

    /// The feed's iPad entry: `{"version": "1.2.3", "ipad": {"build": 1002003, "page": "https://…"}}`.
    /// Only HTTPS pages are opened.
    nonisolated static func parse(_ data: Data) -> Release? {
        guard let feed = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let version = feed["version"] as? String,
              let ipad = feed["ipad"] as? [String: Any],
              let build = ipad["build"] as? Int,
              let address = ipad["page"] as? String, address.hasPrefix("https://"),
              let page = URL(string: address) else { return nil }
        return Release(version: version, build: build, page: page)
    }
}

/// The "new version" alert over the library, and the check behind it. [idle]: nothing covers the
/// library, so a check runs (on launch, on return to the app, after a game) and its alert shows.
private struct UpdateNoticeAlert: ViewModifier {
    let idle: Bool
    @Environment(UpdateNotice.self) private var notice
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.openURL) private var openURL

    func body(content: Content) -> some View {
        @Bindable var notice = notice
        content
            .task(id: idle && scenePhase == .active) {
                if idle, scenePhase == .active { await notice.checkIfDue() }
            }
            .alert(item: idle ? $notice.prompt : .constant(nil)) { release in
                Alert(
                    title: Text("PPlayer \(release.version) is out"),
                    message: Text("iPadOS can’t install it from here. Open its page to get it."),
                    primaryButton: .default(Text("Open Page")) { openURL(release.page) },
                    secondaryButton: .cancel(Text("Not Now")) { notice.skip(release) })
            }
    }
}

extension View {
    func updateNotice(idle: Bool) -> some View { modifier(UpdateNoticeAlert(idle: idle)) }
}
#endif
