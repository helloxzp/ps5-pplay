import AVFoundation
import SwiftUI

struct StreamView: View {
    let consoleID: Console.ID
    @Environment(Library.self) private var library
    @Environment(Controllers.self) private var controllers
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    @AppStorage(SettingKey.quality) private var quality = StreamQuality.auto
    @AppStorage(SettingKey.hdr) private var hdr = true
    @AppStorage(SettingKey.h264) private var h264 = false
    @AppStorage(SettingKey.frameRate) private var frameRate = 60
    @AppStorage(SettingKey.bitrateManual) private var bitrateManual = false
    @AppStorage(SettingKey.bitrateMbps) private var bitrateMbps = StreamBitrate.defaultMbps
    @AppStorage(SettingKey.sharpen) private var sharpen = SharpenLevel.off
    @AppStorage(SettingKey.generatedFrames) private var generatedFrames = false
    @AppStorage(SettingKey.pictureFit) private var pictureFit = PictureFit.fit
    @AppStorage(SettingKey.microphone) private var microphone = false
    @AppStorage(SettingKey.soundMuted) private var soundMuted = false
    @AppStorage(SettingKey.soundVolume) private var soundVolume = 1.0
    @AppStorage(SettingKey.muteInBackground) private var muteInBackground = false
    @AppStorage(SettingKey.performanceMonitor) private var monitor = PerformanceMonitor.off
    /// The top bar's middle, from the window's top edge: Performance Monitor lines up with it.
    /// A constant, not measured: the bar slides in and out, and the monitor must not follow.
    private let barMidY: CGFloat = 28   // rp-media bar.rs: PLATE_TOP 2 + 52 / 2
    /// PPlayer is the app in front (for Mute When in the Background).
    @State private var appInFront = true
    @State private var session = StreamSession()
    @State private var video = VideoLayer()
    /// Voice chat is part of this session (setting on and the Mac allows the microphone).
    @State private var hasMic = false
    @State private var controlsOwner = UUID()
    /// Couchjet was left from another of its windows (library, Settings, a sheet): coming back
    /// returns there, not to the game.
    @State private var leftFromOtherWindow = false
    /// Until this uptime, a Space switch away from the game undoes itself: the Dock switches
    /// Spaces about 0.2 s after Couchjet handles the click.
    @State private var holdSpaceUntil: TimeInterval = 0
    #if os(macOS)
    /// What the engine was last told, and the wait before telling it the window shows again.
    @State private var videoShown = true
    @State private var showAfterSettle: Task<Void, Never>?
    #endif
    @State private var window: PlatformWindow?
    #if os(macOS)
    /// Keeps the title bar hidden while the game plays (`applyTitleBar`).
    @State private var titleBarWatch = TitleBarWatch()
    /// The window is on its way into or out of full screen (`overlay`).
    @State private var fullScreenMoving = false
    #endif
    @State private var wentFullScreen = false
    @AppStorage(SettingKey.autoFullScreen) private var autoFullScreen = false
    @State private var attempt = 0
    /// The PlayStation Network sign-in sheet, over a failure that asks for it.
    @State private var signingIn = false
    /// The bar over the game. In full screen it makes the window server composite the picture
    /// (about a frame later, and frames replaced before they reach the screen), so it comes up
    /// only for the person: the pointer moving, a tap or click, or the menu closing.
    @State private var chromeVisible = false
    /// Where the pointer was at the last hover report, and when. Hover also reports a pointer
    /// that stayed put while the window changed under it (the app becoming active, back from
    /// Picture in Picture), and that isn't the person reaching for the bar.
    @State private var lastPointer: (at: CGPoint, time: TimeInterval)?
    @State private var hideTask: Task<Void, Never>?
    /// Brought up by holding PS: the bar stays until it is held again.
    @AppStorage(SettingKey.barPinned) private var chromePinned = false
    /// Whether this session asked for HDR, for the HDR switch.
    @State private var askedHDR = false
    /// When the picture first arrived, for the play-time readout.
    @State private var playingSince: Date?
    /// Started with Play Over the Internet; kept for retries and picture changes.
    @State private var overInternet = false
    /// The details popover keeps the bar up; it is its own window, so hovering it moves nothing here.
    @State private var detailsOpen = false
    /// Set, to the name of the new setting, while the stream restarts for a Picture or HDR
    /// change; the game keeps running.
    @State private var switchingTo: String?
    /// The Picture setting this session started with; Settings may change the stored one meanwhile.
    @State private var runningQuality = StreamQuality.auto
    /// The connecting screen has opened into the game since the last connect.
    @State private var arrived = false
    /// The quick menu is over the game (⌘K, the bar's grid button, or the Stream menu).
    @State private var quickMenuOpen = false
    /// A controller came or went, or the network turned bad.
    @State private var toast: Toast?
    /// Smoother motion said once that it can't keep up; the engine keeps retrying on its own,
    /// so saying it again each time would only nag.
    @State private var toldFramegenBehind = false
    /// A network notice the quick menu held back, given once the game is back in view.
    @State private var heldNetNotice: Toast?
    @AppStorage(SettingKey.chimes) private var chimes = true
    /// The game has been up and no disconnect sound has played for it yet.
    @State private var owesGoodbye = false

    #if os(macOS)
    /// Picture in Picture: the game in a small window that floats over other apps.
    @State private var miniWindow = MiniWindow()
    /// The window's refresh, visibility and focus in the log, on change.
    @State private var refreshLog = RefreshLog()
    /// The setting: switching to another app puts the game in Picture in Picture.
    @AppStorage(SettingKey.pictureInPicture) private var autoPiP = false
    #endif
    private var inPiP: Bool {
        #if os(macOS)
        miniWindow.isOn
        #else
        false
        #endif
    }

    /// The bar is over the game.
    private var hudShown: Bool {
        // Pinned, the bar stays up over the quick menu too.
        session.phase == .streaming && !arrivalPending && (!quickMenuOpen || chromePinned) && chromeVisible
            && switchingTo == nil && !inPiP && library.console(consoleID) != nil
    }

    /// Keys and the mouse are playing the game and the pointer is hidden (Mac).
    private var pointerHeld: Bool {
        #if os(macOS)
        controllers.pointerCaptured
        #else
        false
        #endif
    }

    #if os(macOS)
    /// The pointer-release hint was shown in this window.
    @State private var toldPointer = false
    /// What `Controllers` needs to know to hold the pointer over this game (`PointerHold`).
    private var pointerGame: PointerGame {
        PointerGame(playing: session.phase == .streaming && !arrivalPending && switchingTo == nil,
                    small: inPiP, menuOpen: quickMenuOpen)
    }

    private func updatePointer() {
        guard let window else { return }
        let game = pointerGame
        controllers.updatePointer(in: window, playing: game.playing, small: game.small, menuOpen: game.menuOpen)
    }

    /// Once per window, the first time the pointer is taken: how to get it back.
    private func tellPointerRelease() {
        guard !toldPointer, window?.isKeyWindow == true else { return }
        toldPointer = true
        toast = Toast(symbol: "computermouse", text: String(localized: "Press Option-Command to get the pointer back."))
    }

    /// While the game plays, the window's title bar (its glass strip and its three buttons) is
    /// hidden: drawn over the picture, it kept a window from going straight to the display. The
    /// overlay draws the buttons with the bar (`OverlayState.Bar.windowControls`) and the strip
    /// at the top still drags the window (`VideoLayerView`). The small window has its own way.
    private func applyTitleBar() {
        guard let window, !inPiP else { return }
        let own = session.phase == .streaming
        let close = window.standardWindowButton(.closeButton)
        for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            window.standardWindowButton(kind)?.isHidden = own
        }
        // NSTitlebarContainerView, which holds the strip's glass. AppKit shows it again now and
        // then (the window coming to the front, a resize, the input method), so it is watched
        // and hidden again at once; `TitleBarMoments` covers a container AppKit makes anew.
        guard let container = close?.superview?.superview else { return }
        container.isHidden = own
        // At once, in the same transaction: a turn of the run loop later the strip had been on
        // screen for a frame (a flash as the window came back from the Dock).
        titleBarWatch.watch = own ? container.observe(\.isHidden) { view, _ in
            guard !view.isHidden else { return }
            view.isHidden = true
            FileHandle.standardError.write(Data("title bar shown again over the picture: hidden\n".utf8))
        } : nil
    }


    private func clickedGame() {
        guard let window else { return }
        let game = pointerGame
        controllers.clickedGame(in: window, playing: game.playing, small: game.small, menuOpen: game.menuOpen)
    }
    #endif

    #if os(iOS)
    /// The setting: leaving Couchjet mid-game keeps it showing in the system's small window.
    @AppStorage(SettingKey.pictureInPicture) private var padPictureInPicture = false
    /// While the game is up or briefly reconnecting, the engine feeds Picture in Picture.
    private var feedsPictureInPicture: Bool {
        padPictureInPicture && (session.phase == .streaming || session.phase == .reconnecting)
    }
    @AppStorage(SettingKey.touchControls) private var touchControls = true
    private var touchControlsActive: Bool {
        touchControls && controllers.pads.isEmpty && session.phase == .streaming && !arrivalPending
            && !quickMenuOpen && switchingTo == nil
    }
    /// The picture's view size, for the pinch.
    @State private var videoSize = CGSize.zero
    /// The zoom when the pinch began.
    @State private var pinchStart: PictureZoom?
    /// The zoom and the finger's travel when the drag began, or when a pinch last let go of it.
    @State private var panStart: (zoom: PictureZoom, travel: CGSize)?
    /// Pinch to zoom, only while the on-screen controls are away: they take every finger in the
    /// lower corners and both sides of the middle (`TouchPadModel.claims`), so a pinch there
    /// would steer a stick or press a button, and a drag to move about would be a stick too.
    private var zoomAllowed: Bool {
        session.phase == .streaming && !arrivalPending && !touchControlsActive && !quickMenuOpen
            && switchingTo == nil
    }
    #endif
    /// A pinch on top of the fit (iPad and iPhone). Always none on the Mac.
    @State private var zoom = PictureZoom.none

    /// The first picture is in and the connecting screen is still opening onto it.
    private var arrivalPending: Bool { session.phase == .streaming && !arrived }
    private var showsConnecting: Bool {
        session.phase == .waking || session.phase == .connecting || arrivalPending
    }

    /// Frame rate, a reading a second, for the last minute (the Metal-style monitor's graph).
    @State private var fpsHistory: [Int] = []

    /// What rp-media draws into the picture on the Mac: the stream bar and the Metal-style
    /// monitor, so that they sit in the frame rather than over the layer (see `OverlayState`).
    /// The overlay draws the toasts while the game is in the picture; SwiftUI before that.
    private var overlayDrawsToast: Bool {
        #if os(macOS)
        session.phase == .streaming
        #else
        false
        #endif
    }

    private var overlay: OverlayState {
        #if os(macOS)
        // On the way into or out of full screen AppKit scales a snapshot of the window: what the
        // overlay drew grew huge and blurred, so nothing is drawn until the window has arrived.
        guard session.phase == .streaming, !fullScreenMoving else { return OverlayState() }
        var state = OverlayState()
        if let console = library.console(consoleID) {
            var bar = hud(console).overlayBar(shown: hudShown)
            bar.windowControls = true
            OverlaySymbols.ensure(bar.symbols)
            state.bar = bar
        }
        state.monitor = overlayMonitor
        if quickMenuOpen, let console = library.console(consoleID) {
            let quick = overlayQuick(console)
            OverlaySymbols.ensure(quick.symbols)
            state.quick = quick
        }
        if let toast {
            OverlaySymbols.ensure([toast.symbol])
            state.toast = .init(id: toast.id.uuidString, symbol: toast.symbol, text: toast.text, top: quickMenuOpen)
        }
        return state
        #else
        return OverlayState()
        #endif
    }

    #if os(macOS)
    /// Takes the overlay's button presses to `overlayAction`, on the main thread.
    @State private var overlayActions = OverlayActionRouter()
    /// The quick menu's menu rows, run by the id the overlay sends back.
    @State private var overlayRuns = OverlayRuns()
    /// Read again by `Controllers` when the quick menu closes, so a change there takes effect on
    /// Resume.
    @AppStorage(SettingKey.keyboardMouse) private var keyboardMouse = false

    /// The quick menu as the overlay draws it (`QuickMenu` on iPad).
    private func overlayQuick(_ console: Console) -> OverlayState.Quick {
        typealias Pill = OverlayState.Quick.Pill
        let runs = overlayRuns
        runs.removeAll()
        let notice = session.turnOffError
        let status = notice ?? (session.isTurningOff ? String(localized: "Turning off…") : quickMenuStatus)
        var controls = [Pill(id: "resume", title: String(localized: "Resume"), icon: "play.fill", primary: true,
                             help: String(localized: "Back to the game"), lead: 0)]
        let micMuted: Bool? = hasMic ? session.micMuted : nil
        if let micMuted {
            controls.append(Pill(id: "q.mic", title: micMuted ? String(localized: "Mic Off") : String(localized: "Mic On"),
                                 icon: micMuted ? "mic.slash.fill" : "mic.fill", widest: String(localized: "Mic Off"),
                                 help: micMuted ? String(localized: "Your party can’t hear you") : String(localized: "Your party can hear you"),
                                 lead: 24))
        }
        controls.append(Pill(id: "q.sound", title: soundMuted ? String(localized: "Sound Off") : String(localized: "Sound On"),
                             icon: soundMuted ? "speaker.slash.fill" : "speaker.wave.2.fill", widest: String(localized: "Sound Off"),
                             help: soundMuted ? String(localized: "Game sound is muted") : String(localized: "Game sound is playing"),
                             lead: micMuted == nil ? 24 : 8))
        controls.append(Pill(id: "q.keyboard", title: keyboardMouse ? String(localized: "Keyboard On") : String(localized: "Keyboard Off"),
                             icon: "keyboard", widest: String(localized: "Keyboard Off"),
                             help: keyboardMouse
                                 ? String(localized: "Keys and the mouse play the game. Option-Command gives the pointer back.")
                                 : String(localized: "Turn on to play with keys and the mouse")))
        let picture = QuickMenu.pictureMenu(
            quality: runningQuality, setQuality: { quickMenuOpen = false; switchPicture(to: $0) },
            // The presenter never sharpens HDR, so the switch would claim nothing.
            sharpens: window?.onBuiltInDisplay == true && !streamIsHDR,
            bitrate: askedBitrateMbps, setBitrate: { quickMenuOpen = false; switchBitrate(to: $0) },
            hidesHDRSwitch: !(console.model == .ps5 && screenShowsHDR))
        controls.append(Pill(id: "q.picture", title: String(localized: "Picture"), icon: "sparkles.tv",
                             help: String(localized: "Changing quality or HDR pauses the picture for a few seconds. Your game keeps running."),
                             menu: runs.sections(picture, prefix: "run.picture")))
        controls.append(Pill(id: "q.buttons", title: String(localized: "Buttons"), icon: "gamecontroller.fill",
                             help: String(localized: "Press PS, Create or Options on the console"),
                             menu: runs.sections(QuickMenu.buttonsMenu(press: { controllers.tap($0) }), prefix: "run.buttons")))
        controls.append(Pill(id: "q.stop", title: String(localized: "Stop"), icon: "stop.fill",
                             help: String(localized: "Stop playing leaves the game running"),
                             menu: [.init(items: [
                                 .init(id: "end", title: String(localized: "Stop Playing"), icon: "xmark"),
                                 .init(id: "end.rest", title: String(localized: "Stop and Turn Off \(console.name)"), icon: "power",
                                       enabled: !session.isTurningOff),
                             ])],
                             lead: 24))
        // Which key is which PS5 button, to match the game's own prompts.
        let keys = keyboardMouse ? OverlayState.Quick.Keys(
            title: String(localized: "Keys"), subtitle: String(localized: "Change them in Settings › Buttons"),
            rows: KeyGuide.rows(for: controllers.buttonMap(for: .keyboardMouse))
                .map { .init(button: $0.button, icon: $0.symbol, inputs: $0.inputs) },
            footer: String(localized: "Option-Command gives the pointer back")) : nil
        return .init(readout: overlayReadout(status: status, failed: notice != nil, table: true), keys: keys, controls: controls)
    }

    /// A button or menu row of the bar the overlay draws (`HUD.overlayBar`).
    private func overlayAction(_ id: String) {
        switch id {
        // A popover of the bar's keeps it up, as the details popover did.
        case "popover.open": detailsOpen = true
        case "popover.closed": detailsOpen = false
        // The quick menu's: Resume, or a click on the game behind it.
        case "resume": if quickMenuOpen { toggleQuickMenu() }
        case "q.mic": toggleMic()
        case "q.sound": soundMuted.toggle()
        case "q.keyboard": keyboardMouse.toggle()
        // The window's buttons, drawn by the overlay in place of its own (`applyTitleBar`).
        case "win.close": window?.performClose(nil)
        case "win.minimize": window?.miniaturize(nil)
        case "win.fullscreen": window?.toggleFullScreen(nil)
        case _ where overlayRuns.run(id): break
        case "mic": toggleMic()
        case "sound", "mute": soundMuted.toggle()
        case "ps": controllers.tap(Controllers.psBit)
        case "menu": toggleQuickMenu()
        case "pip": pipAction?()
        case "pin": togglePin()
        case "end", "end.stop": dismiss()
        case "end.rest": endAndRest()
        default:
            let parts = id.split(separator: ".", maxSplits: 1).map(String.init)
            guard parts.count == 2 else { return }
            if parts[0] == "volume", let step = Int(parts[1]), GameVolume.steps.indices.contains(step) {
                soundVolume = GameVolume.steps[step]
            } else if parts[0] == "quality", let quality = StreamQuality(rawValue: parts[1]) {
                switchPicture(to: quality)
            }
        }
    }
    #endif

    private var videoLayerView: some View {
        #if os(macOS)
        VideoLayerView(video: video, sharpen: sharpen, generatedFrames: generatedFrames,
                       fit: inPiP ? .fit : pictureFit, zoom: zoom, overlay: overlay.json,
                       onClick: {
                           // A click on the game (not the bar over it) takes the pointer again
                           // when keys and mouse play; otherwise it shows or hides the bar.
                           guard pointerGame.playing, !pointerGame.small, !pointerGame.menuOpen, !pointerHeld else { return }
                           clickedGame()
                           if !keyboardMouse { toggleChrome() }
                       },
                       // The quick menu, unless the mouse plays the game (its right button
                       // is the pad's then).
                       onRightClick: { if !pointerHeld { toggleQuickMenu() } })
            .onAppear {
                overlayActions.handler = { id, _ in overlayAction(id) }
                overlaySetActions(actions: overlayActions)
            }
            .onChange(of: session.phase) { applyTitleBar() }
            .modifier(TitleBarMoments(window: window, apply: applyTitleBar))
            .modifier(FullScreenMoves(window: window, moving: $fullScreenMoving))
            // After MiniWindow, which shows the window's buttons again as the small window ends.
            .onChange(of: inPiP) { DispatchQueue.main.async { applyTitleBar() } }
        #else
        VideoLayerView(video: video, sharpen: sharpen, generatedFrames: generatedFrames,
                       fit: inPiP ? .fit : pictureFit, zoom: zoom, overlay: overlay.json)
        #endif
    }

    /// The bar over the game, for `console`.
    private func hud(_ console: Console) -> HUD {
        HUD(stats: session.stats, netCheck: session.netCheck, route: session.route, consoleName: console.name, turningOff: session.isTurningOff,
            notice: session.turnOffError, showDetails: $detailsOpen,
            picture: session.format?.summary ?? "–",
            quality: runningQuality, setQuality: switchPicture, pad: controllers.primary, playingSince: playingSince,
            micMuted: hasMic ? session.micMuted : nil,
            toggleMic: toggleMic, soundMuted: soundMuted, volume: $soundVolume,
            toggleSound: { soundMuted.toggle() }, pressPS: { controllers.tap(Controllers.psBit) },
            openMenu: toggleQuickMenu, pictureInPicture: pipAction,
            pinned: chromePinned, togglePin: togglePin, end: { dismiss() },
            endAndRest: endAndRest)
    }

    /// Performance Monitor in the style chosen, as the overlay draws it (`performanceMonitor` is
    /// the SwiftUI one, for iPad).
    private var overlayMonitor: OverlayState.Monitor? {
        // Out of the quick menu's way, and not in the small window.
        guard !quickMenuOpen, !inPiP else { return nil }
        let stats = session.stats
        let number = { (value: Double, places: Int) in value.formatted(.number.precision(.fractionLength(places))) }
        switch monitor {
        case .off: return nil
        case .metalHUD: return metalMonitor
        case .minimal:
            return .minimal(mid: barMidY,
                            text: "\(stats.fps) fps · \(Int(stats.rttMs.rounded())) ms · \(number(stats.mbps, 1)) Mbps")
        case .detailed:
            var readout = overlayReadout(status: quickMenuStatus, failed: false, table: false)
            readout.top = max(barMidY - 22, 8)
            return .detailed(readout: readout)
        }
    }

    /// `StreamReadout`'s words and figures, as the overlay draws it; with its table when `table`.
    private func overlayReadout(status: String, failed: Bool, table: Bool) -> OverlayState.Readout {
        let stats = session.stats
        let measured = stats.fps > 0 && stats.rttMs.isFinite
        let number = { (value: Double, places: Int) in value.formatted(.number.precision(.fractionLength(places))) }
        let value = { (text: String) in measured ? text : "–" }
        let stage = { (name: String, ms: Double) in
            OverlayState.Readout.Stage(name: name, ms: measured ? ms : 0, text: value("\(number(ms, 1)) ms"))
        }
        var readout = OverlayState.Readout(
            top: 0,
            title: library.console(consoleID)?.name ?? "",
            status: status,
            failed: failed,
            headlines: [
                [String(localized: "Frame rate"), value("\(stats.fps)"), "fps"],
                // The engine reports an unknown round trip as 0.
                [String(localized: "Delay"), stats.rttMs > 0 ? value(number(stats.rttMs, 0)) : "–", "ms"],
                [String(localized: "Data"), value(number(stats.mbps, 1)), String(localized: "Mbps")],
            ],
            timing: String(localized: "Time spent on each frame"),
            stages: [
                stage(String(localized: "Receive"), stats.receiveMs),
                stage(String(localized: "Prepare"), stats.decodeMs),
                stage(String(localized: "Display"), stats.displayMs),
            ])
        guard table else { return readout }
        typealias Row = OverlayState.Readout.TableRow
        var rows = [
            Row(label: String(localized: "Picture"), value: session.format?.summary ?? "–"),
            Row(label: String(localized: "Sent by console"), value: value("\(stats.fpsNet) fps")),
        ]
        if measured, stats.fpsGenerated > 0 {
            rows.append(Row(label: String(localized: "Made smoother"), value: "\(stats.fpsGenerated) fps"))
        }
        rows += [
            Row(label: String(localized: "Data lost"), value: value("\(number(stats.lossPct, 1))%")),
            Row(label: String(localized: "Frames not shown"), value: value(stats.framesDropped.formatted())),
            Row(label: String(localized: "Lost on network"), value: value(stats.framesLostNetwork.formatted())),
            Row(label: String(localized: "Arrived late"), value: value(stats.framesLate.formatted())),
            Row(label: String(localized: "Dropped at display"), value: value(stats.framesDroppedDisplay.formatted())),
        ]
        if let pad = controllers.primary, let level = pad.battery {
            rows.append(Row(label: String(localized: "Controller"),
                            value: level.formatted(.percent.precision(.fractionLength(0))) + (pad.charging ? ", charging" : ""),
                            icon: BatteryGlyph.name(level: level, charging: pad.charging),
                            alert: BatteryGlyph.isLow(level: level, charging: pad.charging)))
        }
        if let playingSince {
            rows.append(Row(label: String(localized: "Playing for"), value: playingTime(since: playingSince)))
        }
        readout.table = rows
        return readout
    }

    /// The Metal-style monitor.
    private var metalMonitor: OverlayState.Monitor? {
        let stats = session.stats
        let rows: [[String]] = [
            [String(localized: "Picture"), session.format?.summary ?? "–"],
            [String(localized: "Network"), "\(stats.fpsNet) fps · \(stats.mbps.formatted(.number.precision(.fractionLength(1)))) Mbps"],
            [String(localized: "RTT"), String(format: "%.1f ms", stats.rttMs)],
            [String(localized: "Receive"), String(format: "%.1f ms", stats.receiveMs)],
            [String(localized: "Decode"), String(format: "%.1f ms", stats.decodeMs)],
            [String(localized: "Display"), String(format: "%.1f ms", stats.displayMs)],
            [String(localized: "Dropped"), "\(stats.framesDropped) · \(String(localized: "late")) \(stats.framesLate)"],
            [String(localized: "Loss"), String(format: "%.1f%%", stats.lossPct)],
        ]
        let frame = stats.fps > 0 ? String(format: "%.2f ms", 1000 / Double(stats.fps)) : "– ms"
        return .metal(top: max(barMidY - 22, 8), fps: stats.fps, frame: frame, graph: fpsHistory, rows: rows)
    }

    /// Performance Monitor, its middle on the bar's (`barMidY`) whether the bar is up or not.
    @ViewBuilder private func performanceMonitor(_ console: Console) -> some View {
        let stats = session.stats
        Group {
            switch monitor {
            case .minimal:
                Text(verbatim: "\(stats.fps) fps · \(Int(stats.rttMs.rounded())) ms · \(stats.mbps.formatted(.number.precision(.fractionLength(1)))) Mbps")
                    .font(.caption.monospacedDigit())
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(.black.opacity(0.6), in: .capsule)
                    .frame(height: barMidY * 2)
            case .detailed:
                StreamReadout(consoleName: console.name, playingSince: playingSince, stats: stats,
                              picture: session.format?.summary, status: quickMenuStatus, failed: false,
                              pad: controllers.primary, detail: .timing, plainBackdrop: true)
                    .frame(width: 360)
                    .scaleEffect(0.8, anchor: .topTrailing)
                    .padding(.top, max(barMidY - 22, 8))
            case .metalHUD:
                #if os(macOS)
                EmptyView() // drawn into the picture (`overlay`)
                #else
                MetalStyleHUD(stats: stats, picture: session.format?.summary)
                    .padding(.top, max(barMidY - 22, 8))
                #endif
            case .off:
                EmptyView()
            }
        }
        .padding(.trailing, 12)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
        .ignoresSafeArea()
        .allowsHitTesting(false)
    }

    private var quickMenuStatus: String {
        let parts: [String?] = [connectionStatus(session.netCheck, rttMs: session.stats.rttMs), session.route?.title]
        return parts.compactMap { $0 }.joined(separator: " · ")
    }

    /// The picture and whatever covers it; `body` adds the bars, sheets and handlers.
    @ViewBuilder
    private func stage(_ console: Console?) -> some View {
        ZStack {
            Color.black.ignoresSafeArea()
            // Always present, so the engine's layer is sized before the first frame.
            // Picture in Picture shows the whole picture: the Mac's small window is 16:9 anyway,
            // and the iPad's has a layer of its own (`PictureInPicture`).
            videoLayerView
                .ignoresSafeArea()
                .onChange(of: session.stats, initial: true) { _, s in fpsHistory = Array((fpsHistory + [s.fps]).suffix(60)) }
                // A new fit starts unzoomed.
                .onChange(of: pictureFit) { zoom = .none }
            #if os(iOS)
                .onGeometryChange(for: CGSize.self) { $0.size } action: { videoSize = $0 }
                // The on-screen controls can't zoom: they start from the whole fit.
                .onChange(of: touchControlsActive) { _, on in if on { zoom = .none } }
                .onChange(of: videoSize) { _, size in zoom = PictureGeometry.clamped(zoom, in: size, fit: pictureFit) }
                // A gesture cut off when the zoom surface goes away never ends, so drop its start.
                .onChange(of: zoomAllowed) { pinchStart = nil; panStart = nil }
            #endif
            #if os(iOS)
            if zoomAllowed {
                zoomSurface.ignoresSafeArea()
            }
            #endif

            if let console {
                // Outside the switch, so the first frame doesn't swap it for another view: it stays
                // up and opens into the game.
                if showsConnecting {
                    ConnectingView(console: console, step: connectingStep(console),
                                   waking: session.phase == .waking, arriving: arrivalPending,
                                   arrived: finishArrival, cancel: { dismiss() })
                        .transition(.opacity)
                }
                Group {
                    switch session.phase {
                    case .streaming, .waking, .connecting:
                        EmptyView()
                    case .reconnecting:
                        if switchingTo == nil { Reconnecting().ignoresSafeArea() }
                    case .failed(let title, let message):
                        failure(title: title, message: message, retryTitle: String(localized: "Try Again"))
                    case .ended:
                        failure(title: String(localized: "Disconnected"), message: String(localized: "The connection to \(console.name) ended."),
                                retryTitle: String(localized: "Reconnect"))
                    }
                }
                .transition(.opacity)
            }
            // Over the game until the new picture arrives (the restart reports as reconnecting).
            if let switchingTo, session.phase == .streaming || session.phase == .reconnecting {
                SwitchingPicture(to: switchingTo)
                    .transition(.asymmetric(
                        insertion: .opacity.animation(.easeOut(duration: 0.3)),
                        // The picture is back: get out of its way quickly.
                        removal: .opacity.animation(.easeOut(duration: 0.25))))
            }
            #if !os(macOS) // drawn into the picture on the Mac (`overlayMonitor`)
            // Performance Monitor: over the game, out of the quick menu's way.
            if session.phase == .streaming, !quickMenuOpen, !inPiP, let console {
                performanceMonitor(console)
            }
            #endif
            #if os(macOS)
            // Drawn into the picture (`overlayQuick`); Esc still closes it.
            if quickMenuOpen {
                Button("Back to the game", action: toggleQuickMenu)
                    .keyboardShortcut(.cancelAction)
                    .opacity(0)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
            #else
            if quickMenuOpen, let console {
                QuickMenu(consoleName: console.name, playingSince: playingSince,
                          stats: session.stats, picture: session.format?.summary,
                          status: quickMenuStatus,
                          pad: controllers.primary, micMuted: hasMic ? session.micMuted : nil,
                          soundMuted: soundMuted, quality: runningQuality,
                          hdr: console.model == .ps5 && screenShowsHDR ? askedHDR : nil,
                          // The presenter never sharpens HDR, so the switch would claim nothing.
                          sharpens: window?.onBuiltInDisplay == true && !streamIsHDR,
                          turningOff: session.isTurningOff,
                          notice: session.turnOffError,
                          setQuality: { quickMenuOpen = false; switchPicture(to: $0) },
                          bitrateMbps: askedBitrateMbps,
                          setBitrate: { quickMenuOpen = false; switchBitrate(to: $0) },
                          press: { controllers.tap($0) },
                          toggleMic: toggleMic, toggleSound: { soundMuted.toggle() },
                          resume: toggleQuickMenu, end: { dismiss() }, endAndRest: endAndRest)
                    // Rises a little into focus; leaving, it only fades.
                    .transition(.rise(reduceMotion: reduceMotion))
            }
            #endif
        }
    }

    var body: some View {
        let console = library.console(consoleID)
        lifecycle(overlays(console), console: console)
    }

    /// The stage with its bars, notices, sheets and animations.
    private func overlays(_ console: Console?) -> some View {
        stage(console)
        #if os(iOS)
        // No controller: the game gets on-screen controls, under the bar and the notices.
        .overlay { TouchControls(active: touchControlsActive, end: { dismiss() }) }
        #endif
        // Long enough to read the Wi-Fi advice, which used to hold the bar up for 6 s.
        // The quick menu's controls own the bottom edge.
        // On the Mac the overlay draws it, so nothing sits over the picture (`overlay`).
        .toast($toast, edge: quickMenuOpen ? .top : .bottom, for: .seconds(5), drawn: !overlayDrawsToast)
        // Over the connecting screen; goes away when the game starts, the session ends or fails,
        // or the window closes. Cancel ends the session like Stop Playing.
        .sheet(isPresented: Binding(get: { session.passcode != nil }, set: { _ in })) {
            PasscodeSheet(consoleName: console?.name ?? String(localized: "your PlayStation"),
                          prompt: session.passcode ?? .checking,
                          submit: { session.submitPasscode($0, console: consoleID, library: library) },
                          cancel: {
                              // The session ends even if the window stays (a sheet attached).
                              session.end()
                              dismiss()
                          })
        }
        #if !os(macOS) // the Mac's bar, its details and menus are drawn into the picture (`overlay`)
        .overlay(alignment: .top) {
            if hudShown, let console {
                hud(console)
                    .padding(.top, 14)
                    .barOverTitleBar()
                    .transition(reduceMotion ? .opacity : .move(edge: .top).combined(with: .opacity))
            }
        }
        #endif
        .pipControls(inPiP: inPiP,
                      showing: inPiP && chromeVisible && session.phase == .streaming && !quickMenuOpen,
                      expand: togglePiP, minimize: minimizePiP, end: { dismiss() })
        .animation(.smooth(duration: 0.35), value: session.phase)
        .animation(.smooth(duration: 0.3), value: chromeVisible)
        // Its glass over the picture costs a frame in full screen: the log says when it's up.
        .onChange(of: hudShown) { _, shown in streamLog.info("hud: \(shown ? "shown" : "hidden", privacy: .public)") }
        // Opened from a key or the PS button many times a session: quick, with a short rise.
        .animation(Motion.swap, value: quickMenuOpen)
        .onChange(of: inPiP) { _, small in if small { quickMenuOpen = false } }
        // Mid-game, a controller dying or waking is worth a word; it never covers the bar.
        .onChange(of: controllers.pads) { old, new in
            guard session.phase == .streaming else { return }
            toast = Toast.padChange(old: old, new: new) ?? toast
        }
        .onChange(of: detailsOpen) { _, open in
            // Closed because the bar was just hidden: leave it hidden.
            if open { hideTask?.cancel(); chromeVisible = true } else if switchingTo == nil, chromeVisible { revealChrome() }
        }
        .navigationTitle(console?.name ?? String(localized: "Game"))
        .onContinuousHover { phase in
            // A held pointer still reports hovering as the mouse looks around; the bar stays down.
            guard case .active(let at) = phase, !pointerHeld, pointerMoved(at) else { return }
            #if os(macOS)
            // A click brings the bar (`videoLayerView`); the pointer on it keeps it up.
            if chromeVisible, overlayWantsPointer() { revealChrome() }
            #else
            revealChrome()
            #endif
        }
        #if os(iOS)
        // No pointer to move: a tap brings the bar back. Home bar and status bar stay out of the game.
        .contentShape(Rectangle())
        .onTapGesture { if session.phase == .streaming { revealChrome() } }
        .statusBarHidden(session.phase == .streaming)
        .persistentSystemOverlays(session.phase == .streaming ? .hidden : .automatic)
        #endif
    }

    /// What the view does as the window, the session and the app change.
    private func lifecycle(_ content: some View, console: Console?) -> some View {
        content
        .background(WindowReader(window: $window))
        .onChange(of: window) { _, window in
            #if os(macOS)
            // A new game comes to the front. Under Quick Launch the library left before the
            // app was brought forward, and nothing else would: the game waited behind for a
            // click on the Dock.
            if window != nil { showWindow(retry: false) }
            #endif
            // The window's first didBecomeKey can come before it is known here.
            if window?.isKeyWindow == true { library.activeStream = controlsOwner }
            if session.phase == .streaming { enterFullScreen() }
            #if os(macOS)
            applyTitleBar()
            #endif
        }
        // Bad Wi-Fi or a VPN in the way gets a small notice at the bottom, and a VPN is named
        // even on a great link. Any other advice waits in the bar's status for the person to
        // bring the bar up: the bar over the game costs the picture a frame.
        .onChange(of: session.netCheck) { _, check in
            guard let check, session.phase == .streaming else { return }
            if check.fix == .turnOffVpn || check.grade == .poor {
                let symbol = check.fix == .turnOffVpn ? "network.badge.shield.half.filled" : "wifi.exclamationmark"
                // Fewer pixels help with lost data and jitter, not with a slow answer.
                let suggestLight = [.wifiBusy, .droppingData, .uneven].contains(check.fix) && runningQuality != .light
                let text = check.advice + (suggestLight ? String(localized: " Or set Picture to \(StreamQuality.light.title).") : "")
                let notice = Toast(symbol: symbol, text: text)
                // The quick menu shows the advice too, but it may be closed before it's read:
                // the notice waits and comes up when the menu closes.
                if quickMenuOpen { heldNetNotice = notice } else { toast = notice }
            } else {
                heldNetNotice = nil   // a newer, better verdict replaces one still waiting
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: AppActivity.didBecomeActive)) { _ in appInFront = true }
        .onReceive(NotificationCenter.default.publisher(for: AppActivity.didResignActive)) { _ in appInFront = false }
        // The flag can stay set for good on a slow device, so a notice held back by the quick menu
        // or a reconnect is given once the game is back in view.
        .onChange(of: session.stats.framegenBehind) { tellFramegenBehind() }
        .onChange(of: hdr) { _, on in followHDRSetting(on) }
        .onChange(of: quickMenuOpen) { _, open in
            guard !open else { return }
            // One notice at a time: the held network one first; Smoother motion's stays untold
            // and comes at the next chance.
            if let notice = heldNetNotice, session.phase == .streaming {
                heldNetNotice = nil
                toast = notice
            } else {
                tellFramegenBehind()
            }
        }
        .onChange(of: session.phase) { _, phase in
            if phase == .streaming {
                // Back in the game, the bar stays down until the person asks for it (unless pinned).
                hideTask?.cancel()
                chromeVisible = chromePinned
                enterFullScreen()
                tellFramegenBehind()
            } else if phase != .reconnecting {
                controllers.resetFeedback()
            }
        }
        // Start once the window is known, so the request matches the screen this window is on.
        .task(id: StartKey(attempt: attempt, hasWindow: window != nil)) {
            guard window != nil, let console = library.console(consoleID) else { return }
            session.onFeedback = { [controllers] in controllers.apply($0) }
            let options = options(for: console)
            hasMic = options.microphone && AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
            askedHDR = options.hdr
            runningQuality = ConsoleProfile.load(console.id).quality ?? quality
            await session.run(console, options: options, library: library)
        }
        .onChange(of: console == nil) { _, gone in if gone { dismiss() } }
        #if os(macOS)
        // Hidden: another Space in front, minimized, or fully covered.
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didChangeOcclusionStateNotification)) { note in
            if (note.object as? NSWindow) === window { updateVisibility() }
        }
        #endif
        .onChange(of: scenePhase) { _, phase in
            updateVisibility()
            #if os(iOS)
            if phase == .background { endInBackground() }
            if phase == .active { video.pip.returnToApp() }
            #endif
        }
        .onChange(of: session.phase) { _, phase in
            updateVisibility()
            // A fresh connection earns a fresh arrival; coming back from Reconnecting doesn't,
            // even when the link dropped mid-arrival.
            if phase == .waking || phase == .connecting { arrived = false }
            if phase == .reconnecting { arrived = true }
            if phase != .streaming { quickMenuOpen = false }
            // A fresh connect chimes; a Picture switch or a brief reconnect mid-game stays quiet.
            if phase == .streaming {
                if !arrived, switchingTo == nil { chime(.connect) }
                owesGoodbye = true
            }
            switch phase {
            case .ended, .failed:
                sayGoodbye()
                // The failure screen and its buttons need the full window; full screen only if
                // Couchjet is in front, or it would pull the person out of their other app.
                stopPiP(toFullScreen: AppActivity.isActive)
            default: break
            }
            if phase == .streaming, playingSince == nil { playingSince = .now }
            // The new session landed (or failed and says so): drop the switching screen.
            switch phase {
            case .streaming, .ended, .failed: if switchingTo != nil { withAnimation { switchingTo = nil } }
            default: break
            }
        }
        // The Stream menu (⌘., ⇧⌘., ⇧⌘M, ⌃⌘M) reaches this stream from any window.
        // During a switch the stream is restarting: the Stream menu must not offer Turn Off or Mute.
        .onChange(of: ControlsState(phase: switchingTo != nil ? .connecting : session.phase, turningOff: session.isTurningOff,
                                    micMuted: hasMic ? session.micMuted : nil, soundMuted: soundMuted,
                                    name: console?.name, pip: inPiP),
                  initial: true) { _, state in publishControls(state) }
        // Sound is set at start (StreamOptions); this re-applies it at the first picture and on
        // every change while streaming.
        .onChange(of: SoundState(streaming: session.phase == .streaming,
                                 muted: soundMuted || (muteInBackground && !appInFront), volume: soundVolume)) { _, state in
            guard state.streaming else { return }
            session.setGameSound(muted: state.muted, volume: state.volume, console: consoleID, library: library)
        }
        #if os(macOS)
        // Keys and the mouse play the game once it is up and full size; the quick menu, Picture
        // in Picture, a reconnect or the end gives the pointer back. Coming back from another
        // window or app takes a click on the game.
        .modifier(PointerWatch(game: pointerGame, window: window, held: controllers.pointerCaptured,
                               update: updatePointer, heldNow: tellPointerRelease))
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didBecomeKeyNotification)) { note in
            guard (note.object as? NSWindow) === window else { return }
            library.activeStream = controlsOwner
            // This game's window is now the one keys and the mouse would play.
            updatePointer()
        }
        // Switching back to Couchjet (⌘Tab, Unhide) returns to the game, even from another Space.
        // A Dock click on Couchjet is handled in AppDelegate.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.willHideNotification)) { _ in
            leftFromOtherWindow = NSApp.keyWindow.map { $0 !== window } ?? false
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.willResignActiveNotification)) { _ in
            if !NSApp.isHidden { leftFromOtherWindow = NSApp.keyWindow.map { $0 !== window } ?? false }
        }
        .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.activeSpaceDidChangeNotification)) { _ in
            guard session.phase.isLive, let window else { return }
            streamLog.info("space changed: game onActiveSpace=\(window.isOnActiveSpace, privacy: .public) key=\(window.isKeyWindow, privacy: .public)")
            guard ProcessInfo.processInfo.systemUptime < holdSpaceUntil, NSApp.isActive,
                  !window.isOnActiveSpace, !LastClick.recentlyHit(otherThan: window) else { return }
            holdSpaceUntil = 0
            showWindow(retry: false)
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in
            autoStartPiP()
            refreshLog.watch(window)
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didUnhideNotification)) { _ in bringBack() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            returnFromPiP()
            bringBack()
            refreshLog.watch(window)
        }
        #else
        .onReceive(NotificationCenter.default.publisher(for: UIWindow.didBecomeKeyNotification)) { note in
            if (note.object as? UIWindow) === window { library.activeStream = controlsOwner }
        }
        .onChange(of: feedsPictureInPicture, initial: true) { _, on in video.pip.setEnabled(on) }
        #endif
        .onAppear {
            #if os(macOS)
            LastClick.install()
            // The pad plays in the background while any game is small, however it got small or
            // stopped being so (a full-screen exit that never finished gives up on its own).
            miniWindow.onChange = { [controllers, controlsOwner] on in
                controllers.updatePlaysInBackground(window: controlsOwner, inPictureInPicture: on)
            }
            #endif
            controllers.streamWindows += 1
            overInternet = library.takeInternetRequest(consoleID)
            #if os(iOS)
            // Closed from the small window while in another app: nobody sees the game, and a
            // session left running holds the console.
            video.pip.closedInBackground = { [session] in Self.endHoldingOn(session) }
            OrientationLock.landscape(true)
            #endif
        }
        .onDisappear {
            // Stop Playing, Turn Off or a closed window. Quitting Couchjet stays silent.
            sayGoodbye()
            library.streamControlsByWindow[controlsOwner] = nil
            if library.activeStream == controlsOwner { library.activeStream = nil }
            hideTask?.cancel()
            controllers.streamWindows -= 1
            controllers.resetFeedback()
            #if os(macOS)
            library.showLibraryWindow()
            controllers.releasePointer(from: window)
            refreshLog.end()
            // MiniWindow puts the window back as it closes; the pad stays in the background only
            // for another game still in Picture in Picture.
            controllers.updatePlaysInBackground(window: controlsOwner, inPictureInPicture: false)
            #else
            video.pip.setEnabled(false)
            OrientationLock.landscape(false)
            #endif
        }
    }

    /// What the connecting screen says is happening. Over the internet there are two steps
    /// before connecting: PlayStation Network is asked, then a way to the console is found.
    private func connectingStep(_ console: Console) -> String {
        if session.phase == .waking { return String(localized: "Waking up…") }
        switch session.reaching {
        case .askingPSN: return String(localized: "Asking PlayStation Network…")
        case .findingPath: return String(localized: "Finding a path to your \(console.model.rawValue)…")
        case nil: return String(localized: "Connecting…")
        }
    }

    /// The pad reaches its buttons (`Controllers` hands it to the UI once the stream isn't live);
    /// Circle closes.
    private func failure(title: String, message: String, retryTitle: String) -> some View {
        // PlayStation Network wants a new sign-in: trying again can't work before that. The
        // sheet opens here, over the failure (the library's own is in another window on the Mac
        // and under this cover on iPad), and a sign-in that works tries again by itself.
        let primary = session.needsSignIn
            ? ScreenAction(title: String(localized: "Sign In…"), shortcut: .defaultAction) { signingIn = true }
            : ScreenAction(title: retryTitle, shortcut: .defaultAction) { attempt += 1 }
        // A game that ran says how it went: the delay, the drops and the likely cause.
        let game = session.summary.isWorthShowing ? session.summary : nil
        return MessageScreen(
            title: title, message: ([message, game?.line, game?.cause].compactMap { $0 }).joined(separator: "\n"), primary: primary,
            secondary: ScreenAction(title: String(localized: "Close"), shortcut: .cancelAction) { dismiss() },
            note: session.needsSignIn ? nil : VPN.notice(vpnOn: VPN.shared.isOn, situation: .connectFailed))
            .padFocusScope(.sheet) { dismiss() }
            .sheet(isPresented: $signingIn) {
                PSNSignInSheet {
                    Task {
                        await library.signedInSettled()
                        attempt += 1
                    }
                }
            }
    }

    private func publishControls(_ state: ControlsState) {
        library.streamControlsByWindow[controlsOwner] = StreamControls(
            console: consoleID,
            isLive: state.phase.isLive,
            isPlaying: state.phase == .streaming,
            show: { showWindow(retry: true) },
            canEnd: !state.turningOff,
            canTurnOff: state.phase == .streaming && !state.turningOff,
            consoleName: state.name ?? String(localized: "Console"),
            micMuted: state.phase == .streaming ? state.micMuted : nil,
            end: { dismiss() }, endAndRest: endAndRest, toggleMic: toggleMic,
            toggleSound: { soundMuted.toggle() }, soundMuted: state.soundMuted,
            canQuickMenu: state.phase == .streaming, toggleQuickMenu: toggleQuickMenu,
            toggleBar: toggleBar,
            canPictureInPicture: canPiP && state.phase == .streaming, inPictureInPicture: state.pip,
            togglePictureInPicture: togglePiP)
    }

    /// A full-screen stream lives in its own Space; after a switch away, AppKit brings back only
    /// windows on the current Space. While the game is live, put it back in front and make it
    /// key, unless Couchjet was left from another of its windows or the person clicked one to come
    /// back. With several streams, only the one last in front returns.
    #if os(macOS)
    private func bringBack() {
        guard !leftFromOtherWindow else { return }
        // Give an activating click on another Couchjet window time to arrive. Dock clicks and
        // ⌘Tab never reach Couchjet as clicks, so they bring the game back. Checked after the
        // wait: the activation may have opened or keyed another stream.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
            guard session.phase.isLive,
                  library.activeStream == nil || library.activeStream == controlsOwner,
                  let window, window.styleMask.contains(.fullScreen), !window.isKeyWindow,
                  !LastClick.recentlyHit(otherThan: window) else { return }
            streamLog.info("activate: returning to the game")
            showWindow(retry: true)
        }
    }

    /// Switching to another app while the game is in front puts it in Picture in Picture, when
    /// the setting is on. Hiding Couchjet (⌘H) or leaving from another of its windows doesn't.
    private func autoStartPiP() {
        guard autoPiP, !miniWindow.isOn, canPiP, !leftFromOtherWindow, !NSApp.isHidden,
              let window, !window.isMiniaturized else { return }
        streamLog.info("resign: game to picture in picture")
        startPiP(window, automatic: true)
    }

    /// Back in Couchjet from the Dock or ⌘Tab: a game that went small on its own comes back to
    /// full size. A click on the small window (or another Couchjet window) leaves it small.
    private func returnFromPiP() {
        guard miniWindow.isAutomatic else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
            guard miniWindow.isAutomatic, !LastClick.recentlyHit() else { return }
            stopPiP()
            window?.makeKeyAndOrderFront(nil)
        }
    }

    private func startPiP(_ window: NSWindow, automatic: Bool = false) {
        detailsOpen = false
        quickMenuOpen = false
        miniWindow.enter(window, automatic: automatic)
    }
    #endif

    /// The Mac's small window (`MiniWindow`) can open once the game is up and not mid-switch.
    /// iPad's Picture in Picture (`PictureInPicture`) opens by itself on leaving the app.
    private var canPiP: Bool {
        #if os(macOS)
        session.phase == .streaming && !arrivalPending && switchingTo == nil
        #else
        false
        #endif
    }

    /// For the bar's Picture in Picture button.
    private var pipAction: (() -> Void)? {
        guard canPiP else { return nil }
        return { togglePiP() }
    }

    /// The Game menu's Picture in Picture, the bar's button, and a double-click on the small window.
    private func togglePiP() {
        #if os(macOS)
        guard let window else { return }
        if miniWindow.isOn {
            stopPiP()
        } else if canPiP {
            startPiP(window)
        }
        #endif
    }

    /// Into the Dock, still playing: the picture stops drawing while hidden (`isMiniaturized`
    /// counts as not visible) and the sound plays on. The Dock icon brings it back.
    private func minimizePiP() {
        #if os(macOS)
        window?.miniaturize(nil)
        #endif
    }

    private func stopPiP(toFullScreen: Bool = true) {
        #if os(macOS)
        guard miniWindow.isOn, let window else { return }
        miniWindow.leave(window, toFullScreen: toFullScreen)
        #endif
    }



    /// Front and key, from any Space. The Dock or Mission Control may still be switching Spaces
    /// when this runs, so it checks once more after the switch would have finished.
    private func showWindow(retry: Bool) {
        #if os(macOS)
        guard let window else {
            streamLog.info("show: no window")
            return
        }
        if window.isMiniaturized { window.deminiaturize(nil) }
        NSApp.activate()
        window.makeKeyAndOrderFront(nil)
        streamLog.info("show: key=\(window.isKeyWindow, privacy: .public) onActiveSpace=\(window.isOnActiveSpace, privacy: .public)")
        guard retry else { return }
        holdSpaceUntil = ProcessInfo.processInfo.systemUptime + 0.6
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) {
            streamLog.info("show+0.4: key=\(window.isKeyWindow, privacy: .public) onActiveSpace=\(window.isOnActiveSpace, privacy: .public) active=\(NSApp.isActive, privacy: .public)")
            // The person may have moved on in the meantime: another app, another Couchjet window,
            // or the game ended. A zero hold means the Space observer already showed it.
            guard holdSpaceUntil != 0, NSApp.isActive, session.phase.isLive, self.window === window,
                  !LastClick.recentlyHit(otherThan: window),
                  !window.isKeyWindow || !window.isOnActiveSpace else { return }
            showWindow(retry: false)
        }
        #endif
        // iPadOS: the game is a full-screen cover over the library, already in front.
    }

    /// Opens or closes the quick menu; only once the game is up and not mid-switch.
    private func toggleQuickMenu() {
        // A notice already up would slide across the screen as its edge changes.
        toast = nil
        if quickMenuOpen {
            quickMenuOpen = false
            revealChrome()
            return
        }
        // Not in Picture in Picture: the pad's PS button would open it in a small window,
        // possibly behind another app.
        guard session.phase == .streaming, !arrivalPending, switchingTo == nil, !inPiP else { return }
        detailsOpen = false
        hideTask?.cancel()
        quickMenuOpen = true
    }

    /// The connecting screen has opened onto the game: hand over. The bar waits for the person.
    private func finishArrival() {
        guard !arrived else { return }
        withAnimation(.smooth(duration: 0.35)) { arrived = true }
    }

    private func chime(_ moment: Chime.Moment) {
        if chimes, !soundMuted { Chime.play(moment, volume: soundVolume) }
    }

    private func sayGoodbye() {
        guard owesGoodbye else { return }
        owesGoodbye = false
        chime(.disconnect)
    }

    private func toggleMic() {
        guard hasMic else { return }
        session.setMicMuted(!session.micMuted, console: consoleID, library: library)
    }

    #if os(iOS)
    /// iPadOS suspends Couchjet soon after it leaves the screen, and a suspended session holds the
    /// console: it refuses every other device until it gives up on us, minutes later. So the
    /// session ends here, with a few seconds of background time to say goodbye; coming back
    /// shows Disconnected with Reconnect.
    ///
    /// Unless Picture in Picture took the game into the small window: it opens as the app leaves,
    /// so this waits a moment for it. Closing the small window ends the session then
    /// (`PictureInPicture.closedInBackground`).
    private func endInBackground() {
        guard session.phase.isLive else { return }
        guard feedsPictureInPicture else { return Self.endHoldingOn(session) }
        Self.holdBackground(String(localized: "Wait for Picture in Picture"), seconds: 1) { [session, pip = video.pip] in
            if !pip.isActive, UIApplication.shared.applicationState == .background { Self.endHoldingOn(session) }
        }
    }

    /// Ends `session` from the background, with a few seconds of background time to say goodbye
    /// to the console.
    private static func endHoldingOn(_ session: StreamSession) {
        guard session.phase.isLive else { return }
        streamLog.info("background: ending the session to free the console")
        session.end()
        holdBackground(String(localized: "End stream"), seconds: 3) {}
    }

    /// Keeps Couchjet running in the background for `seconds`, then runs `then`.
    private static func holdBackground(_ name: String, seconds: Double, then: @escaping () -> Void) {
        let app = UIApplication.shared
        var task = UIBackgroundTaskIdentifier.invalid
        task = app.beginBackgroundTask(withName: name) { app.endBackgroundTask(task) }
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) {
            then()
            app.endBackgroundTask(task)
        }
    }
    #endif

    private func updateVisibility() {
        #if os(macOS)
        guard let window else { return }
        refreshLog.watch(window)
        let visible = window.occlusionState.contains(.visible) && !window.isMiniaturized && scenePhase != .background
        showAfterSettle?.cancel()
        showAfterSettle = nil
        // Back from hidden (a Space switch, full screen, the Dock): the window reports visible
        // while its animation still runs. Hiding is told at once; showing once the move settles.
        guard visible, !videoShown else {
            videoShown = visible
            session.setVideoVisible(visible, console: consoleID, library: library)
            return
        }
        showAfterSettle = Task {
            try? await Task.sleep(for: .milliseconds(500))
            guard !Task.isCancelled else { return }
            showAfterSettle = nil
            videoShown = true
            session.setVideoVisible(true, console: consoleID, library: library)
        }
        return
        #else
        // The cover fills the iPad's window; only leaving the app hides it.
        guard window != nil else { return }
        let visible = scenePhase != .background
        #endif
        session.setVideoVisible(visible, console: consoleID, library: library)
    }

    /// Picture and HDR are fixed when a stream starts, so the engine restarts the stream inside
    /// the session; sound, mic and controllers carry on.
    private func switchPicture(to new: StreamQuality) {
        guard new != runningQuality, canRestart else { return }
        let old = runningQuality
        setQuality(new)
        restart(switchingTo: new.title) { setQuality(old) }
    }

    /// The HDR setting changed: Settings, the Game menu and the quick menu all just write it. A
    /// console with its own HDR (Edit) follows it too, and a live stream restarts into it when
    /// that changes what it shows. A refused restart puts the setting back.
    private func followHDRSetting(_ on: Bool) {
        var own = ConsoleProfile.load(consoleID)
        if own.hdr != nil, own.hdr != on { own.hdr = on; own.save(consoleID) }
        let shows = on && library.console(consoleID)?.model == .ps5 && screenShowsHDR
        guard shows != askedHDR, canRestart else { return }
        quickMenuOpen = false
        let old = askedHDR
        restart(switchingTo: on ? "HDR" : String(localized: "standard color")) { hdr = old }
    }

    /// The bitrate asked for, in Mbps; nil for Automatic. A console's own (Edit) over Settings'.
    private var askedBitrateMbps: Int? {
        ConsoleProfile.load(consoleID).bitrateKbps(manual: bitrateManual, mbps: bitrateMbps).map { Int($0) / 1000 }
    }

    /// The quick menu's Bitrate: `nil` for Automatic. Kept where Picture keeps its change, and
    /// the stream restarts into it; a refused restart puts it back.
    private func switchBitrate(to mbps: Int?) {
        guard mbps != askedBitrateMbps, canRestart else { return }
        let own = ConsoleProfile.load(consoleID), manual = bitrateManual, fixed = bitrateMbps
        if own.bitrateMbps != nil {
            var changed = own
            changed.bitrateMbps = mbps ?? 0
            changed.save(consoleID)
        } else {
            bitrateManual = mbps != nil
            if let mbps { bitrateMbps = mbps }
        }
        restart(switchingTo: mbps.map { "\($0) Mbps" } ?? String(localized: "Automatic")) {
            own.save(consoleID)
            bitrateManual = manual
            bitrateMbps = fixed
        }
    }

    /// A console with its own Picture (Edit) keeps the change there; else it is Settings'.
    private func setQuality(_ new: StreamQuality) {
        var own = ConsoleProfile.load(consoleID)
        if own.quality == nil { quality = new } else { own.quality = new; own.save(consoleID) }
    }


    private var canRestart: Bool { session.phase == .streaming && switchingTo == nil }

    /// `undo` puts the setting back when the engine refuses the change.
    private func restart(switchingTo name: String, undo: @escaping () -> Void) {
        guard let console = library.console(consoleID) else { return }
        detailsOpen = false
        let options = options(for: console)
        withAnimation { switchingTo = name }
        Task {
            if await session.changePicture(options, console: consoleID, library: library) {
                askedHDR = options.hdr
                runningQuality = ConsoleProfile.load(consoleID).quality ?? quality
            } else {
                undo()
                withAnimation { switchingTo = nil }
                toast = Toast(symbol: "exclamationmark.triangle", text: String(localized: "Couldn’t change the picture."))
            }
        }
    }

    private func endAndRest() {
        guard let console = library.console(consoleID) else { return }
        Task {
            if await session.endAndRest(console, library: library) { dismiss() }
        }
    }

    /// Game Mode only engages in full screen, so the stream goes full screen once the picture
    /// first arrives. Only once: someone who leaves full screen stays out after a reconnect.
    /// iPadOS: a no-op, the cover is already full screen.
    private func enterFullScreen() {
        #if os(macOS)
        guard autoFullScreen, !wentFullScreen, let window else { return }
        wentFullScreen = true
        if !window.styleMask.contains(.fullScreen) { window.toggleFullScreen(nil) }
        #endif
    }

    /// Ask for what the picture will actually fill, capped by the console and the Picture setting.
    private func options(for console: Console) -> StreamOptions {
        // 1080p is the most a console streams. A PS5 Pro refuses 1440p (live run 2026-11-26:
        // "AvCap failed to initialize video"), and asking for it costs a failed attempt first.
        let maxRows = 1080
        // Smallest size that covers the picture: downscaling looks better than upscaling.
        let fit = [540, 720, 1080].first { $0 >= targetPixelHeight } ?? maxRows
        // The console's own settings (Edit) over Settings › Picture.
        let own = ConsoleProfile.load(console.id)
        let quality = own.quality ?? quality
        return StreamOptions(
            resolution: quality.resolution(max: maxRows) ?? fit, fps: own.fps ?? frameRate,
            hdr: (own.hdr ?? hdr) && console.model == .ps5 && screenShowsHDR, h264: h264, microphone: microphone,
            highQuality: quality.highQuality,
            bitrateKbps: own.bitrateKbps(manual: bitrateManual, mbps: bitrateMbps),
            videoLayer: video.address,
            soundMuted: soundMuted, soundVolume: Float(soundVolume), overInternet: overInternet)
    }

    /// The engine says the console streams HDR.
    private var streamIsHDR: Bool { session.format?.hdr == true }

    /// An HDR stream on a screen with no headroom gets tone-mapped down and looks worse than SDR,
    /// so HDR is only asked for when the stream's screen can show it.
    private var screenShowsHDR: Bool {
        ((window?.display ?? .beforeWindow)?.hdrHeadroom ?? 1) > 1
    }

    /// Pixel rows the 16:9 picture will cover. The stream goes full screen on first frame unless
    /// the person already left full screen, so the screen counts until then, the window after.
    private var targetPixelHeight: Int {
        #if os(iOS)
        // iPadOS: the cover fills the window, which is the whole screen unless Stage Manager or Split View shrink it.
        let scale = window?.windowScene?.screen.scale ?? 2
        let points = window.map { min($0.bounds.height, $0.bounds.width * 9 / 16) } ?? 1080
        return Int(points * scale)
        #else
        let screen = window?.screen ?? NSScreen.main
        let scale = screen?.backingScaleFactor ?? 1
        let fills = (autoFullScreen && !wentFullScreen) || window?.styleMask.contains(.fullScreen) == true
        // In Picture in Picture the full-size picture counts, not the corner's.
        let area = window.flatMap(miniWindow.fullSizeArea(of:))
            ?? (fills ? screen?.frame.size : window?.contentLayoutRect.size)
        let points = area.map { min($0.height, $0.width * 9 / 16) } ?? 1080
        return Int(points * scale)
        #endif
    }

    /// Smoother motion was asked for and this device can't make the frames in time: says why the
    /// game looks less smooth than promised, once per window.
    private func tellFramegenBehind() {
        guard session.stats.framegenBehind, !toldFramegenBehind, session.phase == .streaming, !quickMenuOpen else { return }
        toldFramegenBehind = true
        toast = Toast(symbol: "gauge.with.dots.needle.33percent",
                      text: String(localized: "Smoother motion paused. It’ll retry on its own."))
    }

    /// Chrome shows on any pointer movement and fades after 2.5 s of stillness, unless pinned.
    #if os(iOS)
    /// Over the picture while zooming is allowed: a pinch zooms about the fingers from 1x to 2x,
    /// a drag moves a zoomed picture about, a double tap goes back to the whole fit. A single tap
    /// still brings up the bar; while zoomed it waits a moment to rule out a double tap.
    private var zoomSurface: some View {
        Color.clear
            .contentShape(.rect)
            .gesture(TapGesture(count: 2).onEnded { zoom = .none }, including: zoom.isZoomed ? .all : .none)
            .onTapGesture { if session.phase == .streaming { revealChrome() } }
            .simultaneousGesture(MagnifyGesture()
                .onChanged { value in
                    let start = pinchStart ?? zoom
                    pinchStart = start
                    panStart = nil
                    zoom = PictureGeometry.zoom(start, to: start.scale * value.magnification,
                                                about: value.startLocation, in: videoSize, fit: pictureFit)
                }
                .onEnded { _ in pinchStart = nil })
            .simultaneousGesture(DragGesture(minimumDistance: 10)
                .onChanged { value in
                    guard pinchStart == nil else { return }
                    let start = panStart ?? (zoom, value.translation)
                    panStart = start
                    var moved = start.zoom
                    moved.offset.width += value.translation.width - start.travel.width
                    moved.offset.height += value.translation.height - start.travel.height
                    zoom = PictureGeometry.clamped(moved, in: videoSize, fit: pictureFit)
                }
                .onEnded { _ in panStart = nil },
                including: zoom.isZoomed ? .all : .none)
    }
    #endif

    /// How long the bar stays after the last reason to show it. Shorter on the Mac, where a
    /// click brings it back and the pointer on it keeps it.
    private var chromeLinger: Double {
        #if os(macOS)
        1.5
        #else
        2.5
        #endif
    }

    /// A click on the picture: the bar comes up, or goes if it was up (and not pinned).
    private func toggleChrome() {
        guard chromeVisible else { return revealChrome() }
        hideTask?.cancel()
        if !chromePinned, !detailsOpen { chromeVisible = false }
    }

    private func revealChrome() {
        chromeVisible = true
        hideTask?.cancel()
        hideTask = Task {
            try? await Task.sleep(for: .seconds(chromeLinger))
            #if os(macOS)
            // Not from under a pointer resting on it.
            while !Task.isCancelled, !quickMenuOpen, overlayWantsPointer() {
                try? await Task.sleep(for: .seconds(0.5))
            }
            #endif
            // The bar goes even under the quick menu, which may close without the person
            // (Picture in Picture, a Picture change). The menu keeps the pointer, and closing it
            // from the menu brings the bar back.
            if !Task.isCancelled {
                if !chromePinned, !detailsOpen { chromeVisible = false }
                #if os(macOS)
                if !quickMenuOpen, session.phase == .streaming { NSCursor.setHiddenUntilMouseMoves(true) }
                #endif
            }
        }
    }

    /// Whether a hover report is the pointer moving. On the Mac the screen position counts, so a
    /// window growing or moving under a still pointer doesn't. A report more than 0.5 s after
    /// the last one only records: the pointer may have moved while the game wasn't watching
    /// (another app in front, Picture in Picture, the pointer held by the game).
    private func pointerMoved(_ inView: CGPoint) -> Bool {
        #if os(macOS)
        let at = NSEvent.mouseLocation
        #else
        let at = inView
        #endif
        let time = ProcessInfo.processInfo.systemUptime
        defer { lastPointer = (at, time) }
        guard let last = lastPointer, time - last.time <= 0.5 else { return false }
        return last.at != at
    }

    /// The bar's pin: pinned, it stays up (in later games too); unpinned, it hides after a moment.
    private func togglePin() {
        chromePinned.toggle()
        if chromePinned {
            hideTask?.cancel()
            chromeVisible = true
        } else {
            revealChrome()
        }
    }

    private func toggleBar() {
        guard session.phase == .streaming, !arrivalPending, switchingTo == nil, !quickMenuOpen else { return }
        hideTask?.cancel()
        chromePinned = !chromeVisible
        chromeVisible = chromePinned
        if !chromeVisible { detailsOpen = false }
        #if os(macOS)
        NSCursor.setHiddenUntilMouseMoves(true)
        #endif
    }
}

/// Stand-in for the engine-owned `CAMetalLayer`. The real engine draws decoded frames here.
private struct ConnectingView: View {
    let console: Console
    /// One line for what is happening now ("Connecting…").
    let step: String
    /// The console is still being woken: nothing is on its way to it yet.
    var waking = false
    /// The first picture is in: play the arrival, then call `arrived`.
    var arriving = false
    var arrived: () -> Void = {}
    let cancel: () -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// Beat one: the waiting controls fall away, the name swells, light crosses the screen.
    @State private var lift = false
    /// Beat two: the screen opens from the center onto the game.
    @State private var open = false

    private static let light = Color.playStationBlue.mix(with: .white, by: 0.35)

    private var mode: Vortex.Mode {
        if lift { .surging } else if waking { .waking } else { .reaching }
    }

    var body: some View {
        // Only the dark is masked; the controls have already left when the hole opens,
        // and glass stays out of the mask's compositing.
        GeometryReader { geo in
            let reach = hypot(geo.size.width, geo.size.height) * 1.3
            let middle = CGPoint(x: geo.size.width / 2, y: geo.size.height / 2)
            ZStack {
                // The app's ink.
                Color.ink
                // The arrival's light: one band entering off one edge and leaving off the other.
                LinearGradient(colors: [.clear, Self.light.opacity(0.5), .clear], startPoint: .leading, endPoint: .trailing)
                    .frame(width: geo.size.width * 0.3, height: geo.size.height * 2)
                    .rotationEffect(.degrees(16))
                    .offset(x: lift ? geo.size.width : -geo.size.width)
                    .blendMode(.plusLighter)
                    .animation(.easeInOut(duration: 1.0), value: lift)
                    .opacity(lift ? 1 : 0)
            }
            .frame(width: geo.size.width, height: geo.size.height)
            .clipped()
            // A widening hole with a soft edge: the game shows through from the middle out.
            .mask {
                ZStack {
                    Rectangle()
                    // The soft edge is drawn once and only scaled, so no blur is redone each frame over the video.
                    Circle()
                        .fill(RadialGradient(stops: [.init(color: .black, location: 0), .init(color: .black, location: 0.8),
                                                    .init(color: .clear, location: 1)],
                                             center: .center, startRadius: 0, endRadius: reach / 2))
                        .frame(width: reach, height: reach)
                        .scaleEffect(open ? 1 : 0.001)
                        .blendMode(.destinationOut)
                }
                .compositingGroup()
            }
            // The way through to the console, above the mask and not in it. It draws in a
            // breath as the light crosses, then its rim rides out on the edge of the opening.
            let across = Vortex.width(in: geo.size)
            Vortex(mode: mode)
                .frame(width: across, height: across)
                .scaleEffect(open ? reach / across : lift ? 0.94 : 1)
                .opacity(open ? 0 : 1)
                .position(middle)
                .allowsHitTesting(false)

            // Inside the ring and no wider than its clear middle, so no name runs over the streams.
            VStack(spacing: 0) {
                Text(console.name)
                    .screenTitle()
                    .multilineTextAlignment(.center)
                    .lineLimit(2)
                    .minimumScaleFactor(0.6)
                    .truncationMode(.middle)
                    .scaleEffect(lift ? 1.12 : 1)
                    .blur(radius: open ? 12 : 0)
                    .opacity(open ? 0 : 1)
                Group {
                    Text(step)
                        .font(.title3)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .contentTransition(.opacity)
                        .animation(.smooth(duration: 0.3), value: step)
                        .accessibilityAddTraits(.updatesFrequently)
                        .padding(.top, 6)
                    Button("Cancel", action: cancel)
                        .glassCapsuleButton()
                        .controlSize(.large)
                        .keyboardShortcut(.cancelAction)
                        .disabled(arriving)
                        .padding(.top, 28)
                }
                .opacity(lift ? 0 : 1)
                .offset(y: lift ? 10 : 0)
            }
            .frame(width: Vortex.room(in: geo.size))
            .position(middle)
        }
        .ignoresSafeArea()
        .allowsHitTesting(!arriving)
        .onChange(of: arriving, initial: true) { _, arriving in
            if arriving { Task { await arrive() } }
        }
    }

    /// About 1.1 s in all: the light crosses the glass, then the screen opens. The stream's
    /// controls wait for it, so it stays short. It hands over on a timer, not on an animation finishing, so the game is
    /// never left covered.
    private func arrive() async {
        guard !reduceMotion else { return arrived() }
        withAnimation(.easeOut(duration: 0.35)) { lift = true }
        try? await Task.sleep(for: .milliseconds(350))
        withAnimation(.smooth(duration: 0.7)) { open = true }
        try? await Task.sleep(for: .milliseconds(750))
        arrived()
    }
}

/// The connecting screen's one moving thing: a ring of light streams turning about the middle of
/// the window on plain dark, in the app's blues, with the console's name inside it. While the
/// console wakes the streams are few, dim and scattered, and gather slowly. Once Couchjet is
/// reaching it they draw into a bright, fast ring. Reduce Motion holds the ring still.
private struct Vortex: View {
    var mode: Mode

    enum Mode {
        /// The console is still being woken.
        case waking
        /// A connection is on its way to it.
        case reaching
        /// The picture is in: one last flare before the screen opens through the ring.
        case surging

        /// How lit the ring gets, and about how many seconds it takes to get there.
        var target: Double {
            switch self {
            case .waking: 0.4
            case .reaching: 1
            case .surging: 1.35
            }
        }
        var seconds: Double { self == .waking ? 3.5 : 0.7 }
    }

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.appearsActive) private var appearsActive
    @State private var flow = Flow()

    /// The ring's middle line, as a part of the square the vortex is drawn in.
    private static let ringRadius = 0.4
    /// The square takes this much of the window's short side, within these bounds.
    private static let fill = 0.8
    private static let narrowest: CGFloat = 340
    private static let widest: CGFloat = 600

    /// The side of the square the vortex is drawn in.
    static func width(in size: CGSize) -> CGFloat {
        min(max(min(size.width, size.height) * fill, narrowest), widest)
    }

    /// How wide the words inside the ring may be: the chord of its clear middle (which the most
    /// scattered streams leave about three quarters of the ring's radius wide) at the height the
    /// name's line sits above the center.
    static func room(in size: CGSize) -> CGFloat {
        let clear = width(in: size) * ringRadius * 0.76
        let rise: CGFloat = 64
        return 2 * (clear * clear - rise * rise).squareRoot()
    }

    var body: some View {
        let still = reduceMotion || !appearsActive
        // 60 frames a second is plenty for light this soft, on any display.
        TimelineView(.animation(minimumInterval: 1.0 / 60, paused: still)) { timeline in
            let (turn, energy) = flow.advance(to: timeline.date, mode: mode, still: still)
            Canvas { context, size in
                let strokes = Self.strokes(in: size, turn: turn, energy: energy)
                // Light adds up where streams cross, the way the app's glossy folds crest to white.
                context.blendMode = .plusLighter
                // Drawn twice: once out of focus for the glow each stream throws, once sharp.
                context.drawLayer { glow in
                    glow.addFilter(.blur(radius: size.width / 40))
                    for stroke in strokes { glow.stroke(stroke.path, with: stroke.shading, style: stroke.style) }
                }
                for stroke in strokes { context.stroke(stroke.path, with: stroke.shading, style: stroke.style) }
            }
        }
        .accessibilityHidden(true)
    }

    /// What never changes about one stream.
    private struct Stream {
        /// How far off the ring's middle line it runs (-1...1, most near 0), and how fast it laps.
        let stray, speed: Double
        /// Where on the ring it starts, how long it is at full light, and its own slow swell.
        let start, length, swellRate, swellStart: Double
        let color: Color
        let glow, weight: Double

        static let all = (0..<84).map { index in
            let (a, b, c, d) = (hash(index, 1), hash(index, 2), hash(index, 3), hash(index, 4))
            // Deep blue to ice, most of them blue.
            return Stream(stray: (2 * a - 1) * abs(2 * a - 1), speed: 1.0 + 1.3 * b,
                          start: c * 2 * .pi, length: 0.35 + 1.1 * c, swellRate: 0.6 + d, swellStart: b * 2 * .pi,
                          color: Color.playStationBlue.mix(with: Color(red: 0.84, green: 0.92, blue: 1), by: d * d),
                          glow: lerp(0.25, 1, b), weight: 0.8 + 2.4 * d * d)
        }

        /// A fixed number in 0...1 for each stream and trait, so the ring is the same every launch.
        private static func hash(_ stream: Int, _ trait: Int) -> Double {
            let x = sin(Double(stream) * 127.1 + Double(trait) * 311.7) * 43758.5453
            return x - x.rounded(.down)
        }
    }

    /// This frame's streams, ready to stroke.
    private static func strokes(in size: CGSize, turn: Double, energy: Double)
        -> [(path: Path, shading: GraphicsContext.Shading, style: StrokeStyle)] {
        let center = CGPoint(x: size.width / 2, y: size.height / 2)
        let ring = size.width * ringRadius
        let lit = min(energy, 1)
        // Most streams run near the ring's middle line and a few stray. Asleep, they scatter wider.
        let scatter = lerp(0.22, 0.10, lit)
        let reach = lerp(0.45, 1, lit)
        let brightness = lerp(0.12, 1, energy)
        let thickness = size.width / 360
        return Stream.all.map { stream in
            let stray = stream.stray * scatter
            let head = turn * stream.speed * (1 - 1.5 * stray) + stream.start
            let length = stream.length * reach
            // Each stream is drawn inward along its length, and rides a slow swell of its own.
            let middle = 1 + stray + 0.012 * sin(turn * stream.swellRate + stream.swellStart)
            var path = Path()
            for step in 0...10 {
                let back = Double(step) / 10
                let angle = head - back * length
                let radius = ring * (middle + 0.07 * back * back)
                let point = CGPoint(x: center.x + radius * cos(angle), y: center.y + radius * sin(angle))
                if step == 0 { path.move(to: point) } else { path.addLine(to: point) }
            }
            // The gradient turns with the stream: full at the head (and the cap just past it), clear at the tail.
            let color = stream.color.opacity(stream.glow * brightness)
            let fade = Gradient(stops: [.init(color: color, location: 0), .init(color: color, location: 0.02),
                                        .init(color: color.opacity(0), location: 0.03),
                                        .init(color: color.opacity(0), location: 1 - length / (2 * .pi)),
                                        .init(color: color, location: 1)])
            return (path, .conicGradient(fade, center: center, angle: .radians(head)),
                    StrokeStyle(lineWidth: thickness * stream.weight, lineCap: .round, lineJoin: .round))
        }
    }

    /// How far the ring has turned and how lit it is. Both are eased frame to frame, so a change
    /// of state bends the motion and never jumps it.
    private final class Flow {
        private var last: Date?
        private var turn = 0.0
        private var energy = 0.0

        func advance(to date: Date, mode: Mode, still: Bool) -> (turn: Double, energy: Double) {
            // A held ring can't ease into its state, so it shows it at once.
            if still {
                energy = mode.target
                last = nil
                return (turn, energy)
            }
            defer { self.last = date }
            guard let last else { return (turn, energy) }
            let step = min(max(date.timeIntervalSince(last), 0), 1.0 / 15)
            energy += (mode.target - energy) * min(step * 3 / mode.seconds, 1)
            turn += step * lerp(0.3, 1, energy)
            return (turn, energy)
        }
    }
}

/// `low` at 0, `high` at 1.
private func lerp(_ low: Double, _ high: Double, _ t: Double) -> Double { low + (high - low) * t }

extension View {
    /// Picture in Picture: two buttons in place of the bar, and a double-click for full size.
    /// A no-op on iPad, which has no Picture in Picture yet.
    @ViewBuilder
    fileprivate func pipControls(inPiP: Bool, showing: Bool, expand: @escaping () -> Void,
                                  minimize: @escaping () -> Void, end: @escaping () -> Void) -> some View {
        #if os(macOS)
        // The double-click is on the picture only, under the buttons.
        simultaneousGesture(TapGesture(count: 2).onEnded(expand), isEnabled: inPiP)
        .overlay {
            if showing {
                // On the picture's own edges: the hidden title bar still keeps a safe area at the top.
                PiPControls(expand: expand, minimize: minimize, end: end)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                    .ignoresSafeArea()
                    .transition(.opacity)
            }
        }
        #else
        self
        #endif
    }
}

/// A round glass button showing only its symbol, as on the stream bar; `small` for the
/// Picture in Picture window.
/// A round glass button with an icon: the bar's, and the quick menu's console buttons.
struct GlassIconButton: View {
    let title: String
    let symbol: String
    let help: String
    var small = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Label(title, systemImage: symbol)
                .labelStyle(.iconOnly)
                .font((small ? Font.callout : .body).weight(.semibold))
                .frame(width: small ? 14 : 18, height: small ? 14 : 18)
                .contentTransition(.symbolEffect(.replace))
                .glassCircleLabel(small ? .regular : .large)
        }
        .glassCircle(small ? .regular : .large)
        .help(help)
    }
}

#if os(macOS)
/// Over the game in Picture in Picture, in place of the bar and the window's own buttons:
/// close in the top-left corner, minimize and back to full size in the top-right, as in the
/// system's own Picture in Picture window.
private struct PiPControls: View {
    let expand: () -> Void
    let minimize: () -> Void
    let end: () -> Void

    var body: some View {
        // One container renders all the glass shapes together.
        GlassGroup {
            HStack {
                GlassIconButton(title: String(localized: "Stop Playing"), symbol: "xmark", help: String(localized: "Stop playing (⌘.)"), small: true, action: end)
                Spacer()
                GlassIconButton(title: String(localized: "Minimize"), symbol: "minus", help: String(localized: "Minimize (⌘M)"), small: true, action: minimize)
                GlassIconButton(title: String(localized: "Back to Full Size"), symbol: "pip.exit", help: String(localized: "Back to full size (⌥⌘P)"),
                                small: true, action: expand)
            }
        }
        .padding(10)
        // Keeps the buttons readable over a bright game.
        .background(alignment: .top) {
            LinearGradient(colors: [.black.opacity(0.35), .clear], startPoint: .top, endPoint: .bottom)
                .frame(height: 56)
                .allowsHitTesting(false)
        }
    }
}
#endif

private struct Reconnecting: View {
    var body: some View {
        ZStack {
            Color.black.opacity(0.55)
            VStack(spacing: 14) {
                ProgressView().controlSize(.small)
                Text("Reconnecting…")
                    .font(.title3.weight(.medium))
            }
            .padding(.horizontal, 28)
            .padding(.vertical, 20)
            .glass(.regular, in: .rect(cornerRadius: SystemCorner.panel))
        }
        .ignoresSafeArea()
        .transition(.opacity)
    }
}

#if os(macOS)
/// The last mouse-down inside Couchjet. Tells "clicked the library to come back" apart from a Dock
/// click or ⌘Tab, which Couchjet never sees as clicks.
@MainActor
private enum LastClick {
    private static var monitor: Any?
    private static var window: ObjectIdentifier?
    private static var time: TimeInterval = 0

    static func install() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { event in
            MainActor.assumeIsolated {
                window = event.window.map(ObjectIdentifier.init)
                time = event.timestamp
            }
            return event
        }
    }

    /// A click in the last half second, in any Couchjet window but `target` when given.
    static func recentlyHit(otherThan target: NSWindow? = nil) -> Bool {
        ProcessInfo.processInfo.systemUptime - time < 0.5 && (target.map { window != ObjectIdentifier($0) } ?? true)
    }
}
#endif

private struct PointerGame: Equatable {
    var playing: Bool
    var small: Bool
    var menuOpen: Bool
}

#if os(macOS)
/// Tells `Controllers` whenever the game or its window changes, and says when the pointer is
/// taken. Apart from the body, which is already near what the type checker takes.
private struct PointerWatch: ViewModifier {
    let game: PointerGame
    let window: NSWindow?
    let held: Bool
    let update: () -> Void
    let heldNow: () -> Void

    func body(content: Content) -> some View {
        content
            .onChange(of: game, initial: true) { update() }
            .onChange(of: window) { update() }
            .onChange(of: held) { _, held in if held { heldNow() } }
    }
}
#endif

private struct SoundState: Equatable {
    let streaming: Bool
    let muted: Bool
    let volume: Double
}

private struct ControlsState: Equatable {
    var phase: StreamSession.Phase
    var turningOff: Bool
    var micMuted: Bool?
    var soundMuted: Bool
    var name: String?
    var pip: Bool
}

private struct StartKey: Hashable {
    var attempt: Int
    var hasWindow: Bool
}

#if os(macOS)
extension NSWindow {
    /// Saves where the library window is each time it is moved or resized, for
    /// `WindowPlace.placement` to open it there next launch. Under a key of our own: SwiftUI's
    /// saving, under the scene's id, would put its own place over ours.
    ///
    /// Only a plain window counts. Going in and out of full screen moves and resizes it through
    /// many frames before and after `styleMask` says so; the place is taken just before going
    /// in and again once out. Picture in Picture's small window floats above (`MiniWindow`).
    func remembersPlace() {
        setFrameAutosaveName("")
        let state = PlaceState()
        let center = NotificationCenter.default
        func on(_ name: Notification.Name, _ act: @escaping @MainActor (NSWindow) -> Void) {
            center.addObserver(forName: name, object: self, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { if let self { act(self) } }
            }
        }
        let save: @MainActor (NSWindow) -> Void = { window in
            guard !state.inFullScreen, window.level == .normal else { return }
            UserDefaults.standard.set(NSStringFromRect(window.frame), forKey: WindowPlace.key)
        }
        on(NSWindow.didMoveNotification, save)
        on(NSWindow.didEndLiveResizeNotification, save)
        on(NSWindow.willEnterFullScreenNotification) { save($0); state.inFullScreen = true }
        on(NSWindow.didExitFullScreenNotification) { state.inFullScreen = false; save($0) }
    }
}

/// The watch on the title bar's container while it is hidden (`StreamView.applyTitleBar`).
private final class TitleBarWatch {
    var watch: NSKeyValueObservation?
}

/// Runs `apply` when AppKit may have brought `window`'s title bar back: it coming to the
/// front, a resize, the way out of full screen or the Dock (`StreamView.applyTitleBar`).
private struct TitleBarMoments: ViewModifier {
    let window: NSWindow?
    let apply: () -> Void

    func body(content: Content) -> some View {
        content
            .onReceive(NotificationCenter.default.publisher(for: NSWindow.didBecomeKeyNotification, object: window)) { _ in apply() }
            .onReceive(NotificationCenter.default.publisher(for: NSWindow.didResizeNotification, object: window)) { _ in apply() }
            .onReceive(NotificationCenter.default.publisher(for: NSWindow.didExitFullScreenNotification, object: window)) { _ in apply() }
            .onReceive(NotificationCenter.default.publisher(for: NSWindow.didDeminiaturizeNotification, object: window)) { _ in apply() }
    }
}

/// Sets `moving` while `window` goes into or out of full screen.
private struct FullScreenMoves: ViewModifier {
    let window: NSWindow?
    @Binding var moving: Bool

    private func on(_ name: Notification.Name) -> NotificationCenter.Publisher {
        NotificationCenter.default.publisher(for: name, object: window)
    }

    func body(content: Content) -> some View {
        content
            .onReceive(on(NSWindow.willEnterFullScreenNotification)) { _ in moving = window != nil }
            .onReceive(on(NSWindow.willExitFullScreenNotification)) { _ in moving = window != nil }
            .onReceive(on(NSWindow.didEnterFullScreenNotification)) { _ in moving = false }
            .onReceive(on(NSWindow.didExitFullScreenNotification)) { _ in moving = false }
    }
}

/// Whether a window is in full screen or on its way in or out, for `remembersPlace`.
@MainActor private final class PlaceState {
    var inFullScreen = false
}

extension WindowPlace {
    static let key = "window.frame"

    /// For the library scene's `defaultWindowPlacement`: where it was last left, on the same
    /// display, fitted to the displays there are now; the system's place when that display is
    /// gone, or when Settings › Remember Window Position is off.
    @MainActor
    static func placement() -> WindowPlacement {
        let defaults = UserDefaults.standard
        guard defaults.object(forKey: SettingKey.rememberWindowPlace) as? Bool ?? true,
              let saved = defaults.string(forKey: key),
              let place = restored(NSRectFromString(saved), on: NSScreen.screens.map(\.visibleFrame)),
              let top = NSScreen.screens.map(\.frame.maxY).max() else { return WindowPlacement() }
        // AppKit counts up from the main display's bottom; SwiftUI down from the top of the
        // highest display (measured: a taller display beside the main one moves its zero).
        return WindowPlacement(x: place.minX, y: top - place.maxY, width: place.width, height: place.height)
    }
}
#endif

/// Where a saved window goes back to, as displays come and go.
enum WindowPlace {
    /// `saved` on the display it overlaps most (`screens` are their usable areas), shrunk to
    /// fit and moved fully inside it if that display got smaller. Nil when no display holds
    /// enough of it to grab: that display was unplugged, so the system places the window.
    static func restored(_ saved: CGRect, on screens: [CGRect]) -> CGRect? {
        guard saved.width > 0, saved.height > 0 else { return nil }
        let best = screens.max { overlap(saved, $0) < overlap(saved, $1) }
        guard let screen = best, overlap(saved, screen) >= 40 * 40 else { return nil }
        let size = CGSize(width: min(saved.width, screen.width), height: min(saved.height, screen.height))
        let x = min(max(saved.minX, screen.minX), screen.maxX - size.width)
        let y = min(max(saved.minY, screen.minY), screen.maxY - size.height)
        return CGRect(origin: CGPoint(x: x, y: y), size: size)
    }

    private static func overlap(_ a: CGRect, _ b: CGRect) -> CGFloat {
        let i = a.intersection(b)
        return i.isNull ? 0 : i.width * i.height
    }
}

/// Hands the hosting window to SwiftUI: here for full screen and screen size, in Settings to
/// close its own window.
struct WindowReader: PlatformViewWrapper {
    @Binding var window: PlatformWindow?

    final class Probe: PlatformView {
        var onWindow: ((PlatformWindow?) -> Void)?
        #if os(macOS)
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            onWindow?(window)
        }
        #else
        override func didMoveToWindow() {
            super.didMoveToWindow()
            onWindow?(window)
        }
        #endif
    }

    func make(_ context: Context) -> Probe {
        let view = Probe()
        // Deferred: AppKit can attach the view mid-update, when a state write would be dropped.
        view.onWindow = { [$window] w in
            DispatchQueue.main.async { if $window.wrappedValue !== w { $window.wrappedValue = w } }
        }
        return view
    }
}

private struct HUD: View {
    let stats: StreamStats
    /// The engine's verdict; until it lands the label grades the round trip alone.
    let netCheck: NetCheck?
    /// Home network or internet: the status icon says which, the details say it in words.
    let route: PlayRoute?
    let consoleName: String
    let turningOff: Bool
    let notice: String?
    @Binding var showDetails: Bool
    let picture: String
    let quality: StreamQuality
    let setQuality: @MainActor (StreamQuality) -> Void
    /// The controller driving the console, for its battery.
    let pad: Controllers.Pad?
    let playingSince: Date?
    /// nil when voice chat isn't part of this session.
    let micMuted: Bool?
    let toggleMic: () -> Void
    let soundMuted: Bool
    @Binding var volume: Double
    let toggleSound: () -> Void
    #if os(macOS)
    /// Where the volume menu opens.
    @State private var soundAnchor = PopMenuAnchor()

    /// Mute, then every level, the nearest one checked (a level set in Settings still shows).
    private var volumeMenu: [PopMenu.Section] {
        let chosen = GameVolume.nearest(volume)
        let volume = $volume
        return [
            PopMenu.Section(items: [PopMenu.Item(title: String(localized: "Mute"), checked: soundMuted, run: toggleSound)]),
            PopMenu.Section(title: String(localized: "Volume"), items: GameVolume.steps.map { step in
                PopMenu.Item(title: GameVolume.title(step), checked: step == chosen, run: { volume.wrappedValue = step })
            }),
        ]
    }
    #endif

    private var soundHelp: LocalizedStringKey {
        soundMuted ? "Game sound is off. Click to turn it on (⌃⌘M). Click and hold for volume."
                   : "Click to mute game sound (⌃⌘M). Click and hold for volume."
    }

    private var soundLabel: some View {
        Label(soundMuted ? "Unmute game sound" : "Mute game sound", systemImage: soundIcon)
            .labelStyle(.iconOnly)
            .font(.body.weight(.semibold))
            .frame(width: 18, height: 18)
            .contentTransition(.symbolEffect(.replace))
            .foregroundStyle(soundMuted ? .secondary : .primary)
            .glassCircleLabel()
    }
    /// PS for a pad whose own PS button the system keeps (the Xbox button on iPad).
    let pressPS: () -> Void
    let openMenu: () -> Void
    /// nil where Picture in Picture isn't offered (iPad) or can't start yet.
    let pictureInPicture: (() -> Void)?
    let pinned: Bool
    let togglePin: () -> Void
    let end: () -> Void
    let endAndRest: () -> Void


    private var soundIcon: String {
        if soundMuted || volume == 0 { return "speaker.slash.fill" }
        return volume < 0.34 ? "speaker.wave.1.fill" : volume < 0.67 ? "speaker.wave.2.fill" : "speaker.wave.3.fill"
    }

    private var statusText: String {
        if turningOff { return String(localized: "Turning off…") }
        return notice ?? connectionStatus(netCheck, rttMs: stats.rttMs)
    }

    private var statusIcon: String {
        if turningOff { return "power" }
        if notice != nil { return "exclamationmark.circle" }
        return netCheck?.grade == .poor ? "exclamationmark.triangle" : route?.symbol ?? "wifi"
    }

    #if os(macOS)
    /// The bar as rp-media draws it into the picture (`OverlayState.Bar`): `body`'s words, icons
    /// and figures. Its buttons' ids are `StreamView.overlayAction`'s.
    func overlayBar(shown: Bool) -> OverlayState.Bar {
        typealias Button = OverlayState.Bar.Button
        let detail = stats.fps > 0 && stats.rttMs.isFinite && !turningOff && notice == nil && statusText != netCheck?.advice
            ? "\(Int(stats.rttMs.rounded())) ms · \(stats.fps) fps" : nil
        let battery = pad.flatMap { pad in
            pad.battery.map { level in
                OverlayState.Bar.Battery(
                    icon: BatteryGlyph.name(level: level, charging: pad.charging),
                    text: level.formatted(.percent.precision(.fractionLength(0))),
                    low: BatteryGlyph.isLow(level: level, charging: pad.charging),
                    help: pad.charging ? String(localized: "\(pad.name) is charging") : String(localized: "\(pad.name) battery"))
            }
        }
        var buttons: [Button] = []
        if let micMuted {
            buttons.append(Button(id: "mic", icon: micMuted ? "mic.slash.fill" : "mic.fill", dim: micMuted,
                                  help: micMuted ? String(localized: "Your party can’t hear you. Click to talk (⇧⌘M).")
                                                 : String(localized: "Your party can hear you. Click to mute (⇧⌘M).")))
        }
        let chosen = GameVolume.nearest(volume)
        let volumeMenu = [
            OverlayState.Section(items: [.init(id: "mute", title: String(localized: "Mute"), checked: soundMuted)]),
            OverlayState.Section(title: String(localized: "Volume"), items: GameVolume.steps.enumerated().map { i, step in
                .init(id: "volume.\(i)", title: GameVolume.title(step), checked: step == chosen)
            }),
        ]
        buttons.append(Button(id: "sound", icon: soundIcon, dim: soundMuted, menu: volumeMenu,
                              help: soundMuted ? String(localized: "Game sound is off. Click to turn it on (⌃⌘M). Click and hold for volume.")
                                               : String(localized: "Click to mute game sound (⌃⌘M). Click and hold for volume.")))
        buttons.append(Button(id: "ps", icon: "playstation.logo", help: String(localized: "Press the PS button on the console")))
        buttons.append(Button(id: "menu", icon: "square.grid.2x2.fill", help: String(localized: "Quick menu (⌘K)")))
        if pictureInPicture != nil {
            buttons.append(Button(id: "pip", icon: "pip.enter",
                                  help: String(localized: "Keep playing in a small window over your other apps (⌥⌘P)")))
        }
        buttons.append(Button(id: "pin", icon: pinned ? "pin.fill" : "pin",
                              help: pinned ? String(localized: "The toolbar stays on screen. Click to let it hide.")
                                           : String(localized: "Keep the toolbar on screen")))
        let endMenu = [OverlayState.Section(items: [
            .init(id: "end.stop", title: String(localized: "Stop Playing")),
            .init(id: "end.rest", title: String(localized: "Stop and Turn Off \(consoleName)")),
        ])]
        buttons.append(Button(id: "end", icon: "xmark", disabled: turningOff, menu: endMenu, plain: true,
                              help: String(localized: "Stop playing. Click and hold for more.")))
        return OverlayState.Bar(
            shown: shown,
            status: .init(icon: statusIcon, text: statusText, detail: detail, help: String(localized: "Connection details"),
                          details: details),
            battery: battery, buttons: buttons)
    }

    /// `StreamDetails`, as the overlay's panel: the picture, the link, the session.
    private var details: [OverlayState.Block] {
        typealias Row = OverlayState.Row
        typealias Span = OverlayState.Span
        let measured = stats.fps > 0 && stats.rttMs.isFinite
        let qualities = [OverlayState.Section(items: StreamQuality.allCases.map {
            .init(id: "quality.\($0.rawValue)", title: $0.title, checked: $0 == quality)
        })]
        var blocks: [OverlayState.Block] = [
            .card(rows: [
                Row(label: String(localized: "Picture"), value: [Span(text: quality.title)], choices: qualities),
                Row(label: String(localized: "Resolution"), value: [Span(text: picture)]),
            ]),
            .note(text: String(localized: "Changing the picture pauses it for a few seconds. Your game keeps running.")),
        ]
        var link: [Row] = []
        if let route {
            link.append(Row(label: String(localized: "Connection"), value: [Span(text: route.title, icon: route.symbol)]))
        }
        link.append(Row(label: String(localized: "Delay"), value: measured
            ? [Span(text: "\(stats.rttMs.formatted(.number.precision(.fractionLength(0)))) ms"),
               Span(text: LinkInfo.Quality(rttMs: stats.rttMs).label, quiet: true)]
            : [Span(text: "–")]))
        link.append(Row(label: String(localized: "Frame rate"), value: [Span(text: !measured ? "–"
            : stats.fpsGenerated > 0 ? String(localized: "\(stats.fps) fps · \(stats.fpsGenerated) made smoother")
            : "\(stats.fps) fps")]))
        link.append(Row(label: String(localized: "Data"),
                        value: [Span(text: measured ? "\(stats.mbps.formatted(.number.precision(.fractionLength(1)))) Mbps" : "–")]))
        blocks.append(.card(rows: link))
        if let netCheck { blocks.append(.note(text: netCheck.advice)) }
        var session: [Row] = []
        if let pad {
            session.append(Row(label: String(localized: "Controller"), value: [Span(text: pad.displayName)]))
            if let level = pad.battery {
                var value = [Span(text: level.formatted(.percent.precision(.fractionLength(0))))]
                if pad.charging {
                    // The card's key, spaced for SwiftUI's run-on text.
                    value.append(Span(text: String(localized: "  Charging").trimmingCharacters(in: .whitespaces), quiet: true))
                }
                session.append(Row(label: String(localized: "Battery"), value: value))
            }
        }
        if let playingSince {
            session.append(Row(label: String(localized: "Playing for"), value: [Span(text: playingTime(since: playingSince))]))
        }
        if !session.isEmpty { blocks.append(.card(rows: session)) }
        return blocks
    }
    #endif

    var body: some View {
        GlassGroup(spacing: 10) {
            HStack(spacing: 10) {
                Button { showDetails.toggle() } label: {
                    HStack(spacing: 10) {
                        Label(statusText, systemImage: statusIcon)
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .contentTransition(.opacity)
                            .accessibilityValue(route?.title ?? "")
                        // The verdict's advice already names the round trip; the live grade doesn't.
                        if stats.fps > 0, stats.rttMs.isFinite, !turningOff, notice == nil, statusText != netCheck?.advice {
                            Text("\(Int(stats.rttMs.rounded())) ms · \(stats.fps) fps")
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .fixedSize()
                                .monospacedDigit()
                                .contentTransition(.numericText())
                        }
                    }
                    .font(.body.weight(.semibold))
                    .barStatusWidth()
                    .padding(.horizontal, 16)
                    #if os(iOS)
                    .frame(minHeight: 44)
                    #else
                    .frame(height: 40)
                    #endif
                    .contentShape(.capsule)
                }
                .buttonStyle(.plain)
                .glass(.regular.interactive(), in: .capsule)
                .help("Connection details")
                .popover(isPresented: $showDetails, arrowEdge: .bottom) {
                    StreamDetails(stats: stats, netCheck: netCheck, route: route, picture: picture, quality: quality, setQuality: setQuality, pad: pad, playingSince: playingSince)
                }
                if let pad, let level = pad.battery {
                    Label {
                        Text(level, format: .percent.precision(.fractionLength(0)))
                            .monospacedDigit()
                            .lineLimit(1)
                            .fixedSize()
                    } icon: {
                        Image(systemName: BatteryGlyph.name(level: level, charging: pad.charging))
                            .foregroundStyle(BatteryGlyph.isLow(level: level, charging: pad.charging) ? AnyShapeStyle(.red) : AnyShapeStyle(.primary))
                    }
                    .font(.body.weight(.semibold))
                    .padding(.horizontal, 14)
                    #if os(iOS)
                    .frame(minHeight: 44)
                    #else
                    .frame(height: 40)
                    #endif
                    .glass(.regular, in: .capsule)
                    .help(pad.charging ? "\(pad.name) is charging" : "\(pad.name) battery")
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Controller battery")
                    .accessibilityValue(level.formatted(.percent.precision(.fractionLength(0))) + (pad.charging ? ", charging" : ""))
                }
                if let micMuted {
                    Button(action: toggleMic) {
                        Label(micMuted ? "Unmute" : "Mute", systemImage: micMuted ? "mic.slash.fill" : "mic.fill")
                            .labelStyle(.iconOnly)
                            .font(.body.weight(.semibold))
                            .frame(width: 18, height: 18)
                            .contentTransition(.symbolEffect(.replace))
                            .foregroundStyle(micMuted ? .secondary : .primary)
                            .glassCircleLabel()
                    }
                    .glassCircle()
                    .help(micMuted ? "Your party can’t hear you. Click to talk (⇧⌘M)." : "Your party can hear you. Click to mute (⇧⌘M).")
                    .accessibilityLabel(micMuted ? "Unmute microphone" : "Mute microphone")
                }
                #if os(macOS)
                // A click mutes; a hold opens the volume menu below, as the quick menu's.
                Button(action: toggleSound) { soundLabel }
                    .glassCircle()
                    .popMenuAnchor(soundAnchor)
                    .simultaneousGesture(LongPressGesture(minimumDuration: 0.4).onEnded { _ in
                        // The menu takes the release, so it doesn't also mute.
                        if let view = soundAnchor.view { PopMenu.shared.toggle(volumeMenu, from: view, edge: .bottom) }
                    })
                    .help(soundHelp)
                #else
                Menu {
                    Button(soundMuted ? "Unmute Game Sound" : "Mute Game Sound", action: toggleSound)
                    // Nearest step, so a level set in Settings still shows a checkmark.
                    Picker("Volume", selection: Binding(get: { GameVolume.nearest(volume) }, set: { volume = $0 })) {
                        ForEach(GameVolume.steps, id: \.self) { Text(GameVolume.title($0)).tag($0) }
                    }
                    .pickerStyle(.inline)
                } label: {
                    soundLabel
                } primaryAction: {
                    toggleSound()
                }
                .menuIndicator(.hidden)
                .glassCircle(menu: true)
                .help(soundHelp)
                #endif
                GlassIconButton(title: String(localized: "PS Button"), symbol: "playstation.logo",
                                help: String(localized: "Press the PS button on the console"), action: pressPS)
                GlassIconButton(title: String(localized: "Quick Menu"), symbol: "square.grid.2x2.fill",
                                help: String(localized: "Quick menu (⌘K)"), action: openMenu)
                if let pictureInPicture {
                    GlassIconButton(title: String(localized: "Picture in Picture"), symbol: "pip.enter",
                                    help: String(localized: "Keep playing in a small window over your other apps (⌥⌘P)"),
                                    action: pictureInPicture)
                }
                GlassIconButton(title: pinned ? String(localized: "Unpin Toolbar") : String(localized: "Pin Toolbar"),
                                symbol: pinned ? "pin.fill" : "pin",
                                help: pinned ? String(localized: "The toolbar stays on screen. Click to let it hide.")
                                             : String(localized: "Keep the toolbar on screen"),
                                action: togglePin)
                Menu {
                    Button("Stop Playing", action: end)
                    Button("Stop and Turn Off \(consoleName)", action: endAndRest)
                } label: {
                    Label("End", systemImage: "xmark")
                        .labelStyle(.iconOnly)
                        .font(.body.weight(.semibold))
                        .frame(width: 18, height: 18)
                        .glassCircleLabel()
                } primaryAction: {
                    end()
                }
                .menuIndicator(.hidden)
                .disabled(turningOff)
                .glassCircle(menu: true)
                .help("Stop playing. Click and hold for more.")
            }
            .barBackdrop()
        }
    }
}

#if os(macOS)
/// Where rp-media reports the overlay's buttons (`overlay_set_actions`): from the thread that
/// draws, on to `handler` on the main thread.
final class OverlayActionRouter: OverlayActions, @unchecked Sendable {
    @MainActor var handler: ((String, CGRect) -> Void)?

    nonisolated init() {}

    func onAction(id: String, x: Float, y: Float, width: Float, height: Float) {
        let frame = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width), height: CGFloat(height))
        Task { @MainActor in self.handler?(id, frame) }
    }
}

/// The actions of `PopMenu` rows the overlay draws, by the id each is sent as: its path in the
/// menu, so the same row keeps its id however often the menu is made again.
final class OverlayRuns {
    private var runs: [String: () -> Void] = [:]

    nonisolated init() {}

    func removeAll() { runs.removeAll() }

    /// Runs the row sent as `id`; false when no row has it.
    func run(_ id: String) -> Bool {
        guard let run = runs[id] else { return false }
        run()
        return true
    }

    /// `sections` as the overlay draws them, submenus made now; each row's action kept here.
    func sections(_ sections: [PopMenu.Section], prefix: String) -> [OverlayState.Section] {
        sections.enumerated().map { i, section in
            OverlayState.Section(title: section.title, tiles: section.tiles, items: section.items.enumerated().map { j, item in
                let id = "\(prefix).\(i).\(j)"
                if let run = item.run { runs[id] = run }
                return OverlayState.Item(id: id, title: item.title, icon: item.symbol, caption: item.caption,
                                         checked: item.checked, enabled: item.enabled, keepsOpen: item.keepsOpen,
                                         submenu: item.submenu.map { self.sections($0(), prefix: id) } ?? [])
            })
        }
    }
}

#endif

/// Time since `since` as a timer reads it: m:ss, or h:mm:ss past the hour.
func playingTime(since: Date) -> String {
    let seconds = max(0, Int(Date().timeIntervalSince(since)))
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60)
    return h > 0 ? String(format: "%d:%02d:%02d", h, m, s) : String(format: "%d:%02d", m, s)
}

enum BatteryGlyph {
    /// Needs charging or new batteries. Judged on the whole percent shown, so "20%" is never low.
    static func isLow(level: Float, charging: Bool) -> Bool {
        !charging && (level * 100).rounded() < 20
    }

    static func name(level: Float, charging: Bool) -> String {
        if charging { return "battery.100percent.bolt" }
        return switch level {
        case ..<0.13: "battery.0percent"
        case ..<0.38: "battery.25percent"
        case ..<0.63: "battery.50percent"
        case ..<0.88: "battery.75percent"
        default: "battery.100percent"
        }
    }
}

/// The verdict's advice; a great verdict gives way to the live grade once the round trip slips.
private func connectionStatus(_ check: NetCheck?, rttMs: Double) -> String {
    let live = LinkInfo.Quality(rttMs: rttMs)
    if let check, check.grade != .great || check.fix == .turnOffVpn || live == .excellent { return check.advice }
    return live.label
}

/// Everything about the stream in one glance, opened from the status in the bar.
/// Plain labels on the left, values on the right, like a Mac's Get Info panel.
private struct StreamDetails: View {
    let stats: StreamStats
    let netCheck: NetCheck?
    let route: PlayRoute?
    let picture: String
    let quality: StreamQuality
    let setQuality: @MainActor (StreamQuality) -> Void
    let pad: Controllers.Pad?
    let playingSince: Date?
    #if os(iOS)
    /// The form's measured height; an iOS Form has no height of its own.
    @State private var height: CGFloat = 420
    #endif

    /// Until the first report lands every figure is zero; show a dash, not a fake reading.
    private var measured: Bool { stats.fps > 0 && stats.rttMs.isFinite }

    var body: some View {
        #if os(macOS)
        if SystemCorner.hasGlass { form } else { cards }
        #else
        form
        #endif
    }

    private var form: some View {
        Form {
            Section {
                pictureRows
            } footer: {
                pictureNote
            }
            Section {
                linkRows
            } footer: {
                linkNote
            }
            if pad != nil || playingSince != nil {
                Section { sessionRows }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        #if os(iOS)
        // fixedSize collapses an iOS Form to zero height, so the popover never showed on iPad:
        // size it to what the form measures instead.
        .onScrollGeometryChange(for: CGFloat.self, of: { $0.contentSize.height }) { _, h in
            if h > 0 { height = h }
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(width: 360, height: height)
        .presentationCompactAdaptation(.popover)
        #else
        .scrollDisabled(true)
        .frame(width: 320)
        .fixedSize(horizontal: false, vertical: true)
        #endif
    }

    #if os(macOS)
    /// Before glass the system outlines each group of a grouped form; here the same rows sit on
    /// plain cards, with no outline.
    private var cards: some View {
        VStack(alignment: .leading, spacing: 8) {
            card { pictureRows }
            pictureNote.padding(.horizontal, 12).padding(.bottom, 6)
            card { linkRows }
            linkNote.padding(.horizontal, 12).padding(.bottom, 6)
            if pad != nil || playingSince != nil { card { sessionRows } }
        }
        .labeledContentStyle(CardRowStyle())
        .padding(16)
        .frame(width: 320)
        .fixedSize(horizontal: false, vertical: true)
    }

    private func card(@ViewBuilder _ rows: () -> some View) -> some View {
        VStack(spacing: 10) { rows() }
            .padding(.horizontal, 12)
            .padding(.vertical, 11)
            .cardSurface()
    }
    #endif

    @ViewBuilder private var pictureRows: some View {
        LabeledContent("Picture") {
            Picker("Picture", selection: Binding(get: { quality }, set: { setQuality($0) })) {
                ForEach(StreamQuality.allCases, id: \.self) { Text($0.title).tag($0) }
            }
            .labelsHidden()
            .fixedSize()
        }
        LabeledContent("Resolution", value: picture)
    }

    private var pictureNote: some View {
        Text("Changing the picture pauses it for a few seconds. Your game keeps running.")
            .font(.footnote)
            .foregroundStyle(.secondary)
    }

    @ViewBuilder private var linkRows: some View {
        if let route {
            LabeledContent("Connection") { Label(route.title, systemImage: route.symbol) }
        }
        LabeledContent("Delay") {
            if measured {
                let delay = Text("\(stats.rttMs.formatted(.number.precision(.fractionLength(0)))) ms").monospacedDigit()
                let grade = Text(LinkInfo.Quality(rttMs: stats.rttMs).label).foregroundStyle(.tertiary)
                Text("\(delay)  \(grade)")
            } else {
                Text("–")
            }
        }
        LabeledContent("Frame rate", value: !measured ? "–"
            : stats.fpsGenerated > 0 ? "\(stats.fps) fps · \(stats.fpsGenerated) made smoother"
            : "\(stats.fps) fps")
        LabeledContent("Data", value: measured ? "\(stats.mbps.formatted(.number.precision(.fractionLength(1)))) Mbps" : "–")
    }

    @ViewBuilder private var linkNote: some View {
        if let netCheck {
            Text(netCheck.advice).font(.footnote).foregroundStyle(.secondary)
        }
    }

    @ViewBuilder private var sessionRows: some View {
        if let pad {
            LabeledContent("Controller", value: pad.displayName)
            if let level = pad.battery {
                LabeledContent("Battery") {
                    let percent = Text(level, format: .percent.precision(.fractionLength(0))).monospacedDigit()
                    let charging = Text(pad.charging ? "  Charging" : "").foregroundStyle(.tertiary)
                    Text("\(percent)\(charging)")
                }
            }
        }
        if let playingSince {
            LabeledContent("Playing for") {
                Text(playingSince, style: .timer).monospacedDigit()
            }
        }
    }
}

#if os(macOS)
/// A row on a card: the name on the left, quieter, and the value on the right.
private struct CardRowStyle: LabeledContentStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 12) {
            configuration.label.foregroundStyle(.secondary)
            Spacer(minLength: 0)
            configuration.content.multilineTextAlignment(.trailing)
        }
    }
}
#endif

extension StreamQuality {
    /// Same words as Settings.
    var title: String {
        switch self {
        case .auto: String(localized: "Automatic")
        case .light: String(localized: "Smooth")
        case .balanced: String(localized: "Balanced")
        case .sharp: String(localized: "Sharp")
        }
    }
}

/// Over the last frame while the stream restarts with a new Picture or HDR setting.
private struct SwitchingPicture: View {
    let to: String
    @State private var shown = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            // Frosts the frozen frame; the dim keeps the words readable on bright scenes.
            Rectangle().fill(.ultraThinMaterial).opacity(0.6).ignoresSafeArea()
            Rectangle().fill(.black.opacity(0.3)).ignoresSafeArea()
            VStack(spacing: 10) {
                ProgressView().controlSize(.large)
                Text("Switching to \(to)…")
                    .font(.title3.weight(.semibold))
                    .padding(.top, 6)
                Text("Back in a few seconds. Your game keeps running.")
                    .foregroundStyle(.secondary)
            }
            .opacity(shown ? 1 : 0)
            .scaleEffect(shown || reduceMotion ? 1 : 0.96)
            .offset(y: shown || reduceMotion ? 0 : 8)
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isModal)
        .onAppear {
            withAnimation(.smooth(duration: 0.35).delay(0.1)) { shown = true }
            AccessibilityNotification.Announcement(String(localized: "Switching to \(to). Back in a few seconds.")).post()
        }
    }
}

#if os(macOS)
/// Logs what the game window is shown at, on change only, to read against the 1 Hz video
/// line: the rate the window's display link really ticks at (counted over a second), the
/// screen's top rate and refresh range, and whether the window is visible and key and
/// Couchjet active. The link doesn't tick while the window is hidden or on no display
/// (NSWindow.h), so a change in visibility or focus is logged when it's told.
@MainActor
final class RefreshLog: NSObject {
    private var link: CADisplayLink?
    private weak var window: NSWindow?
    private var ticks = 0
    private var since: CFTimeInterval = 0
    private var linkHz = 0 // the stable 10 Hz bucket, what the line logs
    private var candidateHz = 0 // a different bucket seen on the last measurement(s)
    private var candidateRuns = 0
    private var logged = ""
    private var ended = false

    /// Follows `window` (a new one gets a new link) and logs if anything changed.
    func watch(_ window: NSWindow?) {
        guard !ended else { return } // a visibility update during teardown must not start a link nobody stops
        if window !== self.window {
            stop()
            self.window = window
            if let window {
                let link = window.displayLink(target: self, selector: #selector(tick(_:)))
                link.add(to: .main, forMode: .common)
                self.link = link
            }
        }
        report()
    }

    /// The view is gone: stop for good.
    func end() {
        ended = true
        stop()
    }

    private func stop() {
        link?.invalidate()
        link = nil
        window = nil
        (ticks, since, linkHz, candidateHz, candidateRuns) = (0, 0, 0, 0, 0)
    }

    @objc private func tick(_ link: CADisplayLink) {
        guard since > 0, link.timestamp - since < 2 else {
            (ticks, since) = (0, link.timestamp) // first tick, or back from a pause
            return
        }
        ticks += 1
        let elapsed = link.timestamp - since
        guard elapsed >= 1 else { return }
        // The measured rate jitters (45-65 Hz on a 60 Hz screen), so the stable value is the
        // nearest 10 Hz, replaced only once a different bucket repeats on 2 measurements in a row.
        let bucket = Int((Double(ticks) / elapsed / 10).rounded()) * 10
        (ticks, since) = (0, link.timestamp)
        if bucket == linkHz {
            candidateRuns = 0
        } else {
            candidateRuns = bucket == candidateHz ? candidateRuns + 1 : 1
            candidateHz = bucket
            guard candidateRuns >= 2 else { return }
            (linkHz, candidateRuns) = (bucket, 0)
        }
        report()
    }

    private func report() {
        guard let window else { return }
        let screen = window.screen
        let visible = window.occlusionState.contains(.visible)
        // A hidden window's link pauses, so its last rate would be stale.
        let line = "refresh: link=\(visible ? linkHz : 0)Hz screenMax=\(screen?.maximumFramesPerSecond ?? 0)Hz "
            + "interval=\(ms(screen?.minimumRefreshInterval))-\(ms(screen?.maximumRefreshInterval))ms "
            + "visible=\(visible) key=\(window.isKeyWindow) "
            + "active=\(NSApp.isActive)"
        guard line != logged else { return }
        logged = line
        streamLog.info("\(line, privacy: .public)")
    }

    private func ms(_ seconds: TimeInterval?) -> String {
        String(format: "%.1f", (seconds ?? 0) * 1000)
    }
}
#endif

/// Performance Monitor › Metal HUD: drawn here in the look of Apple's (the system's own can't be
/// turned on for one layer on macOS 15), from the engine's figures.
private struct MetalStyleHUD: View {
    let stats: StreamStats
    let picture: String?
    /// Frame rate, a reading a second, for the last minute.
    @State private var history: [Int] = []

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(alignment: .firstTextBaseline) {
                Text(verbatim: "\(stats.fps)").font(.system(size: 26, weight: .semibold, design: .monospaced))
                Text(verbatim: "FPS").foregroundStyle(.secondary)
                Spacer()
                Text(verbatim: stats.fps > 0 ? String(format: "%.2f ms", 1000 / Double(stats.fps)) : "– ms")
            }
            graph.frame(height: 34)
            row("Picture", picture ?? "–")
            row("Network", "\(stats.fpsNet) fps · \(stats.mbps.formatted(.number.precision(.fractionLength(1)))) Mbps")
            row("RTT", String(format: "%.1f ms", stats.rttMs))
            row("Receive", String(format: "%.1f ms", stats.receiveMs))
            row("Decode", String(format: "%.1f ms", stats.decodeMs))
            row("Display", String(format: "%.1f ms", stats.displayMs))
            row("Dropped", "\(stats.framesDropped) · \(String(localized: "late")) \(stats.framesLate)")
            row("Loss", String(format: "%.1f%%", stats.lossPct))
        }
        .font(.system(size: 11, design: .monospaced))
        .foregroundStyle(.white)
        .padding(10)
        .frame(width: 230)
        .background(.black.opacity(0.62), in: .rect(cornerRadius: 10))
        .onChange(of: stats, initial: true) { _, s in history = Array((history + [s.fps]).suffix(60)) }
    }

    private func row(_ name: LocalizedStringKey, _ value: String) -> some View {
        HStack {
            Text(name).foregroundStyle(.secondary)
            Spacer()
            Text(verbatim: value)
        }
    }

    /// Frame rate over the last minute, green near its best and red where it fell.
    private var graph: some View {
        Canvas { ctx, size in
            let top = max(Double(history.max() ?? 1), 1)
            let w = size.width / 60
            for (i, fps) in history.enumerated() {
                let h = max(1, size.height * Double(fps) / top)
                let bar = CGRect(x: size.width - Double(history.count - i) * w, y: size.height - h, width: w - 1, height: h)
                ctx.fill(Path(bar), with: .color(Double(fps) >= top * 0.9 ? .green : Double(fps) >= top * 0.6 ? .yellow : .red))
            }
        }
        .background(.white.opacity(0.06))
    }
}
