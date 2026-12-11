import SwiftUI
import UniformTypeIdentifiers

/// The console list as a settings file, in the shape other Remote Play apps also read and write:
/// one entry per console under its name, with its address, pairing keys (Base64) and stream
/// settings. Whoever has the file can play those consoles, so it is written only when the person
/// asks. It carries the PlayStation Network sign-in too, never a pairing code or login passcode.
enum ConsoleTransfer {
    struct Entry: Codable {
        var hostName: String
        var hostAddr: String
        /// The console's Remote Play version as a number: 1000100 for a PS5, 1000 for a PS4.
        var target: String?
        var rpRegistKey: String?
        var rpKey: String?
        var rpKeyType: Int?
        var psnAccountId: String?
        /// The PlayStation Network sign-in, when the file carries one.
        var refreshToken: String?
        var psnOnlineId: String?
        var sessionPort: String?
        var connectPort: String?
        var wakeUpPort: String?

        /// Both keys, 16 bytes each; nil for a console listed without them.
        var keys: (regist: Data, rp: Data)? {
            guard let r = rpRegistKey.flatMap({ Data(base64Encoded: $0) }), r.count == 16,
                  let k = rpKey.flatMap({ Data(base64Encoded: $0) }), k.count == 16 else { return nil }
            return (r, k)
        }

        /// `target` as the engine names it in a key file.
        var targetName: String {
            switch Int(target ?? "") {
            case 800: "Ps4_8"
            case 900: "Ps4_9"
            case 1000: "Ps4_10"
            case 0: "Ps4Unknown"
            case 1_000_000: "Ps5Unknown"
            default: "Ps5_1"
            }
        }
    }

    /// Skips an entry it can't read instead of failing the whole file.
    private struct Lossy: Decodable {
        var entry: Entry?
        init(from decoder: Decoder) throws { entry = try? Entry(from: decoder) }
    }

    /// The fields of the other apps' files that Couchjet has a value for: the console, its keys,
    /// the account and the stream settings. A field it has nothing for is left out, never made up;
    /// the pairing code and the login passcode are never exported.
    static func encode(_ consoles: [Console], settings: UserDefaults = .standard,
                       signIn: (refreshToken: String, accountID: String)? = nil) -> Data {
        let fpsSetting = settings.object(forKey: SettingKey.frameRate) as? Int ?? 60
        let hdrSetting = settings.object(forKey: SettingKey.hdr) as? Bool ?? true
        let qualitySetting = settings.string(forKey: SettingKey.quality).flatMap(StreamQuality.init) ?? .auto
        let manual = settings.bool(forKey: SettingKey.bitrateManual)
        let mbps = settings.object(forKey: SettingKey.bitrateMbps) as? Int ?? StreamBitrate.defaultMbps
        var file: [String: [String: Any]] = [:]
        for c in consoles where !c.isInternetOnly {
            // The console's own settings (Edit) over Settings › Picture, as a stream asks.
            let own = ConsoleProfile.load(c.id, from: settings)
            let fps = own.fps ?? fpsSetting, hdr = own.hdr ?? hdrSetting
            let (height, kbps) = picture(own.quality ?? qualitySetting, bitrate: own.bitrateKbps(manual: manual, mbps: mbps))
            let keys = c.isPaired ? RegistKeys.load(hostID: c.isManual ? nil : c.id, name: c.name) : nil
            // Two consoles of the same name keep both entries.
            let name = file[c.name] == nil ? c.name : "\(c.name) (\(c.address))"
            var entry: [String: Any] = [
                "hostName": c.name, "hostAddr": c.address,
                "target": c.model == .ps5 ? "1000100" : "1000",
                // Couchjet plays H.265 on a PS5 (HDR when the setting is on), H.264 on a PS4.
                "streamingDecoder": c.model == .ps5 ? (hdr ? "HEVC HDR" : "HEVC") : "H264",
                "videoFps": fps, "bitRate": kbps,
                "videoWidth": height * 16 / 9, "videoHeight": height, "videoResolution": "\(height)p",
                "remoteKeyboardInput": settings.bool(forKey: SettingKey.keyboardMouse) ? 1 : 0,
            ]
            if let keys {
                entry["rpRegistKey"] = keys.registKey.base64EncodedString()
                entry["rpKey"] = keys.rpKey.base64EncodedString()
            }
            if let id = Pairing.accountID { entry["psnAccountId"] = id }
            // The sign-in goes with the setup, when one is kept and it is this account's.
            if let kept = signIn, kept.accountID == Pairing.accountID { entry["refreshToken"] = kept.refreshToken }
            if let id = Pairing.onlineID { entry["psnOnlineId"] = id }
            file[name] = entry
        }
        let options: JSONSerialization.WritingOptions = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return (try? JSONSerialization.data(withJSONObject: file, options: options)) ?? Data("{}".utf8)
    }

    /// The rows and kbps a Picture setting asks for at most, as the engine's levels have them
    /// (rp-core resilience.rs): a fixed bitrate wins over the setting's own.
    static func picture(_ quality: StreamQuality, bitrate: UInt32?) -> (height: Int, kbps: Int) {
        let (height, kbps) = switch quality {
        case .sharp: (1080, 50_000)
        case .auto, .balanced: (1080, 15_000)
        case .light: (540, 6_000)
        }
        return (height, bitrate.map(Int.init) ?? kbps)
    }

    /// Entries with an address, in name order. Nil when the data isn't such a file.
    static func decode(_ data: Data) -> [Entry]? {
        guard let file = try? JSONDecoder().decode([String: Lossy].self, from: data) else { return nil }
        return file.sorted { $0.key < $1.key }.compactMap(\.value.entry).filter { !$0.hostAddr.isEmpty }
    }
}

/// The exported file, for `fileExporter`.
struct ConsolesFile: FileDocument {
    static let readableContentTypes: [UTType] = [.json]
    var data: Data

    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws {
        data = configuration.file.regularFileContents ?? Data()
    }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: data)
    }
}

/// Import and Export for the library window, opened from the menu bar or a console's menu.
struct ConsoleTransferPanels: ViewModifier {
    @Environment(Library.self) private var library
    @State private var file: ConsolesFile?

    func body(content: Content) -> some View {
        @Bindable var library = library
        content
            .fileImporter(isPresented: $library.isImportingConsoles, allowedContentTypes: [.json]) { result in
                guard case let .success(url) = result else { return }
                let scoped = url.startAccessingSecurityScopedResource()
                let data = try? Data(contentsOf: url)
                if scoped { url.stopAccessingSecurityScopedResource() }
                Task { library.notice = await library.importConsoles(data ?? Data()) }
            }
            // The keys leave the app in a plain file: say so before it is written.
            .confirmationDialog("Export your PlayStations?", isPresented: $library.isExportingConsoles) {
                Button("Export…") { file = ConsolesFile(data: ConsoleTransfer.encode(library.consoles, signIn: SignInFile.shared.exported)) }
            } message: {
                Text("The file holds the keys Couchjet uses to connect and your PlayStation Network sign-in, so anyone with it can play your consoles and use your account. Keep it somewhere private.")
            }
            .fileExporter(isPresented: Binding(get: { file != nil }, set: { if !$0 { file = nil } }),
                          document: file, contentType: .json, defaultFilename: "PlayStationSettings") { _ in
                file = nil
            }
    }
}
