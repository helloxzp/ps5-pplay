import Foundation
import Testing
@testable import Couchjet

struct ControllerOptionsTests {
    private func pad() -> EngineController {
        EngineController(buttons: 0, leftX: 0, leftY: 0, rightX: 0, rightY: 0, l2: 0, r2: 0,
                         gyro: [0.1, -0.2, 0.3], accel: [0, 1, 0],
                         touches: [EngineTouch(slot: 0, x: 0.1, y: 0.2)])
    }

    /// A switch and a strength read as one level, and back.
    @Test func feedbackLevelIsTheSwitchAndTheStrength() {
        #expect(FeedbackLevel(on: false, strength: .strong) == .off)
        #expect(FeedbackLevel(on: true, strength: .light) == .light)
        #expect(FeedbackLevel.medium.strength == .medium && FeedbackLevel.off.strength == nil)
        let defaults = UserDefaults(suiteName: "FeedbackLevel")!
        defaults.removePersistentDomain(forName: "FeedbackLevel")
        #expect(FeedbackLevel.stored("on", "strength", in: defaults) == .strong, "on and strong until set")
        defaults.set(false, forKey: "on")
        #expect(FeedbackLevel.stored("on", "strength", in: defaults) == .off)
    }

    @Test func gyroIsSentAsItIsLessTheDriftOrNotAtAll() {
        var s = pad()
        GyroFeedback.controller.apply(to: &s, bias: [1, 1, 1])
        #expect(s.gyro == [0.1, -0.2, 0.3])
        GyroFeedback.corrected.apply(to: &s, bias: [0.1, -0.2, 0.3])
        #expect(s.gyro.allSatisfy { abs($0) < 0.0001 })
        GyroFeedback.off.apply(to: &s, bias: [])
        #expect(s.gyro.isEmpty && s.accel.isEmpty)
    }

    @Test func touchpadPressOnlyDropsTheTouches() {
        var s = pad()
        TouchpadFeedback.full.apply(to: &s)
        #expect(s.touches.count == 1)
        TouchpadFeedback.pressOnly.apply(to: &s)
        #expect(s.touches.isEmpty)
    }

    @Test func triggerFeedbackScalesTheGamesEffect() {
        #expect(TriggerEffect.feedback(start: 0.2, strength: 1).scaled(0.4) == .feedback(start: 0.2, strength: 0.4))
        #expect(TriggerEffect.feedbackZones([1, 0.5]).scaled(0.5) == .feedbackZones([0.5, 0.25]))
        #expect(TriggerEffect.off.scaled(0.7) == .off)
    }
}
