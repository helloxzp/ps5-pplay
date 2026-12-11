import GameController
import SwiftUI

/// Off, or on at a strength: vibration and the adaptive triggers alike. Stored as the switch and
/// the strength each always had (`SettingKey.haptics` with `vibrationStrength`,
/// `adaptiveTriggers` with `triggerStrength`), so nothing moves.
enum FeedbackLevel: String, SettingOption {
    case off, light, medium, strong
    var id: Self { self }

    var title: String {
        switch self {
        case .off: String(localized: "Disabled")
        case .light: String(localized: "Weak")
        case .medium: String(localized: "Medium")
        case .strong: String(localized: "Strong")
        }
    }

    /// The level a switch and its strength amount to.
    init(on: Bool, strength: VibrationStrength) {
        self = on ? FeedbackLevel(rawValue: strength.rawValue) ?? .strong : .off
    }

    /// The strength to keep when it is on; nil when off.
    var strength: VibrationStrength? { VibrationStrength(rawValue: rawValue) }

    /// The level stored under `switchKey` and `strengthKey`.
    static func stored(_ switchKey: String, _ strengthKey: String, in defaults: UserDefaults = .standard) -> FeedbackLevel {
        FeedbackLevel(on: defaults.object(forKey: switchKey) as? Bool ?? true,
                      strength: defaults.string(forKey: strengthKey).flatMap(VibrationStrength.init) ?? .strong)
    }
}

/// What the console gets of the pad's motion sensors.
enum GyroFeedback: String, SettingOption {
    case off, controller, corrected
    var id: Self { self }

    var title: String {
        switch self {
        case .off: String(localized: "Disabled")
        case .controller: String(localized: "Controller Gyroscope")
        case .corrected: String(localized: "Controller Gyroscope, Corrected")
        }
    }

    var note: String? {
        switch self {
        case .off: String(localized: "The console gets no motion, as if the controller had no sensors.")
        case .controller: String(localized: "Games that aim or steer by tilting the controller get its motion as it is.")
        case .corrected: String(localized: "The same, less the drift measured by Gyroscope Calibration, so a still controller reads still.")
        }
    }

    /// The pad's motion as the console gets it.
    func apply(to state: inout EngineController, bias: [Float]) {
        switch self {
        case .off:
            state.gyro = []
            state.accel = []
        case .controller:
            break
        case .corrected:
            guard state.gyro.count == 3, bias.count == 3 else { return }
            state.gyro = zip(state.gyro, bias).map { $0 - $1 }
        }
    }
}

/// What the console gets of the touchpad. Which button a press is: Settings › Buttons.
enum TouchpadFeedback: String, SettingOption {
    case full, pressOnly
    var id: Self { self }

    var title: String {
        switch self {
        case .full: String(localized: "Full Touch")
        case .pressOnly: String(localized: "Touchpad Press Only")
        }
    }

    var note: String? {
        switch self {
        case .full: String(localized: "Swipes and presses reach the game.")
        case .pressOnly: String(localized: "Only a press of the touchpad reaches the game, so a resting thumb moves nothing.")
        }
    }

    func apply(to state: inout EngineController) {
        if self == .pressOnly { state.touches = [] }
    }
}

/// How the sticks are read near their centre.
enum StickCorrection: String, SettingOption {
    case none, zeroing
    var id: Self { self }

    /// The centre left out by Zeroing on a pad the drift check hasn't measured.
    static let zeroingDeadzone: Float = 0.08

    var title: String {
        switch self {
        case .none: String(localized: "No Correction")
        case .zeroing: String(localized: "Zeroing Correction")
        }
    }

    var note: String? {
        switch self {
        case .none: String(localized: "Every movement of the sticks reaches the game.")
        case .zeroing: String(localized: "A stick near its centre reads as centred, so a worn stick doesn't creep. The drift check's own measure wins where it has one.")
        }
    }
}

/// Gyroscope Calibration: the pad's rotation while it lies still, kept as the drift that
/// `GyroFeedback.corrected` takes off.
@MainActor
enum GyroCalibration {
    static let seconds = 2.0

    /// Samples the first pad with a gyroscope for `seconds`. A line for the person.
    static func run(_ defaults: UserDefaults = .standard) async -> String {
        guard let motion = GCController.controllers().compactMap(\.motion).first(where: \.hasRotationRate) else {
            return String(localized: "No controller with a gyroscope is connected.")
        }
        let wasActive = motion.sensorsActive
        motion.sensorsActive = true
        defer { motion.sensorsActive = wasActive }
        try? await Task.sleep(for: .milliseconds(200))
        var sum: [Double] = [0, 0, 0], n = 0.0
        let end = ContinuousClock.now + .seconds(seconds)
        while ContinuousClock.now < end {
            let r = motion.rotationRate
            sum[0] += r.x; sum[1] += r.y; sum[2] += r.z
            n += 1
            try? await Task.sleep(for: .milliseconds(10))
        }
        guard n > 0 else { return String(localized: "The gyroscope didn't answer. Try again.") }
        defaults.set(sum.map { Float($0 / n) }, forKey: SettingKey.gyroBias)
        defaults.set(GyroFeedback.corrected.rawValue, forKey: SettingKey.gyroFeedback)
        return String(localized: "Gyroscope calibrated. Corrected motion is on.")
    }
}

/// Gyroscope Calibration, as a window of its own on the Mac and a sheet on iPad: the pad's name,
/// what to do, and one button that starts it.
struct GyroCalibrationView: View {
    static let windowID = "gyroCalibration"

    @Environment(\.dismiss) private var dismiss
    @State private var running = false
    @State private var result: String?

    private var padName: String {
        GCController.controllers().first { $0.motion?.hasRotationRate == true }?.vendorName
            ?? String(localized: "No controller with a gyroscope")
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(padName)
                .font(.title3)
                .padding(.top, 24)
            Text(result ?? String(localized: "Connect the DualSense controller and lay it still on a flat surface, then click Calibrate to calibrate the controller's gyroscope."))
                .font(.callout)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 340)
                .padding(.top, 14)
            Spacer(minLength: 16)
            // The wait in the middle, the button where it stays.
            ProgressView()
                .controlSize(.small)
                .opacity(running ? 1 : 0)
            Spacer(minLength: 16)
            Button(String(localized: "Calibrate")) {
                running = true
                result = String(localized: "Calibrating… Keep the controller still.")
                Task {
                    result = await GyroCalibration.run()
                    running = false
                }
            }
            // The same button as the other full-screen pages' main one.
            .glassProminentCapsuleButton()
            .controlSize(.large)
            .keyboardShortcut(.defaultAction)
            .disabled(running)
            .padding(.bottom, 24)
        }
        .padding(.horizontal, 24)
        .frame(width: 420, height: 260)
    }
}

/// Game volume as a multiple of what the console sends, 0.1x to 2x (rp-audio's `MAX_VOLUME`):
/// above 1x the game is made louder.
enum GameVolume {
    static let max = 2.0
    /// The Game menu's steps, loudest first.
    static let steps: [Double] = stride(from: 20, through: 1, by: -1).map { Double($0) / 10 }

    static func title(_ volume: Double) -> String { String(format: "%.1fx", volume) }

    /// The step nearest `volume`, so a level set with the slider still shows a check mark.
    static func nearest(_ volume: Double) -> Double {
        steps.min { abs($0 - volume) < abs($1 - volume) } ?? 1
    }
}

/// The game's sound for the Game menu: its volume, muting, and muting while another app is in front.
struct SoundMenu: View {
    @AppStorage(SettingKey.soundVolume) private var volume = 1.0
    @AppStorage(SettingKey.soundMuted) private var muted = false
    @AppStorage(SettingKey.muteInBackground) private var muteInBackground = false

    var body: some View {
        Menu(String(localized: "Volume Settings")) {
            Picker(String(localized: "Volume"), selection: Binding(get: { GameVolume.nearest(volume) }, set: { volume = $0 })) {
                ForEach(GameVolume.steps, id: \.self) { Text(GameVolume.title($0)).tag($0) }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        }
        Toggle(String(localized: "Mute Game Sound"), isOn: $muted)
            .keyboardShortcut("m", modifiers: [.command, .control])
        Toggle(String(localized: "Mute When in the Background"), isOn: $muteInBackground)
    }
}

/// The controller's feedback options, for Settings › Controller and the Game menu.
struct ControllerOptionPickers: View {
    var asMenu = false
    /// Trigger Feedback only on a pad that has adaptive triggers (a DualSense).
    var hasAdaptiveTriggers = true

    @AppStorage(SettingKey.haptics) private var haptics = true
    @AppStorage(SettingKey.vibrationStrength) private var vibration = VibrationStrength.strong
    @AppStorage(SettingKey.adaptiveTriggers) private var triggers = true
    @AppStorage(SettingKey.triggerStrength) private var triggerStrength = VibrationStrength.strong
    @AppStorage(SettingKey.gyroFeedback) private var gyro = GyroFeedback.controller
    @AppStorage(SettingKey.touchpadFeedback) private var touchpad = TouchpadFeedback.full
    @AppStorage(SettingKey.stickCorrection) private var stick = StickCorrection.none
    #if os(macOS)
    @Environment(\.openWindow) private var openWindow
    #else
    @State private var calibrating = false
    #endif
    private var rows: OptionControls { OptionControls(asMenu: asMenu) }

    private func level(_ on: Binding<Bool>, _ strength: Binding<VibrationStrength>) -> Binding<FeedbackLevel> {
        Binding(get: { FeedbackLevel(on: on.wrappedValue, strength: strength.wrappedValue) },
                set: { level in
                    on.wrappedValue = level != .off
                    if let s = level.strength { strength.wrappedValue = s }
                })
    }

    var body: some View {
        rows.choice(String(localized: "Vibration Feedback"), "rumble", level($haptics, $vibration))
        if hasAdaptiveTriggers {
            rows.choice(String(localized: "Trigger Feedback"), "triggerFeedback", level($triggers, $triggerStrength))
        }
        if asMenu {
            Menu(String(localized: "Gyroscope Feedback")) {
                rows.picker(String(localized: "Gyroscope Feedback"), "gyroFeedback", $gyro, titled: false)
                Divider()
                calibrate
            }
        } else {
            rows.choice(String(localized: "Gyroscope Feedback"), "gyroFeedback", $gyro)
            calibrate
        }
        rows.choice(String(localized: "Touchpad Feedback"), "touchpadFeedback", $touchpad)
        rows.choice(String(localized: "Stick Correction"), "stickCorrection", $stick)
    }

    /// Opens Gyroscope Calibration: its window on the Mac, a sheet on iPad.
    private var calibrate: some View {
        #if os(macOS)
        Button(String(localized: "Gyroscope Calibration…")) { openWindow(id: GyroCalibrationView.windowID) }
        #else
        Button(String(localized: "Gyroscope Calibration…")) { calibrating = true }
            .sheet(isPresented: $calibrating) { GyroCalibrationView() }
        #endif
    }
}
