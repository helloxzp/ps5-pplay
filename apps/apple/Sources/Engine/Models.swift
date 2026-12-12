import CryptoKit
import SwiftUI

enum ConsoleModel: String, Sendable {
    case ps5 = "PS5"
    case ps4 = "PS4"

    var displayName: String { self == .ps5 ? String(localized: "PlayStation 5") : String(localized: "PlayStation 4") }
}

enum ConsoleState: Sendable, Equatable {
    case ready
    case resting
    case unreachable
}

/// Three tones lifted from what is on screen: deep shadow, body, and the light source.
struct Palette: Hashable, Sendable {
    var shadow: Color
    var body: Color
    var light: Color

    /// Console on, at the home screen: white light-bar glow.
    static let standby = Palette(
        shadow: Color(hex: 0x0B0C0C), body: Color(hex: 0x262A2C), light: Color(hex: 0x8F999D))
    /// Rest mode: the console's amber standby light.
    static let rest = Palette(
        shadow: Color(hex: 0x0C0907), body: Color(hex: 0x3D2612), light: Color(hex: 0xE88A2E))
    /// No answer: the room with the lights off.
    static let offline = Palette(
        shadow: Color(hex: 0x0B0B0B), body: Color(hex: 0x1D1C1B), light: Color(hex: 0x4E4A46))
}

struct RunningApp: Hashable, Sendable {
    var title: String
    var palette: Palette
}

struct LinkInfo: Hashable, Sendable {
    var rttMs: Double
    var wired: Bool
    var resolution: Int
    var fps: Int
    var hdr: Bool

    enum Quality {
        /// `weak` comes only from a measured stream (`NetCheck`), never from a round trip alone.
        case excellent, good, fair, weak

        init(rttMs: Double) {
            switch rttMs {
            case ..<10: self = .excellent
            case ..<25: self = .good
            default: self = .fair
            }
        }

        /// Plain words for people who don’t think in milliseconds.
        var label: String {
            switch self {
            case .excellent: String(localized: "Excellent")
            case .good: String(localized: "Good")
            case .fair: String(localized: "Fair")
            case .weak: String(localized: "Weak")
            }
        }

        var headline: String { String(localized: "\(label) connection") }

        /// 0...1 for the signal glyph.
        var bars: Double {
            switch self {
            case .excellent: 1
            case .good: 0.66
            case .fair, .weak: 0.33
            }
        }
    }

    var quality: Quality { Quality(rttMs: rttMs) }

    var headline: String { quality.headline }

    var explanation: String {
        let how = wired ? String(localized: "Connected by cable") : String(localized: "Connected over Wi-Fi")
        let picture = resolution >= 1080 ? (hdr ? String(localized: "sharp picture with HDR") : String(localized: "sharp picture"))
            : resolution >= 720 ? String(localized: "clear picture") : String(localized: "smooth picture")
        return quality == .fair ? String(localized: "\(how). Games may feel a little delayed.") : String(localized: "\(how), \(picture).")
    }

    /// Hover detail for the curious.
    var technical: String {
        let ms = rttMs.formatted(.number.precision(.fractionLength(1)))
        return String(localized: "\(ms) ms round trip · \(resolution)p · \(fps) fps") + (hdr ? " · HDR" : "")
    }

    /// 0...1 for the signal glyph.
    var bars: Double {
        quality.bars
    }
}

struct Console: Identifiable, Hashable, Sendable {
    let id: String
    var name: String
    var model: ConsoleModel
    var address: String
    var firmware: String
    var state: ConsoleState
    var runningApp: RunningApp?
    var isPaired: Bool
    var link: LinkInfo?
    /// The signed-in account's entry for this console, when it has one; nil otherwise. Set by
    /// the library after each search, never kept between launches.
    var internet: InternetConsole? = nil
    /// The person gave it a name of their own (Edit), which a search doesn't replace.
    var renamed = false
    /// Names the console to PlayStation Network. In memory only, never logged or saved.
    var internetID: String? { internet?.id }

    /// Consoles added by address carry this id until discovery tells their own.
    static func manualID(address: String) -> String { "manual-\(address)" }
    var isManual: Bool { id.hasPrefix("manual-") }

    /// A console known only from the account carries this id: it has never answered on a
    /// network this device was on. The id is kept (the last selection, the consoles taken off
    /// the list) and may be shown to Shortcuts, so it is a digest of the account's id for the
    /// console, not that id itself.
    static func internetOnlyID(_ internetID: String) -> String {
        "psn-" + SHA256.hash(data: Data(internetID.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()
    }
    var isInternetOnly: Bool { id.hasPrefix("psn-") }

    /// It didn't answer on this network and the account can reach it: Play goes through
    /// PlayStation Network. A console that answers here always plays on this network.
    var playsOverInternet: Bool { internet != nil && state == .unreachable }

    /// The account says Remote Play is switched off on it, so it can't be played from anywhere
    /// until that is turned on at the console.
    var remotePlayIsOff: Bool { playsOverInternet && internet?.remotePlay == false }

    /// Setup can go through the PlayStation account instead of a code from the TV: a PS5 that
    /// isn't set up here, that the signed-in account lists with Remote Play on. `internet` is
    /// only filled after the engine listed the account's consoles, which needs the sign-in kept
    /// on this device, so a sign-in that wasn't kept never offers it. A console set up already
    /// is set up again with a code: account setup never replaces keys.
    var canPairThroughAccount: Bool { !isPaired && model == .ps5 && internet?.remotePlay == true }

    /// Play would start a game: set up and answering here, or reachable over the internet
    /// (which needs no setup on this device).
    var canPlay: Bool { (playsOverInternet && !remotePlayIsOff) || (isPaired && state != .unreachable) }

    var palette: Palette {
        switch state {
        case .ready: runningApp?.palette ?? .standby
        case .resting: .rest
        case .unreachable: playsOverInternet ? .standby : .offline
        }
    }

    var statusLine: String {
        switch state {
        case .unreachable: remotePlayIsOff ? String(localized: "Remote Play is off") : playsOverInternet ? String(localized: "Over the internet") : String(localized: "Offline")
        case .resting: isPaired ? String(localized: "Asleep") : String(localized: "Asleep · Needs setup")
        case .ready:
            if !isPaired { String(localized: "Needs setup") }
            else if let app = runningApp { String(localized: "Playing \(app.title)") }
            else { String(localized: "Ready to play") }
        }
    }

    var stateSymbol: String {
        switch state {
        case .unreachable: playsOverInternet ? "globe" : "wifi.slash"
        case .resting: "moon.fill"
        case .ready: runningApp == nil ? "power" : "play.fill"
        }
    }
}

/// The console list kept between launches, and how fresh answers fold into it.
/// Stores only what shows a console and finds it again; pairing keys stay in `Pairing.keysDirectory`.
enum KnownConsoles {
    private struct Entry: Codable {
        var id: String
        var address: String
        var name: String?
        var model: String?
        var firmware: String?
        var paired: Bool?
        var renamed: Bool?
    }

    /// Skips an entry it can't read instead of failing the whole list.
    private struct Lossy: Decodable {
        var entry: Entry?
        init(from decoder: Decoder) throws { entry = try? Entry(from: decoder) }
    }

    /// Consoles known only from the account are left out: the account lists them again.
    static func encode(_ consoles: [Console]) -> Data? {
        try? JSONEncoder().encode(consoles.filter { !$0.isInternetOnly }.map {
            Entry(id: $0.id, address: $0.address, name: $0.name, model: $0.model.rawValue,
                  firmware: $0.firmware, paired: $0.isPaired, renamed: $0.renamed ? true : nil)
        })
    }

    /// Offline until they answer. Missing or unreadable data gives an empty list.
    static func decode(_ data: Data?) -> [Console] {
        guard let data, let rows = try? JSONDecoder().decode([Lossy].self, from: data) else { return [] }
        var out: [Console] = []
        for case let e? in rows.map(\.entry) where !out.contains(where: { $0.id == e.id }) {
            out.append(Console(
                id: e.id, name: e.name ?? "PlayStation", model: e.model.flatMap(ConsoleModel.init) ?? .ps5,
                address: e.address, firmware: e.firmware ?? "", state: .unreachable, runningApp: nil,
                isPaired: e.paired ?? false, link: nil, renamed: e.renamed ?? false))
        }
        return out
    }

    /// One console: the same id, or a manual entry at the same address.
    static func same(_ a: Console, _ b: Console) -> Bool {
        a.id == b.id || (a.address == b.address && (a.isManual || b.isManual))
    }

    /// Folds what answered into the list in place: a new address updates the entry, and a manual
    /// entry takes the console's own id once discovery tells it. `asked` is the list as it was when
    /// the search began: of those, the ones that didn't answer go offline, and an answer from one
    /// removed since is dropped. `live` consoles have a session open, so the stream knows better.
    static func merge(_ found: [Console], into list: [Console], asked: [Console] = [],
                      live: Set<Console.ID> = []) -> [Console] {
        let removed = asked.filter { a in !list.contains { same($0, a) } }
        var out = list
        for fresh in found where !removed.contains(where: { same($0, fresh) }) {
            let byID = out.firstIndex { $0.id == fresh.id }
            let byAddress = out.firstIndex { $0.id != fresh.id && same($0, fresh) }
            guard let i = byID ?? byAddress else { out.append(fresh); continue }
            out[i] = combined(out[i], fresh, live: live.contains(out[i].id))
            if byID != nil, let j = byAddress, out[j].isManual { out.remove(at: j) }
        }
        return out.map { c in
            guard asked.contains(where: { $0.id == c.id }), !live.contains(c.id),
                  !found.contains(where: { same($0, c) }) else { return c }
            var c = c
            c.state = .unreachable
            c.runningApp = nil
            return c
        }
    }

    /// The fresh answer, keeping what only this Mac knows (setup, link). In a session that is waking
    /// the console, an answer from before it woke doesn't put it back to sleep.
    private static func combined(_ old: Console, _ fresh: Console, live: Bool) -> Console {
        var c = Console(
            id: fresh.isManual && !old.isManual ? old.id : fresh.id, name: old.renamed ? old.name : fresh.name,
            model: fresh.model, address: fresh.address, firmware: fresh.firmware, state: fresh.state,
            runningApp: fresh.runningApp, isPaired: fresh.isPaired || old.isPaired, link: fresh.link ?? old.link,
            renamed: old.renamed)
        if live, old.state == .ready, c.state == .resting { c.state = .ready }
        return c
    }
}

/// A PS5 linked to the signed-in PlayStation Network account. It need not be on, or nearby.
struct InternetConsole: Hashable, Sendable {
    /// Names the console to PlayStation Network. Not shown; in memory only, never logged or saved.
    let id: String
    /// As set on the console: the same name it answers with on the home network.
    var name: String
    /// Remote Play is turned on in the console's settings.
    var remotePlay: Bool
}

struct StreamStats: Sendable, Equatable {
    var rttMs: Double = 0
    var fps: Int = 0
    var mbps: Double = 0
    /// Frames arriving from the console, per second; `fps` is what reaches the screen.
    var fpsNet: Int = 0
    /// Of `fps`, the frames made between real ones (smoother motion); 0 when it is off.
    var fpsGenerated: Int = 0
    var lossPct: Double = 0
    /// Since the stream started: the sum of the three causes below.
    var framesDropped: UInt64 = 0
    /// Of `framesDropped`: never fully arrived, or held back because they predict from one that didn't.
    var framesLostNetwork: UInt64 = 0
    /// Of `framesDropped`: replaced by a newer frame before the display took them (frames arrived bunched).
    var framesLate: UInt64 = 0
    /// Of `framesDropped`: dropped on this device (buffers, decoder, display pacing).
    var framesDroppedDisplay: UInt64 = 0
    /// Per-frame averages: collecting a frame's packets, decoding it, decoded to on screen.
    var receiveMs: Double = 0
    var decodeMs: Double = 0
    var displayMs: Double = 0
    /// Smoother motion is paused: this computer makes the extra frames too slowly. The engine
    /// turns it back on after about ten seconds of keeping up.
    var framegenBehind = false
}

/// What the console actually sends, which may be less than what was asked for.
struct VideoFormat: Sendable, Equatable {
    var width: Int
    var height: Int
    var hevc: Bool
    /// The console streams HDR, as the engine reports it.
    var hdr: Bool

    var summary: String {
        "\(width) × \(height) · \(hevc ? "H.265" : "H.264")" + (hdr ? " · HDR" : "")
    }
}

/// The engine's connection verdict, measured once per stream start.
struct NetCheck: Sendable, Equatable {
    enum Grade: Sendable { case great, ok, poor }
    /// The one change that would help most; `nothing` for a great or plainly good link.
    enum Fix: Sendable { case nothing, wifiBusy, droppingData, uneven, slowOnWifi, slowNetwork, useCable, turnOffVpn }
    var grade: Grade
    var fix: Fix
    /// One plain sentence in the app's language ("Great: wired, 2 ms").
    var advice: String
}

/// The Picture setting. `nil` resolution means fit the screen.
enum StreamQuality: String, CaseIterable {
    // Listed from the lightest to the sharpest after Automatic, as every picker shows them.
    case auto, light, balanced, sharp

    /// Rows to ask for. `nil` (Automatic) means fit the picture. Sharpest and Balanced both ask
    /// for the console's best and differ only in `highQuality`.
    func resolution(max: Int) -> Int? {
        switch self {
        case .auto: nil
        case .sharp, .balanced: max
        case .light: 540
        }
    }

    /// The engine's higher bitrate at 1080p (see `StreamOptions.highQuality`).
    var highQuality: Bool { self == .sharp }
}

/// The Latency Mode setting: how far behind the stream the picture plays, so that a frame Wi-Fi
/// holds up for less than that is still shown on its beat (rp-media's playback buffer, layer key
/// `rpBuffer`). Replayed from a live session (2026-12-13), 50 ms took stutters from 112 to 33.
enum LatencyMode: Int, CaseIterable {
    // Raw values are stored: Automatic came last.
    case auto = 3, lowest = 0, balanced = 1, smooth = 2

    /// The buffer's depth in milliseconds; -1 lets the engine set it from how late frames come.
    var bufferMs: Int {
        switch self {
        case .auto: -1
        case .lowest: 0
        case .balanced: 50
        case .smooth: 100
        }
    }

    var title: String {
        switch self {
        case .auto: String(localized: "Automatic")
        case .lowest: String(localized: "Lowest Latency")
        case .balanced: String(localized: "Balanced")
        case .smooth: String(localized: "Smoothest")
        }
    }

    var note: String {
        switch self {
        case .auto: String(localized: "Plays as soon as the connection allows: no delay while it is steady, up to 100 ms while Wi-Fi hiccups.")
        case .lowest: String(localized: "Shows each frame as soon as it arrives. Wi-Fi hiccups show as stutters.")
        case .balanced: String(localized: "Plays 50 ms behind, which hides most Wi-Fi hiccups.")
        case .smooth: String(localized: "Plays 100 ms behind, which hides nearly all Wi-Fi hiccups. Better for slower games.")
        }
    }
}

/// The manual Bitrate setting: Automatic leaves the bitrate to the Picture setting, Manual asks
/// for a fixed one at the starting size (the engine still steps down on loss).
enum StreamBitrate {
    static let minMbps = 5
    /// The most a person can ask for. A live run still has to show whether a PS5 accepts more.
    static let maxMbps = 50
    static let stepMbps = 5
    static let defaultMbps = 15

    /// The setting as the engine takes it, in kbps. `nil` is Automatic.
    static func kbps(manual: Bool, mbps: Int) -> UInt32? {
        manual ? UInt32(min(max(mbps, minMbps), maxMbps) * 1000) : nil
    }
}

/// What the app asks the console for. Built from settings and the screen the stream window is on.
/// What rp-media draws into the picture on the Mac (crates/rp-media/src/apple/overlay/ui.rs,
/// `State`): every word already in the person's language, every figure already formatted.
/// Drawn into the frame itself, nothing sits above the video layer, and full screen goes straight
/// to the display.
struct OverlayState: Encodable, Equatable {
    var monitor: Monitor?
    var bar: Bar?
    var quick: Quick?
    var toast: Toast?

    /// A short notice (`Toast`), at the top edge or the bottom one.
    struct Toast: Encodable, Equatable {
        var id: String
        var symbol: String
        var text: String
        var top: Bool
    }

    enum Monitor: Encodable, Equatable {
        /// The Metal-style performance monitor; `top` in points from the top of the view.
        case metal(top: Double, fps: Int, frame: String, graph: [Int], rows: [[String]])
        /// One line in a capsule, its middle `mid` from the top.
        case minimal(mid: Double, text: String)
        /// `StreamReadout` at its timing detail.
        case detailed(readout: Readout)
    }

    struct Readout: Encodable, Equatable {
        var top: Double
        var title: String
        var status: String
        var failed = false
        /// Name, figure, unit.
        var headlines: [[String]]
        var timing: String
        var stages: [Stage]
        /// The full detail's table.
        var table: [TableRow] = []

        struct Stage: Encodable, Equatable {
            var name: String
            var ms: Double
            var text: String
        }

        /// A name, its reading, an icon before the reading (red when `alert`).
        struct TableRow: Encodable, Equatable {
            var label: String
            var value: String
            var icon: String?
            var alert = false
        }
    }

    /// The quick menu (`QuickMenu`): the readout, the key guide, the row of controls.
    struct Quick: Encodable, Equatable {
        var readout: Readout
        var keys: Keys?
        var controls: [Pill]

        struct Keys: Encodable, Equatable {
            var title: String
            var subtitle: String
            var rows: [KeyRow]
            var footer: String
        }

        struct KeyRow: Encodable, Equatable {
            var button: String
            var icon: String?
            var inputs: String
        }

        /// Clicked, rp-media sends `id`; with a menu, it opens that above it.
        struct Pill: Encodable, Equatable {
            var id: String
            var title: String
            var icon: String
            /// The widest title it flips between, for its width to hold.
            var widest: String?
            /// White with black ink: Resume's.
            var primary = false
            var help: String
            var menu: [Section] = []
            /// Space before it in the row.
            var lead: Double = 8
        }

        var symbols: [String] {
            ["exclamationmark.triangle.fill"] + readout.table.compactMap(\.icon) + (keys?.rows.compactMap(\.icon) ?? [])
                + controls.map(\.icon) + controls.flatMap { Section.symbols($0.menu) }
        }
    }

    /// The stream bar; kept, `shown` false, while it slides away. Icons are SF Symbol names
    /// (`OverlaySymbols`).
    struct Bar: Encodable, Equatable {
        var shown: Bool
        var status: Status
        var battery: Battery?
        var buttons: [Button]
        /// The window's close, minimize and full screen buttons, drawn by the overlay while
        /// the window's own are hidden (`StreamView.applyTitleBar`).
        var windowControls = false

        struct Status: Encodable, Equatable {
            var icon: String
            var text: String
            var detail: String?
            var help: String
            /// The details panel a click opens.
            var details: [Block] = []
        }

        struct Battery: Encodable, Equatable {
            var icon: String
            var text: String
            var low: Bool
            var help: String
        }

        /// Clicked, rp-media sends `id`; held, it opens `menu`, whose rows send theirs.
        struct Button: Encodable, Equatable {
            var id: String
            var icon: String
            var dim = false
            var disabled = false
            var menu: [Section] = []
            /// A menu's button: no pressed look.
            var plain = false
            var help: String
        }

        var symbols: [String] {
            let spans = status.details.flatMap { block -> [Span] in
                if case .card(let rows) = block { rows.flatMap(\.value) } else { [] }
            }
            return [status.icon] + (battery.map { [$0.icon] } ?? []) + buttons.map(\.icon) + spans.compactMap(\.icon)
        }
    }

    /// A menu's rows under an optional title (`PopMenu.Section`); a row chosen sends its id.
    struct Section: Encodable, Equatable {
        var title: String?
        /// Round icons across over their captions, as the bar's buttons; else rows.
        var tiles = false
        var items: [Item]

        /// Every icon in `sections` and their submenus.
        static func symbols(_ sections: [Section]) -> [String] {
            sections.flatMap { $0.items.flatMap { [$0.icon].compactMap { $0 } + symbols($0.submenu) } }
        }
    }

    struct Item: Encodable, Equatable {
        var id: String
        var title: String
        var icon: String?
        /// Under a tile; else its title.
        var caption: String?
        var checked = false
        var enabled = true
        /// Choosing it leaves the menu open, for pressing again.
        var keepsOpen = false
        /// Opens beside the row instead of sending its id.
        var submenu: [Section] = []
    }

    /// A panel's cards and the notes between them.
    enum Block: Encodable, Equatable {
        case card(rows: [Row])
        case note(text: String)
    }

    /// A name and its value; with `choices`, a pop-up button opening them.
    struct Row: Encodable, Equatable {
        var label: String
        var value: [Span]
        var choices: [Section]?
    }

    struct Span: Encodable, Equatable {
        var text: String
        var icon: String?
        /// `.tertiary`.
        var quiet = false
    }

    /// The JSON the layer's `rpOverlay` key takes; empty when there is nothing to draw.
    var json: String {
        guard self != OverlayState(), let data = try? JSONEncoder().encode(self) else { return "" }
        return String(decoding: data, as: UTF8.self)
    }
}

/// The Streaming Codec setting, as ConsoleRemote lists it: AVC is H.264, HEVC H.265, and HEVC
/// HDR is the HDR setting on. Stored as `SettingKey.h264` and `SettingKey.hdr`.
enum StreamCodec: CaseIterable {
    case avc, hevc, hevcHDR

    var title: String {
        switch self {
        case .avc: "AVC"
        case .hevc: "HEVC"
        case .hevcHDR: "HEVC HDR"
        }
    }

    init(h264: Bool, hdr: Bool) {
        self = hdr ? .hevcHDR : h264 ? .avc : .hevc
    }
}

struct StreamOptions: Sendable, Equatable {
    var resolution: Int = 1080
    var fps: Int = 60
    var hdr = false
    /// Ask a PS5 for H.264 rather than H.265 (`StreamCodec.avc`); `hdr` wins over it.
    var h264 = false
    var microphone = false
    /// More bitrate at 1080p; the engine applies it once the console settles the size.
    var highQuality = false
    /// A bitrate asked for in kbps, over the one `highQuality` and the size would pick. `nil`:
    /// Automatic, so `highQuality` and the size decide.
    var bitrateKbps: UInt32?
    /// Address of the window's `CAMetalLayer` (`VideoLayer`), 0 for none.
    var videoLayer: UInt64 = 0
    /// Game sound from the first packet; changes later go through `setGameSound`.
    var soundMuted = false
    var soundVolume: Float = 1
    /// Play Over the Internet: through PlayStation Network even when the console is on this
    /// network. It still stays on this network if the console answers there (`PlayRoute`).
    var overInternet = false
}

/// DualSense adaptive-trigger effect sent by the game. Positions and strengths are 0...1.
enum TriggerEffect: Sendable, Equatable {
    case off
    case feedback(start: Float, strength: Float)
    case weapon(start: Float, end: Float, strength: Float)
    case vibration(start: Float, amplitude: Float, frequency: Float)
    /// One resistance per trigger position (10), for effects that aren't a single run.
    case feedbackZones([Float])
    /// One amplitude per trigger position (10).
    case vibrationZones(amplitudes: [Float], frequency: Float)
}

extension TriggerEffect {
    /// The effect with its resistance or amplitude times `k` (0...1): Trigger Feedback's strength.
    func scaled(_ k: Float) -> TriggerEffect {
        switch self {
        case .off: .off
        case let .feedback(start, strength): .feedback(start: start, strength: strength * k)
        case let .weapon(start, end, strength): .weapon(start: start, end: end, strength: strength * k)
        case let .vibration(start, amplitude, frequency): .vibration(start: start, amplitude: amplitude * k, frequency: frequency)
        case let .feedbackZones(zones): .feedbackZones(zones.map { $0 * k })
        case let .vibrationZones(amplitudes, frequency): .vibrationZones(amplitudes: amplitudes.map { $0 * k }, frequency: frequency)
        }
    }
}

/// How a game reaches the console, said in the game's bar and its details.
enum PlayRoute: Equatable, Sendable {
    /// Found on this network and played on it.
    case homeNetwork
    /// Started through PlayStation Network, and the console was on this network all along.
    case homeNetworkThroughPSN
    /// Through PlayStation Network, across the internet.
    case internet

    var title: String {
        switch self {
        case .homeNetwork: String(localized: "Home network")
        case .homeNetworkThroughPSN: String(localized: "Home network, through PSN")
        case .internet: String(localized: "Internet, through PSN")
        }
    }

    var symbol: String { self == .internet ? "globe" : "house" }
}

enum SessionEvent: Sendable {
    case waking
    /// Over the internet, first: PlayStation Network is asked for the console.
    case askingPSN
    /// Over the internet, second: the console answered and a direct connection is being made.
    /// `.connecting` follows.
    case findingPath
    /// Over the internet, third: the way the game will go. `sameNetwork`: the console answered
    /// on its home-network address, so the game stays on this network after all.
    case pathFound(sameNetwork: Bool)
    case connecting
    case streaming
    /// The picture's size and codec, sent along with `.streaming`.
    case format(VideoFormat)
    /// The link dropped; the engine is trying to get it back. `.streaming` follows on success.
    case reconnecting
    /// The console asks for its 4-digit login passcode before it starts; answer with
    /// `submitPasscode`. `wrong`: the last one was refused. Again on every wrong passcode.
    case passcodeNeeded(wrong: Bool)
    case stats(StreamStats)
    /// About 6 s after the picture starts; the engine measures once per stream.
    case netCheck(NetCheck)
    /// Controller rumble from the game, 0...1 per motor.
    case rumble(low: Float, high: Float)
    case triggers(left: TriggerEffect, right: TriggerEffect)
}

enum EngineError: LocalizedError, Equatable {
    case noAnswer(String)
    case wrongCode
    case unreachable(String)
    /// The console is in rest mode and ignored the wake request.
    case cannotWake(String, ConsoleModel)
    /// Another device is already using Remote Play on this console.
    case busy(String)
    /// The connection dropped and didn’t come back.
    case connectionLost(String)
    /// Remote Play is switched off on the console.
    case remotePlayOff(String, ConsoleModel)
    /// Over the internet: no PlayStation Network sign-in is kept, or Sony ended it.
    case signInNeeded
    /// Over the internet: PlayStation Network didn't answer.
    case psnUnavailable
    /// Over the internet: PlayStation Network didn't answer, turned the request down or answered
    /// oddly; the detail names the step and status, for a bug report.
    case psnRefused(detail: String)
    /// The engine failed to start the game for a reason the person can't act on; the raw text goes to the log.
    case startFailed(String)
    /// Over the internet: the console answered, but this network lets no direct connection through.
    case noPath(String)
    /// Over the internet: the game was up and the connection dropped. The engine can't
    /// reconnect such a session; the person starts a new one.
    case internetDropped(String)
    /// The system keeps Couchjet off the local network (`LocalNetworkAccess`), so no console can answer.
    case localNetworkOff

    var errorDescription: String? {
        switch self {
        case .noAnswer(let address): String(localized: "No console answered at \(address). Check the number and try again.")
        case .wrongCode: String(localized: "That code didn’t match. Check the TV and try again.")
        case .unreachable(let name): String(localized: "\(name) isn’t answering. Make sure it’s plugged in and connected to the internet, then try again.")
        case .cannotWake(let name, .ps5):
            String(localized: "\(name) didn’t wake up. On your PS5, go to Settings ›\u{00A0}System ›\u{00A0}Power Saving ›\u{00A0}Features Available in Rest Mode, and turn on Stay Connected to the Internet and Enable Turning On PS5 from Network.")
        case .cannotWake(let name, .ps4):
            String(localized: "\(name) didn’t wake up. On your PS4, go to Settings ›\u{00A0}Power Saving Settings ›\u{00A0}Set Features Available in Rest Mode, and turn on Stay Connected to the Internet and Enable Turning On PS4 from Network.")
        case .busy(let name): String(localized: "Someone else is playing \(name) remotely. When they stop, try again.")
        case .connectionLost(let name): String(localized: "The connection to \(name) dropped and didn’t come back. Moving closer to your Wi-Fi router can help.")
        case .remotePlayOff(let name, .ps5):
            String(localized: "Remote Play is turned off on \(name). On your PS5, go to Settings ›\u{00A0}System ›\u{00A0}Remote Play and turn on Enable Remote Play.")
        case .remotePlayOff(let name, .ps4):
            String(localized: "Remote Play is turned off on \(name). On your PS4, go to Settings ›\u{00A0}Remote Play Connection Settings and turn on Enable Remote Play.")
        case .signInNeeded: String(localized: "Your PlayStation Network sign-in has run out. Sign in again, then try again.")
        case .psnUnavailable: String(localized: "PlayStation Network isn’t answering right now. Check your internet connection and try again in a moment.")
        case .psnRefused: String(localized: "PlayStation Network couldn’t start this connection. Check your internet connection and try again in a moment.")
        case .startFailed(let name): String(localized: "\(name) stopped the game. Try again. If it keeps happening, restart the console.")
        case .noPath(let name):
            String(localized: "Couldn’t find a path to \(name) from this network. Some networks, like hotel or office Wi-Fi, don’t let games through. Try another network or your phone’s hotspot.")
        case .localNetworkOff:
            String(localized: "Local Network is turned off for PPlayer, so it can’t reach your PlayStation. Turn it on in \(ThisDevice.privacySettings) ›\u{00A0}Local Network.")
        case .internetDropped(let name): String(localized: "The connection to \(name) dropped. Over the internet, a game can’t pick up where it left off on its own. Try again to get back in.")
        }
    }
}

extension Color {
    init(hex: UInt32) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255)
    }

    /// The near-black under everything: the backdrop's floor and the connecting screen.
    static let ink = Color(hex: 0x030509)
}
