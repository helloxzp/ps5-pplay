import SwiftUI

/// Settings › Software Update. On the Mac Sparkle checks, downloads and installs; on iPad the app
/// can only say a new version is out (see UpdateNotice).
struct UpdatesPage: View {
    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
    }

    var body: some View {
        Form {
            Section {
                LabeledContent("Couchjet", value: version)
            }
            #if os(macOS)
            MacUpdates()
            #else
            PadUpdates()
            #endif
        }
        .formStyle(.grouped)
    }
}

private struct BuiltFromSource: View {
    var body: some View {
        Section {
            Text("This copy of Couchjet was built from source, so it doesn’t check for updates.")
                .foregroundStyle(.secondary)
        }
    }
}

#if os(macOS)
/// Sparkle keeps both settings itself; the page mirrors them and writes only what the person changes.
private struct MacUpdates: View {
    @Environment(Updater.self) private var updater
    @State private var checks = false
    @State private var installs = false

    var body: some View {
        if let sparkle = updater.updater {
            Section {
                Toggle(isOn: $checks) {
                    Text("Check for updates automatically")
                    Text("Once a day.")
                }
                .padToggle("updates.check", $checks)
                .onChange(of: checks) { _, on in if on != sparkle.automaticallyChecksForUpdates { sparkle.automaticallyChecksForUpdates = on } }
                Toggle(isOn: $installs) {
                    Text("Install updates automatically")
                    Text("Downloads in the background and installs when you quit Couchjet. Off: Couchjet asks first.")
                }
                .padToggle("updates.install", $installs)
                .disabled(!checks)
                .onChange(of: installs) { _, on in if on != sparkle.automaticallyDownloadsUpdates { sparkle.automaticallyDownloadsUpdates = on } }
                Button("Check Now") { sparkle.checkForUpdates() }
                    .padTarget("updates.now", shape: .button) { sparkle.checkForUpdates() }
            }
            .onAppear {
                checks = sparkle.automaticallyChecksForUpdates
                installs = sparkle.automaticallyDownloadsUpdates
            }
        } else {
            BuiltFromSource()
        }
    }
}
#else
private struct PadUpdates: View {
    @Environment(UpdateNotice.self) private var notice
    @AppStorage(SettingKey.updateChecks) private var checks = true
    @Environment(\.openURL) private var openURL

    var body: some View {
        if notice.isAvailable {
            Section {
                Toggle(isOn: $checks) {
                    Text("Tell me about new versions")
                    Text("iPadOS lets only the App Store install apps, so Couchjet can’t update itself here. It opens the new version’s page for you.")
                }
                .padToggle("updates.check", $checks)
                if let newer = notice.newer {
                    Button("Get Couchjet \(newer.version)") { openURL(newer.page) }
                        .padTarget("updates.get", shape: .button) { openURL(newer.page) }
                }
                Button(notice.isChecking ? "Checking…" : String(localized: "Check Now"), action: check)
                    .disabled(notice.isChecking)
                    .padTarget("updates.now", shape: .button, action: check)
            } footer: {
                if notice.failed {
                    Text("Couldn’t check for updates. Check your internet connection.")
                }
            }
        } else {
            BuiltFromSource()
        }
    }

    private func check() { Task { await notice.check(manual: true) } }
}
#endif
