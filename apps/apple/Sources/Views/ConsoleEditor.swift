import SwiftUI

extension StreamQuality: Codable {}

/// One console's own stream settings, over the ones in Settings › Picture. Nil follows Settings.
struct ConsoleProfile: Codable, Equatable {
    var fps: Int?
    var quality: StreamQuality?
    /// A fixed bitrate in Mbps; 0 asks for Automatic even when Settings fixes one.
    var bitrateMbps: Int?
    var hdr: Bool?

    private static func key(_ id: Console.ID) -> String { "console.profile.\(id)" }

    static func load(_ id: Console.ID, from defaults: UserDefaults = .standard) -> ConsoleProfile {
        defaults.data(forKey: key(id)).flatMap { try? JSONDecoder().decode(Self.self, from: $0) } ?? ConsoleProfile()
    }

    func save(_ id: Console.ID, to defaults: UserDefaults = .standard) {
        if self == ConsoleProfile() {
            defaults.removeObject(forKey: Self.key(id))
        } else {
            defaults.set(try? JSONEncoder().encode(self), forKey: Self.key(id))
        }
    }

    /// The bitrate to ask for in kbps (nil: Automatic), given Settings' own choice.
    func bitrateKbps(manual: Bool, mbps: Int) -> UInt32? {
        guard let bitrateMbps else { return StreamBitrate.kbps(manual: manual, mbps: mbps) }
        return StreamBitrate.kbps(manual: bitrateMbps > 0, mbps: bitrateMbps)
    }
}

/// Right-click › Edit: the console's name, address and model, its pairing keys, and its own
/// stream settings. The keys are shown as saved; changed ones replace the pairing, the old kept as a backup.
struct ConsoleEditSheet: View {
    let console: Console
    @Environment(Library.self) private var library
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var address: String
    @State private var model: ConsoleModel
    @State private var registKey: String
    @State private var rpKey: String
    /// The keys as saved, to tell an edit from what was already there.
    private let savedKeys: (regist: String, rp: String)
    @State private var accountID: String
    @State private var profile: ConsoleProfile
    @State private var error: String?

    init(console: Console) {
        self.console = console
        _name = State(initialValue: console.name)
        _address = State(initialValue: console.address)
        _model = State(initialValue: console.model)
        let keys = console.isPaired ? RegistKeys.load(hostID: console.isManual ? nil : console.id, name: console.name) : nil
        savedKeys = (keys?.registKey.base64EncodedString() ?? "", keys?.rpKey.base64EncodedString() ?? "")
        _registKey = State(initialValue: savedKeys.regist)
        _rpKey = State(initialValue: savedKeys.rp)
        _accountID = State(initialValue: Pairing.accountID ?? "")
        _profile = State(initialValue: ConsoleProfile.load(console.id))
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 14) {
                Image(systemName: "playstation.logo")
                    .font(.title2.weight(.semibold))
                    .foregroundStyle(.white)
                    .frame(width: 48, height: 48)
                    .background(Color.playStationBlue.gradient, in: .rect(cornerRadius: 12))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Edit \(console.name)")
                        .font(.title2.weight(.bold))
                        .lineLimit(1)
                    Text(verbatim: "\(console.model.displayName) · \(console.address)")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 24)
            .padding(.top, 22)
            .padding(.bottom, 6)

            Form {
                Section("PlayStation") {
                    TextField("Name", text: $name)
                    TextField("IP Address", text: $address, prompt: Text(verbatim: "192.168.1.30"))
                        .font(.body.monospacedDigit())
                        .autocorrectionDisabled()
                    Picker("Model", selection: $model) {
                        Text(verbatim: "PS5").tag(ConsoleModel.ps5)
                        Text(verbatim: "PS4").tag(ConsoleModel.ps4)
                    }
                    .pickerStyle(.segmented)
                }
                Section {
                    TextField("Registration Key", text: $registKey, prompt: Text(verbatim: "rpRegistKey · Base64"))
                    TextField("Remote Play Key", text: $rpKey, prompt: Text(verbatim: "rpKey · Base64"))
                    TextField("PSN Account ID", text: $accountID, prompt: Text(verbatim: "psnAccountId · Base64"))
                } header: {
                    Text("Setup")
                } footer: {
                    if console.isManual {
                        Text("New keys can be saved once Couchjet has found this PlayStation with a search.")
                    }
                }
                .font(.callout.monospaced())
                .autocorrectionDisabled()
                .disabled(console.isManual)
                Section("Stream") {
                    Picker("Frame Rate", selection: $profile.fps) {
                        Text("Same as Settings").tag(Int?.none)
                        Text("60 fps").tag(Int?.some(60))
                        Text("30 fps").tag(Int?.some(30))
                    }
                    Picker("Picture", selection: $profile.quality) {
                        Text("Same as Settings").tag(StreamQuality?.none)
                        ForEach(StreamQuality.allCases, id: \.self) { Text($0.title).tag(StreamQuality?.some($0)) }
                    }
                    Picker("Bitrate", selection: $profile.bitrateMbps) {
                        Text("Same as Settings").tag(Int?.none)
                        Text("Automatic").tag(Int?.some(0))
                        ForEach(Array(stride(from: StreamBitrate.minMbps, through: StreamBitrate.maxMbps, by: StreamBitrate.stepMbps)), id: \.self) {
                            Text("\($0) Mbps").tag(Int?.some($0))
                        }
                    }
                    if model == .ps5 {
                        Picker("HDR", selection: $profile.hdr) {
                            Text("Same as Settings").tag(Bool?.none)
                            Text("On").tag(Bool?.some(true))
                            Text("Off").tag(Bool?.some(false))
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)

            Divider()
            HStack(spacing: 12) {
                if let error {
                    Label(error, systemImage: "exclamationmark.circle.fill")
                        .font(.callout)
                        .foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Save", action: save)
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
            .controlSize(.large)
            .padding(.horizontal, 24)
            .padding(.vertical, 16)
        }
        #if os(macOS)
        .frame(width: 500, height: 700)
        #endif
    }

    private func save() {
        if let problem = check() {
            error = problem
        } else if apply() {
            dismiss()
        } else {
            error = String(localized: "Couldn’t save the keys. Nothing was changed.")
        }
    }

    /// Why the form can't be saved, or nil.
    private func check() -> String? {
        let parts = address.trimmingCharacters(in: .whitespaces).split(separator: ".", omittingEmptySubsequences: false)
        if parts.count != 4 || !parts.allSatisfy({ UInt8($0) != nil }) {
            return String(localized: "Each number goes up to 255, as in 192.168.1.30.")
        }
        if name.trimmingCharacters(in: .whitespaces).isEmpty { return String(localized: "Give it a name.") }
        if keysEdited, newKeys == nil {
            return String(localized: "Both keys are needed, each 16 bytes in Base64.")
        }
        if !accountID.isEmpty, Data(base64Encoded: accountID)?.count != 8 {
            return String(localized: "The account ID is 8 bytes in Base64.")
        }
        return nil
    }

    /// Typed keys that differ from the saved ones; emptied fields keep the saved ones.
    private var keysEdited: Bool {
        let typed = (registKey.trimmingCharacters(in: .whitespaces), rpKey.trimmingCharacters(in: .whitespaces))
        return typed != savedKeys && typed != ("", "")
    }

    private var newKeys: (regist: Data, rp: Data)? {
        guard keysEdited, let r = Data(base64Encoded: registKey.trimmingCharacters(in: .whitespaces)), r.count == 16,
              let k = Data(base64Encoded: rpKey.trimmingCharacters(in: .whitespaces)), k.count == 16 else { return nil }
        return (r, k)
    }

    /// False when new keys couldn't be saved; then nothing else is either.
    private func apply() -> Bool {
        if let keys = newKeys {
            do {
                _ = try Pairing.importKeys(keys, target: model == .ps5 ? "Ps5_1" : "Ps4_10", for: console, replace: true)
            } catch {
                return false
            }
        }
        profile.save(console.id)
        if !accountID.isEmpty { Pairing.accountID = accountID }
        library.update(console.id, name: name.trimmingCharacters(in: .whitespaces),
                       address: address.trimmingCharacters(in: .whitespaces), model: model,
                       isPaired: console.isPaired || newKeys != nil)
        return true
    }
}
