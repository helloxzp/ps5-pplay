import SwiftUI

/// One setting with a fixed set of choices, listed by its title. Stored in Settings, chosen in
/// Settings, the Game menu or the quick menu (`OptionControls`).
protocol SettingOption: CaseIterable, Hashable, Identifiable, Sendable where AllCases == [Self] {
    var title: String { get }
    /// Under the row in Settings, for the choice made.
    var note: String? { get }
    /// The choices in groups, each under its title in a menu.
    static var sections: [(title: String?, cases: [Self])] { get }
}

extension SettingOption {
    var note: String? { nil }
    static var sections: [(title: String?, cases: [Self])] { [(nil, allCases)] }
}

/// How the stream's range is read. Automatic trusts the stream's full-range flag.
enum ColorRange: Int, SettingOption {
    case auto, limited, full
    var id: Self { self }

    var title: String {
        switch self {
        case .auto: String(localized: "Automatic")
        case .limited: String(localized: "Limited Range")
        case .full: String(localized: "Full Range")
        }
    }
}

/// The gamut an SDR picture is shown in. Standard (BT.709, as the console sends it) is accurate.
enum ColorGamut: Int, SettingOption {
    case standard, sRGB, displayP3, adobeRGB, vivid
    var id: Self { self }

    var title: String {
        switch self {
        case .standard: String(localized: "Standard")
        case .sRGB: "sRGB"
        case .displayP3: "Display P3"
        case .adobeRGB: "Adobe RGB"
        case .vivid: String(localized: "Vivid")
        }
    }
}

enum PictureColor {
    /// The integer rp-media reads from the layer (`rpColor`, `rpColorHdr`): `range + 4 * gamut`.
    static func layerCode(_ range: ColorRange, _ gamut: ColorGamut = .standard) -> Int {
        range.rawValue + 4 * gamut.rawValue
    }
}

/// MetalFX enlarges the picture: to the window's own pixels, or to a fixed number of rows that
/// the screen then scales. It took over the old "Cleaner picture when enlarged" switch (`window`).
enum SuperResolution: Int, SettingOption {
    // Raw values are what Settings stores; the order here is the menu's.
    case off = 0, window = 6, k2 = 1, k2_5 = 2, k3 = 3, k4 = 4, k5 = 5
    var id: Self { self }

    /// Rows of the whole 16:9 picture; nil follows the window.
    var height: CGFloat? {
        switch self {
        case .off, .window: nil
        case .k2: 1440
        case .k2_5: 1620
        case .k3: 1800
        case .k4: 2160
        case .k5: 2880
        }
    }

    var title: String {
        switch self {
        case .off: String(localized: "Disabled")
        case .window: String(localized: "Match Window")
        case .k2: "2K"
        case .k2_5: "2.5K"
        case .k3: "3K"
        case .k4: "4K"
        case .k5: "5K"
        }
    }
}

/// The picture is drawn at more pixels than the window has and the screen scales it down, for
/// smoother edges. Ignored while Super Resolution sets the size.
enum SuperSampling: Int, SettingOption {
    case off, low, medium, high, ultra
    var id: Self { self }

    var factor: CGFloat {
        switch self {
        case .off: 1
        case .low: 1.25
        case .medium: 1.5
        case .high: 1.75
        case .ultra: 2
        }
    }

    var title: String {
        switch self {
        case .off: String(localized: "Disabled")
        case .low: String(localized: "Low")
        case .medium: String(localized: "Medium")
        case .high: String(localized: "High")
        case .ultra: String(localized: "Ultra")
        }
    }
}

/// How much rp-media sharpens an enlarged SDR picture on the built-in display (`rpSharpen` on the
/// layer, rp-media's `SHARPEN_LEVELS`: ConsoleRemote's four kernels). Stored where the old on/off
/// switch was, so on reads as Low.
enum SharpenLevel: Int, SettingOption {
    case off, low, medium, high, veryHigh
    var id: Self { self }

    var title: String {
        switch self {
        case .off: String(localized: "Disabled")
        case .low: String(localized: "Low")
        case .medium: String(localized: "Medium")
        case .high: String(localized: "High")
        case .veryHigh: String(localized: "Very High")
        }
    }
}

/// How a decoded frame is put on screen, read by rp-media when a game starts (`rpPresent` on the
/// layer, rp-media's `PresentChoice`). Measured on an M4 Max, built-in display at 120 Hz, 1080p60
/// (2026-12-12), frames shown a second and drawable to glass: Direct 60.4 and 22 ms; with Vertical
/// Sync 60.3 and 23 ms; Double Buffered 43.7 and 6 ms; Display Link 59.6 and 42 ms. The display
/// link pinned to 60 Hz showed nothing, and without vertical sync 21 frames a second: not offered.
enum PresentMode: Int, SettingOption {
    // Raw values are what Settings stores and the layer carries; the order here is the menu's.
    case direct = 0, directVSync = 3, doubleBuffered = 1, displayLink = 2
    var id: Self { self }

    var title: String {
        switch self {
        case .direct: String(localized: "Direct")
        case .directVSync: String(localized: "Direct with Vertical Sync")
        case .doubleBuffered: String(localized: "Double Buffered")
        case .displayLink: String(localized: "Display Link")
        }
    }

    var note: String? {
        switch self {
        case .direct: String(localized: "Each frame goes up as soon as it is decoded. The best balance: every frame shown, about 22 ms.")
        case .directVSync: String(localized: "As Direct, but each frame waits for the screen's refresh. No tearing, about 1 ms more.")
        case .doubleBuffered: String(localized: "Two drawables instead of three: about 6 ms, but frames are dropped when one is late.")
        case .displayLink: String(localized: "The screen's own clock paces the frames. The steadiest, about 42 ms.")
        }
    }
}

/// What is shown over the game of how the stream is doing.
enum PerformanceMonitor: Int, SettingOption {
    case off, minimal, detailed, metalHUD
    var id: Self { self }

    var title: String {
        switch self {
        case .off: String(localized: "Off")
        case .minimal: String(localized: "Minimal")
        case .detailed: String(localized: "Detailed")
        case .metalHUD: "Metal HUD"
        }
    }

    var note: String? {
        switch self {
        case .off: nil
        case .minimal: String(localized: "Frame rate, delay and data in a line at the corner of the game.")
        case .detailed: String(localized: "The quick menu's readout, with the time spent on each frame, kept at the corner.")
        case .metalHUD: String(localized: "A panel in the style of Apple's Metal HUD: frame rate, each frame's time by stage, and a graph of the last minute.")
        }
    }
}

enum PictureOptions {
    /// The old "Cleaner picture when enlarged" switch becomes Super Resolution › Match Window.
    /// Once, at launch.
    static func migrate(_ defaults: UserDefaults = .standard) {
        guard defaults.object(forKey: SettingKey.upscale) != nil else { return }
        if defaults.bool(forKey: SettingKey.upscale), defaults.object(forKey: SettingKey.superResolution) == nil {
            defaults.set(SuperResolution.window.rawValue, forKey: SettingKey.superResolution)
        }
        defaults.removeObject(forKey: SettingKey.upscale)
    }
}

/// The picture options, for Settings (rows), the Game menu and the quick menu (submenus): one
/// place, so each option reads the same wherever it is changed. Each reads and writes its
/// setting directly; the video layer follows the settings.
struct PictureOptionPickers: View {
    /// `shape`: Picture fit. `enhance`: the filters and MetalFX. `color` and `present` alone.
    enum Group { case shape, enhance, sharpen, color, present, monitor }
    let group: Group
    var asMenu = false
    /// No HDR switch: the console or the screen can't show HDR.
    var hidesHDRSwitch = false
    private var rows: OptionControls { OptionControls(asMenu: asMenu) }

    @AppStorage(SettingKey.pictureFit) private var fit = PictureFit.fit
    @AppStorage(SettingKey.deband) private var deband = false
    @AppStorage(SettingKey.chroma) private var chroma = false
    @AppStorage(SettingKey.superResolution) private var superResolution = SuperResolution.off
    @AppStorage(SettingKey.superSampling) private var superSampling = SuperSampling.off
    @AppStorage(SettingKey.sharpen) private var sharpen = SharpenLevel.off
    @AppStorage(SettingKey.colorRange) private var range = ColorRange.auto
    @AppStorage(SettingKey.colorGamut) private var gamut = ColorGamut.standard
    @AppStorage(SettingKey.hdrColorRange) private var hdrRange = ColorRange.auto
    @AppStorage(SettingKey.hdr) private var hdrOn = true
    @AppStorage(SettingKey.presentMode) private var present = PresentMode.direct
    @AppStorage(SettingKey.performanceMonitor) private var monitor = PerformanceMonitor.off

    var body: some View {
        switch group {
        case .shape:
            rows.choice(String(localized: "Picture Fit"), "pictureFit", $fit)
        case .enhance:
            // SDR and HDR alike, unlike the MetalFX options below.
            if asMenu {
                Menu(String(localized: "Picture Filters")) { pictureFilters }
            } else {
                pictureFilters
            }
            rows.choice(String(localized: "Super Resolution"), "superResolution", $superResolution)
            rows.choice(String(localized: "Super Sampling"), "superSampling", $superSampling)
        case .sharpen:
            rows.choice(String(localized: "Sharpening"), "sharpen", $sharpen)
        case .color:
            if asMenu {
                Menu("SDR") { sdr }
                Menu("HDR") { hdr }
            } else {
                sdr
                hdr
            }
        case .present:
            rows.choice(String(localized: "Present Mode"), "presentMode", $present)
        case .monitor:
            rows.choice(String(localized: "Performance Monitor"), "performanceMonitor", $monitor)
        }
    }

    @ViewBuilder private var pictureFilters: some View {
        rows.toggle(String(localized: "Smoother Skies and Shadows"),
               String(localized: "Smooths the stepped bands a compressed picture leaves in skies and shadows."),
               "deband", $deband)
        rows.toggle(String(localized: "Crisper Color Edges"),
               String(localized: "Filters the picture's color more finely, for crisper colored text and icons."),
               "chroma", $chroma)
    }

    @ViewBuilder private var sdr: some View {
        rows.picker(asMenu ? String(localized: "Range") : String(localized: "SDR Range"), "colorRange", $range)
        rows.picker(String(localized: "Gamut"), "colorGamut", $gamut)
    }

    /// The switch and how its picture is read, together.
    @ViewBuilder private var hdr: some View {
        if !hidesHDRSwitch {
            rows.toggle(String(localized: "Use HDR"),
                   String(localized: "Brighter highlights and richer color on an HDR screen. Sharpening, Super Resolution and Super Sampling apply to SDR only."),
                   "hdr", $hdrOn)
        }
        rows.picker(asMenu ? String(localized: "Range") : String(localized: "HDR Range"), "hdrColorRange", $hdrRange)
    }
}

/// The rows and menu items every option list is built from: a row in Settings (with its note,
/// and the pad stepping through it), a submenu or inline choices in a menu.
@MainActor
struct OptionControls {
    var asMenu: Bool

    /// A submenu of its own in a menu; a row in Settings.
    @ViewBuilder
    func choice<T: SettingOption>(_ title: String, _ id: String, _ selection: Binding<T>) -> some View {
        if asMenu {
            // The submenu already says what it is: no heading repeating it inside.
            Menu(title) { picker(title, id, selection, titled: false) }
        } else {
            picker(title, id, selection)
        }
    }

    /// In a menu the choices are listed inline with a check mark; in Settings the row says what
    /// the chosen one does, and the pad steps through the choices.
    @ViewBuilder
    func picker<T: SettingOption>(_ title: String, _ id: String, _ selection: Binding<T>,
                                          titled: Bool = true) -> some View {
        let choices = ForEach(T.sections.indices, id: \.self) { i in
            let section = T.sections[i]
            if let title = section.title {
                Section(title) { ForEach(section.cases) { Text($0.title).tag($0) } }
            } else {
                ForEach(section.cases) { Text($0.title).tag($0) }
            }
        }
        if asMenu {
            if titled {
                Picker(title, selection: selection) { choices }.pickerStyle(.inline)
            } else {
                Picker(title, selection: selection) { choices }.pickerStyle(.inline).labelsHidden()
            }
        } else {
            Picker(selection: selection) { choices } label: {
                Text(title)
                if let note = selection.wrappedValue.note { Text(note) }
            }
            .padChoice(id, selection, in: T.allCases)
        }
    }

    @ViewBuilder
    func toggle(_ title: String, _ note: String, _ id: String, _ isOn: Binding<Bool>) -> some View {
        if asMenu {
            Toggle(title, isOn: isOn)
        } else {
            Toggle(isOn: isOn) {
                Text(title)
                Text(note)
            }
            .padToggle(id, isOn)
        }
    }
}
