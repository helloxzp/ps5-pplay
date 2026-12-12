import SwiftUI

/// The mid-game overlay: live stream figures on a pane of glass and one short row of
/// controls, with the game left bright and running behind them. Esc, Resume or a click on the
/// game closes it.
struct QuickMenu: View {
    let consoleName: String
    let playingSince: Date?
    let stats: StreamStats
    /// "1920 × 1080 · H.265 · HDR"; nil until the console has said.
    let picture: String?
    /// The connection in plain words, as the stream bar says it.
    let status: String
    let pad: Controllers.Pad?
    /// nil when voice chat isn't part of this session.
    let micMuted: Bool?
    let soundMuted: Bool
    let quality: StreamQuality
    /// Whether this stream asked for HDR; nil when the console or this screen can't show it.
    let hdr: Bool?
    /// Sharpening does something here: on the built-in display, not on HDR.
    let sharpens: Bool
    let turningOff: Bool
    /// Why the console didn't turn off, shown in place of the connection line.
    let notice: String?
    let setQuality: @MainActor (StreamQuality) -> Void
    /// The bitrate asked for in Mbps; nil for Automatic.
    let bitrateMbps: Int?
    /// Restarts the stream at a bitrate in Mbps; nil for Automatic.
    let setBitrate: @MainActor (Int?) -> Void
    /// A short press of a console button (rp-proto BUTTON_* bit) for a player without a pad.
    let press: (UInt32) -> Void
    let toggleMic: () -> Void
    let toggleSound: () -> Void
    let resume: () -> Void
    let end: () -> Void
    let endAndRest: () -> Void

    @Environment(\.appearsActive) private var appearsActive
    /// The Buttons pill's panel of console buttons is open.
    #if os(iOS)
    @State private var showsConsoleButtons = false
    #endif
    #if os(macOS)
    @Environment(Controllers.self) private var controllers
    /// Read again by `Controllers` when the menu closes, so a change here takes effect on Resume.
    @AppStorage(SettingKey.keyboardMouse) private var keyboardMouse = false
    #endif
    var body: some View {
        ZStack {
            // No dimming: the picture is what the figures are about.
            Color.clear
                .contentShape(.rect)
                .onTapGesture(perform: resume)
                .ignoresSafeArea()
                .accessibilityHidden(true)

            VStack(spacing: 16) {
                // A short window sheds the table, then the timing bar; the headline figures stay.
                HStack(alignment: .top, spacing: 16) {
                    ViewThatFits(in: .vertical) {
                        readout(.full)
                        readout(.timing)
                        readout(.headline)
                    }
                    // Takes its 360 before the spacer and the key guide; narrower only when the window is.
                    .layoutPriority(1)
                    Spacer(minLength: 0)
                    #if os(macOS)
                    // Which key is which PS5 button, to match the game's own prompts. Dropped
                    // where it doesn't fit beside the figures.
                    if keyboardMouse {
                        ViewThatFits {
                            KeyGuide(map: controllers.buttonMap(for: .keyboardMouse))
                            Color.clear.frame(width: 0, height: 0)
                        }
                    }
                    #endif
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                // Words where they fit, symbols alone in a narrow window.
                ViewThatFits(in: .horizontal) {
                    controls.labelStyle(.titleAndIcon)
                    controls.labelStyle(.iconOnly)
                }
                // A near miss beside a button must not close the menu.
                .contentShape(.rect)
                .onTapGesture {}
            }
            .padding(Layout.gutter)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel("Quick menu")
    }

    #if os(macOS)
    private var pictureMenu: [PopMenu.Section] {
        // The stream follows the HDR setting wherever it changes; no switch where HDR can't show.
        Self.pictureMenu(quality: quality, setQuality: setQuality, sharpens: sharpens,
                         bitrate: bitrateMbps, setBitrate: setBitrate, hidesHDRSwitch: hdr == nil)
    }

    /// The Picture menu: one submenu per kind, each kind once, as the Game menu's Picture items
    /// and Settings › Picture, from the settings as it opens. The overlay draws it too.
    static func pictureMenu(quality: StreamQuality, setQuality: @escaping @MainActor (StreamQuality) -> Void,
                            sharpens: Bool, bitrate: Int?, setBitrate: @escaping @MainActor (Int?) -> Void,
                            hidesHDRSwitch: Bool) -> [PopMenu.Section] {
        typealias Item = PopMenu.Item
        return [
            PopMenu.Section(items: [
                .submenu(String(localized: "Quality Settings"), symbol: "dial.medium") {
                    [PopMenu.Section(items: StreamQuality.allCases.map { q in
                        Item(title: q.title, checked: q == quality, run: { setQuality(q) })
                    })]
                },
                .submenu(String(localized: "Bitrate Settings"), symbol: "speedometer") {
                    [PopMenu.Section(items: Self.bitrateChoices.map { mbps in
                        Item(title: Self.bitrateTitle(mbps), checked: mbps == bitrate, run: { setBitrate(mbps) })
                    })]
                },
                .submenu(String(localized: "Color"), symbol: "paintpalette") {
                    [PopMenu.Section(items: [
                        .submenu("SDR") {
                            PopMenu.choices(SettingKey.colorRange, ColorRange.auto, title: String(localized: "Range"))
                                + PopMenu.choices(SettingKey.colorGamut, ColorGamut.standard, title: String(localized: "Gamut"))
                        },
                        .submenu("HDR") {
                            let toggle = PopMenu.Section(items: [PopMenu.toggle(String(localized: "Use HDR"), SettingKey.hdr, true)])
                            return (hidesHDRSwitch ? [] : [toggle])
                                + PopMenu.choices(SettingKey.hdrColorRange, ColorRange.auto, title: String(localized: "Range"))
                        },
                    ])]
                },
                .submenu(String(localized: "Enhancement"), symbol: "wand.and.stars") {
                    // Sharpening only where it does something: the built-in display, SDR.
                    let sharper: [Item] = sharpens ? [.submenu(String(localized: "Sharpening")) {
                        PopMenu.choices(SettingKey.sharpen, SharpenLevel.off)
                    }] : []
                    return [PopMenu.Section(items: sharper + [
                        .submenu(String(localized: "Picture Filters")) {
                            [PopMenu.Section(items: [
                                PopMenu.toggle(String(localized: "Smoother Skies and Shadows"), SettingKey.deband, false),
                                PopMenu.toggle(String(localized: "Crisper Color Edges"), SettingKey.chroma, false),
                            ])]
                        },
                        .submenu(String(localized: "Super Resolution")) {
                            PopMenu.choices(SettingKey.superResolution, SuperResolution.off)
                        },
                        .submenu(String(localized: "Super Sampling")) {
                            PopMenu.choices(SettingKey.superSampling, SuperSampling.off)
                        },
                    ])]
                },
                .submenu(String(localized: "Picture Fit"), symbol: "aspectratio") {
                    PopMenu.choices(SettingKey.pictureFit, PictureFit.fit)
                },
                .submenu(String(localized: "Performance Monitor"), symbol: "gauge.with.dots.needle.67percent") {
                    PopMenu.choices(SettingKey.performanceMonitor, PerformanceMonitor.off)
                },
            ]),
        ]
    }

    /// The console's buttons as round tiles, each pressed with a click; the menu stays open
    /// for the next press.
    static func buttonsMenu(press: @escaping (UInt32) -> Void) -> [PopMenu.Section] {
        [PopMenu.Section(tiles: true, items: consoleButtons.map { b in
            // Under each, as printed on the pad, whatever the language.
            PopMenu.Item(title: b.title, symbol: b.symbol, caption: b.label, keepsOpen: true, run: { press(b.bit) })
        })]
    }
    #endif

    /// Automatic (nil), then every fixed bitrate Settings offers.
    private static let bitrateChoices: [Int?] =
        [nil] + stride(from: StreamBitrate.minMbps, through: StreamBitrate.maxMbps, by: StreamBitrate.stepMbps).map { $0 }

    private static func bitrateTitle(_ mbps: Int?) -> String {
        mbps.map { "\($0) Mbps" } ?? String(localized: "Automatic")
    }

    /// PS, Create and Options as on the pad, for a player with only a mouse.
    private static let consoleButtons: [(title: String, label: String, symbol: String, bit: UInt32, help: String)] = [
        ("PS", "PS", "playstation.logo", Controllers.psBit, String(localized: "Press the PS button on the console")),
        (String(localized: "Create"), "CREATE", "camera.viewfinder", Controllers.createBit, String(localized: "Press Create to capture")),
        (String(localized: "Options"), "OPTIONS", "line.3.horizontal", Controllers.optionsBit, String(localized: "Press Options")),
    ]

    private func readout(_ detail: StreamReadout.Detail) -> some View {
        StreamReadout(consoleName: consoleName, playingSince: playingSince, stats: stats, picture: picture,
                      status: notice ?? (turningOff ? String(localized: "Turning off…") : status), failed: notice != nil, pad: pad,
                      detail: detail)
            // Clicks on the panel stay in the menu.
            .contentShape(.rect)
            .onTapGesture {}
    }

    /// Back to the game, what gets flipped mid-game, then one menu each for the picture, the
    /// pad's buttons and leaving. Settings that restart the stream sit a click deeper on purpose.
    private var controls: some View {
        GlassGroup(spacing: 8) {
            HStack(spacing: 24) {
                Button(action: resume) {
                    // White with black ink, like Play on the console's page.
                    pill(String(localized: "Resume"), symbol: "play.fill", ink: .black)
                }
                .buttonStyle(.plain)
                .glass(.regular.tint(.white).interactive(), in: .capsule)
                .keyboardShortcut(.cancelAction)
                .help("Back to the game")
                HStack(spacing: 8) {
                    if let micMuted {
                        Button(action: toggleMic) {
                            pill(micMuted ? String(localized: "Mic Off") : String(localized: "Mic On"),
                                 symbol: micMuted ? "mic.slash.fill" : "mic.fill", widest: String(localized: "Mic Off"))
                        }
                        .glassPill()
                        .help(micMuted ? "Your party can’t hear you" : "Your party can hear you")
                    }
                    Button(action: toggleSound) {
                        pill(soundMuted ? String(localized: "Sound Off") : String(localized: "Sound On"),
                             symbol: soundMuted ? "speaker.slash.fill" : "speaker.wave.2.fill",
                             widest: String(localized: "Sound Off"))
                    }
                    .glassPill()
                    .help(soundMuted ? "Game sound is muted" : "Game sound is playing")
                    #if os(macOS)
                    Button { keyboardMouse.toggle() } label: {
                        pill(keyboardMouse ? String(localized: "Keyboard On") : String(localized: "Keyboard Off"), symbol: "keyboard",
                             widest: String(localized: "Keyboard Off"))
                    }
                    .glassPill()
                    .accessibilityLabel("Play with keyboard and mouse")
                    .accessibilityValue(keyboardMouse ? "On" : "Off")
                    .help(keyboardMouse
                          ? "Keys and the mouse play the game. Option-Command gives the pointer back."
                          : "Turn on to play with keys and the mouse")
                    #endif
                    #if os(macOS)
                    // Over the bar at the bottom of the game: a menu in a popover, opening upward.
                    PopMenuButton(sections: { pictureMenu }) { pill(String(localized: "Picture"), symbol: "sparkles.tv") }
                        .fixedSize()
                        .glassPill()
                        .accessibilityLabel("Picture, \(quality.title)\(hdr == true ? ", HDR" : "")")
                        .help("Changing quality or HDR pauses the picture for a few seconds. Your game keeps running.")
                    #else
                    glassMenu(String(localized: "Picture"), symbol: "sparkles.tv") {
                        Menu(String(localized: "Quality Settings")) {
                            Picker(String(localized: "Quality"), selection: Binding(get: { quality }, set: { setQuality($0) })) {
                                ForEach(StreamQuality.allCases, id: \.self) { Text($0.title).tag($0) }
                            }
                            .pickerStyle(.inline)
                            .labelsHidden()
                        }
                        Menu(String(localized: "Bitrate Settings")) {
                            Picker(String(localized: "Bitrate"), selection: Binding(get: { bitrateMbps }, set: { setBitrate($0) })) {
                                ForEach(Self.bitrateChoices, id: \.self) { Text(Self.bitrateTitle($0)).tag($0) }
                            }
                            .pickerStyle(.inline)
                            .labelsHidden()
                        }
                        // One submenu per kind, each kind once. The shared pickers are the same as in
                        // Settings and the Game menu.
                        Section {
                            Menu(String(localized: "Color")) {
                                // The stream follows the HDR setting wherever it changes.
                                PictureOptionPickers(group: .color, asMenu: true, hidesHDRSwitch: hdr == nil)
                            }
                            Menu(String(localized: "Enhancement")) {
                                // Only where it does something: the built-in display, SDR.
                                if sharpens {
                                    PictureOptionPickers(group: .sharpen, asMenu: true)
                                }
                                PictureOptionPickers(group: .enhance, asMenu: true)
                            }
                            PictureOptionPickers(group: .shape, asMenu: true)
                            PictureOptionPickers(group: .monitor, asMenu: true)
                        }
                    }
                    .accessibilityLabel("Picture, \(quality.title)\(hdr == true ? ", HDR" : "")")
                    .help("Changing quality or HDR pauses the picture for a few seconds. Your game keeps running.")
                    #endif
                    // Always there: a player with only a mouse needs them, and a pad's own may be
                    // taken by the system (PS) or mapped to something else.
                    // A panel above with the buttons laid out, round as the bar's, one click each;
                    // open for the next press.
                    #if os(macOS)
                    PopMenuButton(sections: { Self.buttonsMenu(press: press) }) {
                        pill(String(localized: "Buttons"), symbol: "gamecontroller.fill")
                    }
                        .fixedSize()
                        .glassPill()
                        .accessibilityLabel("Console buttons")
                        .help("Press PS, Create or Options on the console")
                    #else
                    Button { showsConsoleButtons.toggle() } label: {
                        pill(String(localized: "Buttons"), symbol: "gamecontroller.fill")
                    }
                    .glassPill()
                    .accessibilityLabel("Console buttons")
                    .help("Press PS, Create or Options on the console")
                    .popover(isPresented: $showsConsoleButtons, arrowEdge: .top) {
                        HStack(alignment: .top, spacing: 12) {
                            ForEach(Self.consoleButtons, id: \.title) { b in
                                VStack(spacing: 5) {
                                    GlassIconButton(title: b.title, symbol: b.symbol, help: b.help) { press(b.bit) }
                                    // As printed on the pad, whatever the language.
                                    Text(verbatim: b.label)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .accessibilityHidden(true)  // the button says it
                                }
                            }
                        }
                        .padding(10)
                    }
                    #endif
                }
                actionMenu(String(localized: "Stop"), symbol: "stop.fill", [
                    MenuAction(title: String(localized: "Stop Playing"), symbol: "xmark", run: end),
                    MenuAction(title: String(localized: "Stop and Turn Off \(consoleName)"), symbol: "power",
                               enabled: !turningOff, run: endAndRest),
                ])
                .help("Stop playing leaves the game running")
            }
            .lineLimit(1)
        }
        .fixedSize()
    }

    /// Every control in the row is this pill under hand-made glass. The system glass styles
    /// size a button and a menu differently, so none of them is used here. Every symbol gets the
    /// same slot, so icon-only pills match too; `widest` holds the width of a title that flips, so
    /// Sound On to Off doesn't shift the row.
    private func pill(_ title: String, symbol: String, ink: Color? = nil,
                      widest: String? = nil) -> some View {
        Label {
            ZStack {
                if let widest { Text(widest).hidden() }
                Text(title)
            }
        } icon: {
            Image(systemName: symbol).frame(width: 20)
        }
            // Dims with its neighbours when the window isn't active.
            .foregroundStyle(ink.map(AnyShapeStyle.init) ?? AnyShapeStyle(appearsActive ? .primary : .tertiary))
            .padding(.horizontal, 18)
            #if os(iOS)
            .frame(minHeight: 44)
            #else
            .frame(height: 36)
            #endif
            .contentShape(.capsule)
    }

    /// A pill whose menu is a few commands with icons.
    private func actionMenu(_ title: String, symbol: String, _ actions: [MenuAction]) -> some View {
        #if os(macOS)
        MenuAbove(actions: actions) { pill(title, symbol: symbol) }
            .fixedSize()
            .glassPill()
        #else
        glassMenu(title, symbol: symbol) {
            ForEach(actions.indices, id: \.self) { i in
                Button(actions[i].title, systemImage: actions[i].symbol, action: actions[i].run)
                    .disabled(!actions[i].enabled)
            }
        }
        #endif
    }

    #if os(iOS)
    private func glassMenu(_ title: String, symbol: String, @ViewBuilder items: () -> some View) -> some View {
        Menu(content: items) { pill(title, symbol: symbol) }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .fixedSize()
            .glassPill()
    }
    #endif
}

/// One command in an `actionMenu`.
struct MenuAction {
    let title: String
    let symbol: String
    var enabled = true
    let run: () -> Void
}

#if os(macOS)
/// A button whose menu of commands opens above it. SwiftUI's `Menu` opens downward whenever the
/// screen has room, with no way to ask otherwise; an AppKit menu is popped up from the button's
/// top edge instead. Plain AppKit items, for their icons: an `NSHostingMenu` on macOS 15 leaves
/// out the icons of SwiftUI buttons and labels.
private struct MenuAbove<Label: View>: View {
    let actions: [MenuAction]
    @ViewBuilder let label: Label
    @State private var anchor = Anchor()

    var body: some View {
        Button(action: open) { label }
            .background(AnchorView(anchor: anchor))
    }

    private func open() {
        guard let view = anchor.view else { return }
        let menu = Self.menu(of: actions)
        menu.update()
        let gap: CGFloat = 6
        let top = view.isFlipped ? -gap - menu.size.height : view.bounds.height + gap + menu.size.height
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: top), in: view)
    }

    private static func menu(of actions: [MenuAction]) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        for action in actions {
            let target = Target(action.run)
            let item = NSMenuItem(title: action.title, action: #selector(Target.fire), keyEquivalent: "")
            item.target = target
            item.representedObject = target  // the item keeps its target alive
            item.image = NSImage(systemSymbolName: action.symbol, accessibilityDescription: nil)
            item.isEnabled = action.enabled
            menu.addItem(item)
        }
        return menu
    }

    private final class Target: NSObject {
        let run: () -> Void
        init(_ run: @escaping () -> Void) { self.run = run }
        @objc func fire() { run() }
    }

    /// The button's AppKit view, for placing the menu.
    @MainActor final class Anchor { weak var view: NSView? }

    private struct AnchorView: NSViewRepresentable {
        let anchor: Anchor
        func makeNSView(context: Context) -> NSView {
            let view = NSView()
            anchor.view = view
            return view
        }
        func updateNSView(_ view: NSView, context: Context) { anchor.view = view }
    }
}

#endif

private extension View {
    func glassPill() -> some View {
        buttonStyle(.plain).glass(.regular.interactive(), in: .capsule)
    }
}

/// Everything the engine measures, over the live picture. A dash until the first report lands,
/// so a zero never passes for a reading.
struct StreamReadout: View {
    /// How much fits the window's height.
    enum Detail { case headline, timing, full }

    let consoleName: String
    let playingSince: Date?
    let stats: StreamStats
    let picture: String?
    let status: String
    /// The status line is reporting something that went wrong.
    let failed: Bool
    let pad: Controllers.Pad?
    let detail: Detail
    /// Over the game for Performance Monitor: see-through black, as the Metal HUD panel, not glass.
    var plainBackdrop = false

    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast
    @ScaledMetric(relativeTo: .title) private var headlineSize: CGFloat = 30

    /// Brighter than the system's secondary, which washes out over a bright scene.
    private var labelInk: Color { contrast == .increased ? .white : .white.opacity(0.72) }
    /// The cards sit `inset` inside the panel and round concentrically with it; all text,
    /// carded or not, starts on the same line.
    private static let inset: CGFloat = 14
    private static let panelShape = RoundedRectangle(cornerRadius: SystemCorner.panel, style: .continuous)

    private var measured: Bool { stats.fps > 0 && stats.rttMs.isFinite }

    var body: some View {
        let content = VStack(alignment: .leading, spacing: 0) {
            header
                .padding(.horizontal, Self.inset)
                .padding(.top, 6)

            // The three figures worth reading from the couch.
            HStack(alignment: .top, spacing: 8) {
                headline(String(localized: "Frame rate"), "\(stats.fps)", "fps")
                // The engine reports an unknown round trip as 0.
                headline(String(localized: "Delay"), stats.rttMs > 0 ? number(stats.rttMs, 0) : "–", "ms")
                headline(String(localized: "Data"), number(stats.mbps, 1), String(localized: "Mbps"))
            }
            .padding(.horizontal, Self.inset)
            .padding(.vertical, 16)

            if detail != .headline {
                card { timing }
            }
            if detail == .full {
                card { table }
                    .padding(.top, 8)
            }
        }
        .monospacedDigit()
        .foregroundStyle(.white)
        .padding(Self.inset)
        .frame(maxWidth: 360, alignment: .leading)

        // Glass over the game, solid when the Mac asks for less transparency.
        if reduceTransparency {
            content.background(Color(white: 0.11), in: Self.panelShape)
        } else if plainBackdrop {
            content.background(.black.opacity(0.62), in: Self.panelShape)
        } else {
            // A light smoke tint keeps white text readable over a bright scene without
            // flattening the glass into a dark slab; the game still bends through the rim.
            // Dark set outside the glass, or only the text sees it and the glass stays light.
            content
                .glass(.regular.tint(.black.opacity(0.18)), in: Self.panelShape)
                .environment(\.colorScheme, .dark)
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(consoleName)
                .font(.title2.weight(.semibold))
                .lineLimit(1)
            HStack(alignment: .firstTextBaseline, spacing: 5) {
                if failed {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.yellow)
                        .accessibilityHidden(true)
                }
                Text(status)
                    .foregroundStyle(labelInk)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .font(.callout)
        }
    }

    /// The three measured stages of a frame, compared in one bar. No total: time spent waiting
    /// for the decoder isn't measured, so their sum would read low exactly when things lag.
    private var timing: some View {
        // One hue in three strengths: the order says which is which, left to right.
        let stages: [(name: String, ms: Double, ink: Color)] = [
            (String(localized: "Receive"), stats.receiveMs, .white),
            (String(localized: "Prepare"), stats.decodeMs, .white.opacity(contrast == .increased ? 0.85 : 0.6)),
            (String(localized: "Display"), stats.displayMs, .white.opacity(contrast == .increased ? 0.6 : 0.32)),
        ]
        let total = stages.reduce(0) { $0 + $1.ms }
        return VStack(alignment: .leading, spacing: 10) {
            Text("Time spent on each frame").foregroundStyle(labelInk)
            GeometryReader { geo in
                let gap: CGFloat = 2
                let room = geo.size.width - gap * CGFloat(stages.count - 1)
                HStack(spacing: gap) {
                    if measured, total > 0 {
                        ForEach(stages, id: \.name) { stage in
                            stage.ink.frame(width: max(0, room * stage.ms / total))
                        }
                    }
                }
                .frame(width: geo.size.width, height: geo.size.height, alignment: .leading)
                .background(.white.opacity(0.12))
                .clipShape(.capsule)
            }
            .frame(height: 6)
            .accessibilityHidden(true)
            HStack(alignment: .top, spacing: 8) {
                ForEach(stages, id: \.name) { stage in
                    VStack(alignment: .leading, spacing: 1) {
                        HStack(spacing: 5) {
                            Circle().fill(stage.ink).frame(width: 7, height: 7)
                            Text(stage.name).foregroundStyle(labelInk)
                        }
                        Text(milliseconds(stage.ms)).padding(.leading, 12)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }

    private var table: some View {
        VStack(spacing: 9) {
            row(String(localized: "Picture"), picture ?? "–")
            row(String(localized: "Sent by console"), measured ? "\(stats.fpsNet) fps" : "–")
            if measured, stats.fpsGenerated > 0 {
                row(String(localized: "Made smoother"), "\(stats.fpsGenerated) fps")
            }
            row(String(localized: "Data lost"), measured ? "\(number(stats.lossPct, 1))%" : "–")
            row(String(localized: "Frames not shown"), measured ? stats.framesDropped.formatted() : "–")
            row(String(localized: "Lost on network"), measured ? stats.framesLostNetwork.formatted() : "–")
            row(String(localized: "Arrived late"), measured ? stats.framesLate.formatted() : "–")
            row(String(localized: "Dropped at display"), measured ? stats.framesDroppedDisplay.formatted() : "–")
            if let pad, let level = pad.battery {
                LabeledRow(String(localized: "Controller")) {
                    HStack(spacing: 6) {
                        Image(systemName: BatteryGlyph.name(level: level, charging: pad.charging))
                            .foregroundStyle(BatteryGlyph.isLow(level: level, charging: pad.charging) ? .red : .white)
                            .accessibilityHidden(true)
                        Text(level.formatted(.percent.precision(.fractionLength(0)))
                            + (pad.charging ? ", charging" : ""))
                    }
                }
            }
            if let playingSince {
                LabeledRow(String(localized: "Playing for")) {
                    // A timer takes all the width offered, so it has to be told which side to sit on.
                    Text(playingSince, style: .timer).multilineTextAlignment(.trailing)
                }
            }
        }
    }

    private func card(@ViewBuilder _ content: () -> some View) -> some View {
        content()
            .font(.callout)
            .padding(Self.inset)
            .cardSurface()
    }

    private func headline(_ label: String, _ value: String, _ unit: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label)
                .font(.callout)
                .foregroundStyle(labelInk)
            HStack(alignment: .firstTextBaseline, spacing: 3) {
                Text(measured ? value : "–")
                    .font(.system(size: headlineSize, weight: .semibold, design: .rounded))
                Text(unit)
                    .font(.system(.callout, design: .rounded, weight: .medium))
                    .foregroundStyle(labelInk)
            }
            .lineLimit(1)
            .minimumScaleFactor(0.7)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private func row(_ label: String, _ value: String) -> some View {
        LabeledRow(label) { Text(value) }
    }

    private func number(_ value: Double, _ places: Int) -> String {
        value.formatted(.number.precision(.fractionLength(places)))
    }

    private func milliseconds(_ value: Double) -> String {
        measured ? "\(number(value, 1)) ms" : "–"
    }

    /// Name on the left, reading on the right.
    private struct LabeledRow<Value: View>: View {
        let label: String
        let value: Value
        @Environment(\.colorSchemeContrast) private var contrast

        init(_ label: String, @ViewBuilder value: () -> Value) {
            self.label = label
            self.value = value()
        }

        var body: some View {
            HStack(spacing: 12) {
                Text(label).foregroundStyle(contrast == .increased ? Color.white : Color.white.opacity(0.72))
                value
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            .accessibilityElement(children: .combine)
        }
    }
}

#if os(macOS)
/// The keyboard and mouse layout as the game asks for it: each PS5 button the player's map
/// sends, with the keys and clicks that press it. Games show PS5 prompts ("press Square"), so
/// the button leads and the key follows.
struct KeyGuide: View {
    let map: ButtonMap

    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    private var labelInk: Color { contrast == .increased ? .white : .white.opacity(0.72) }
    private static let panelShape = RoundedRectangle(cornerRadius: SystemCorner.panel, style: .continuous)

    struct Row: Hashable {
        let button: String
        let symbol: String?
        let inputs: String
    }

    /// Stick directions fold into one Move row; buttons nothing presses are left out.
    static func rows(for map: ButtonMap) -> [Row] {
        func inputs(for target: PSButton) -> [String] {
            KeyboardKey.allCases.filter { map[.key($0)] == target }.map(\.title)
                + MouseButton.allCases.filter { map[.mouse($0)] == target }.map(\.title)
        }
        var rows: [Row] = []
        let move = [PSButton.stickUp, .stickLeft, .stickDown, .stickRight].flatMap(inputs)
        if !move.isEmpty { rows.append(Row(button: String(localized: "Move"), symbol: nil, inputs: move.joined(separator: " "))) }
        rows.append(Row(button: String(localized: "Look"), symbol: nil, inputs: String(localized: "Mouse")))
        for target in PSButton.allCases {
            switch target {
            case .off, .stickUp, .stickDown, .stickLeft, .stickRight: continue
            default: break
            }
            let keys = inputs(for: target)
            guard !keys.isEmpty else { continue }
            rows.append(Row(button: target.title, symbol: symbol(target), inputs: keys.joined(separator: ", ")))
        }
        return rows
    }

    /// The face buttons wear their shape, as the game's prompts do.
    private static func symbol(_ button: PSButton) -> String? {
        switch button {
        case .cross: "xmark"
        case .circle: "circle"
        case .square: "square"
        case .triangle: "triangle"
        default: nil
        }
    }

    var body: some View {
        let content = VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Keys")
                    .font(.title2.weight(.semibold))
                Text("Change them in Settings › Buttons")
                    .font(.subheadline)
                    .foregroundStyle(labelInk)
            }
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 5) {
                ForEach(Self.rows(for: map), id: \.self) { row in
                    GridRow {
                        HStack(spacing: 6) {
                            Image(systemName: row.symbol ?? "circle")
                                .font(.caption.weight(.bold))
                                .frame(width: 14)
                                .opacity(row.symbol == nil ? 0 : 1)
                                .accessibilityHidden(true)
                            Text(row.button)
                        }
                        .foregroundStyle(labelInk)
                        Text(row.inputs)
                            .fontWeight(.semibold)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
            .font(.callout)
            Text("Option-Command gives the pointer back")
                .font(.subheadline)
                .foregroundStyle(labelInk)
        }
        .foregroundStyle(.white)
        .lineLimit(1)
        .padding(.horizontal, 28)
        .padding(.top, 20)
        .padding(.bottom, 28)
        .fixedSize()
        // Same glass as the stream figures beside it.
        Group {
            if reduceTransparency {
                content.background(Color(white: 0.11), in: Self.panelShape)
            } else {
                content
                    .glass(.regular.tint(.black.opacity(0.18)), in: Self.panelShape)
                    .environment(\.colorScheme, .dark)
            }
        }
        // Clicks on the panel stay in the menu.
        .contentShape(.rect)
        .onTapGesture {}
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Keys")
    }
}
#endif
