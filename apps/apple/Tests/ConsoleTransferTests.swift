import Foundation
import Testing
@testable import Couchjet

struct ConsoleTransferTests {
    /// The shape another Remote Play app exports: one entry under the console's name.
    @Test func readsAnotherAppsFile() throws {
        let key = Data(repeating: 7, count: 16).base64EncodedString()
        let json = """
        {"Den": {"hostName": "Den", "hostAddr": "192.168.1.30", "target": "1000100",
                 "rpRegistKey": "\(key)", "rpKey": "\(key)", "rpKeyType": 2, "videoFps": 60,
                 "refreshToken": "ignored"},
         "Bad": {"hostName": 3},
         "Old": {"hostName": "Old", "hostAddr": "192.168.1.31", "target": "1000", "rpKey": "short"}}
        """
        let entries = try #require(ConsoleTransfer.decode(Data(json.utf8)))
        #expect(entries.map(\.hostName) == ["Den", "Old"])
        #expect(entries[0].keys?.regist == Data(repeating: 7, count: 16))
        #expect(entries[0].targetName == "Ps5_1")
        #expect(entries[1].keys == nil)
        #expect(entries[1].targetName == "Ps4_10")
        #expect(ConsoleTransfer.decode(Data("[1]".utf8)) == nil)
    }

    @Test func exportReadsBackWithoutSecretsForUnpairedConsoles() throws {
        let console = Console(id: "aabbccddeeff", name: "Den", model: .ps5, address: "192.168.1.30",
                              firmware: "", state: .ready, runningApp: nil, isPaired: false, link: nil)
        let entries = try #require(ConsoleTransfer.decode(ConsoleTransfer.encode([console])))
        #expect(entries.map(\.hostAddr) == ["192.168.1.30"])
        #expect(entries[0].keys == nil)
        #expect(entries[0].target == "1000100")
    }

    /// Only fields Couchjet has a value for: nothing made up, no keys for a console not set up.
    @Test func exportWritesOnlyWhatCouchjetHas() throws {
        let settings = try #require(UserDefaults(suiteName: "ConsoleTransferTests"))
        settings.removePersistentDomain(forName: "ConsoleTransferTests")
        settings.set(StreamQuality.light.rawValue, forKey: SettingKey.quality)
        let console = Console(id: "aabbccddeeff", name: "Den", model: .ps5, address: "192.168.1.30",
                              firmware: "", state: .ready, runningApp: nil, isPaired: false, link: nil)
        let data = ConsoleTransfer.encode([console], settings: settings)
        let file = try #require(JSONSerialization.jsonObject(with: data) as? [String: [String: Any]])
        let den = try #require(file["Den"])
        let made: Set = ["hostName", "hostAddr", "target", "streamingDecoder", "videoFps", "bitRate",
                         "videoWidth", "videoHeight", "videoResolution", "remoteKeyboardInput"]
        let account: Set = ["psnAccountId", "psnOnlineId"]
        #expect(Set(den.keys).subtracting(account) == made)
        #expect(den["videoResolution"] as? String == "540p" && den["videoWidth"] as? Int == 960)
        #expect(den["bitRate"] as? Int == 6_000)
    }

    /// A console's own settings win over Settings; unset ones follow it; 0 Mbps means Automatic.
    @Test func aConsolesOwnSettingsWinOverSettings() throws {
        let settings = try #require(UserDefaults(suiteName: "ConsoleProfileTests"))
        settings.removePersistentDomain(forName: "ConsoleProfileTests")
        #expect(ConsoleProfile.load("a", from: settings) == ConsoleProfile())
        ConsoleProfile(fps: 30, quality: .light, bitrateMbps: 20, hdr: false).save("a", to: settings)
        let own = ConsoleProfile.load("a", from: settings)
        #expect(own.fps == 30 && own.quality == .light && own.hdr == false)
        #expect(own.bitrateKbps(manual: false, mbps: 15) == 20_000)
        #expect(ConsoleProfile(bitrateMbps: 0).bitrateKbps(manual: true, mbps: 15) == nil)
        #expect(ConsoleProfile().bitrateKbps(manual: true, mbps: 15) == 15_000)
        // Export uses them for that console only.
        let console = Console(id: "a", name: "Den", model: .ps5, address: "192.168.1.30",
                              firmware: "", state: .ready, runningApp: nil, isPaired: false, link: nil)
        let data = ConsoleTransfer.encode([console], settings: settings)
        let den = try #require((JSONSerialization.jsonObject(with: data) as? [String: [String: Any]])?["Den"])
        #expect(den["videoFps"] as? Int == 30 && den["bitRate"] as? Int == 20_000)
        #expect(den["videoResolution"] as? String == "540p" && den["streamingDecoder"] as? String == "HEVC")
        // Back to nothing set: no entry is kept.
        ConsoleProfile().save("a", to: settings)
        #expect(settings.object(forKey: "console.profile.a") == nil)
    }

    /// A name the person gave stays when the console answers a search with its own.
    @Test func aNameOfThePersonsOwnSurvivesASearch() {
        var mine = Console(id: "a", name: "Mine", model: .ps5, address: "192.168.1.30",
                           firmware: "", state: .unreachable, runningApp: nil, isPaired: true, link: nil)
        mine.renamed = true
        let fresh = Console(id: "a", name: "PS5-916", model: .ps5, address: "192.168.1.44",
                            firmware: "", state: .ready, runningApp: nil, isPaired: true, link: nil)
        let merged = KnownConsoles.merge([fresh], into: [mine])
        #expect(merged.map(\.name) == ["Mine"] && merged[0].address == "192.168.1.44")
        let kept = KnownConsoles.decode(KnownConsoles.encode(merged))
        #expect(kept.first?.renamed == true)
    }

    /// The sign-in is exported only for the account in use, and read back from the file.
    @Test func theSignInGoesWithTheFile() throws {
        let settings = try #require(UserDefaults(suiteName: "ConsoleTransferTests"))
        let console = Console(id: "a", name: "Den", model: .ps5, address: "192.168.1.30",
                              firmware: "", state: .ready, runningApp: nil, isPaired: false, link: nil)
        let other = ConsoleTransfer.encode([console], settings: settings, signIn: ("token", "not-this-account"))
        #expect(ConsoleTransfer.decode(other)?.first?.refreshToken == nil)
        let json = #"{"Den": {"hostName": "Den", "hostAddr": "192.168.1.30", "refreshToken": "token"}}"#
        #expect(ConsoleTransfer.decode(Data(json.utf8))?.first?.refreshToken == "token")
    }
}
