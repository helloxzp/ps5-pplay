import Foundation
import CoreGraphics
import Testing
@testable import Couchjet

/// Where the 16:9 picture sits for each fit, and how a pinch moves it.
struct PictureFitTests {
    private let iPad = CGSize(width: 1024, height: 768)        // 4:3
    private let iPhone = CGSize(width: 852, height: 393)       // 19.5:9
    private let ultrawide = CGSize(width: 3440, height: 1440)  // 21:9
    private let mac16x10 = CGSize(width: 1728, height: 1080)
    private let tv = CGSize(width: 1920, height: 1080)

    private func near(_ a: CGFloat, _ b: CGFloat, _ tolerance: CGFloat = 0.001) -> Bool { abs(a - b) < tolerance }

    /// How much of the picture is cut off at its left (or top) edge, as a share of its width (height).
    private func trim(_ picture: CGRect, in size: CGSize) -> (x: CGFloat, y: CGFloat) {
        (max(0, -picture.minX) / picture.width, max(0, -picture.minY) / picture.height)
    }

    @Test func fitShowsTheWholePictureCentred() {
        for size in [iPad, iPhone, ultrawide, mac16x10, tv] {
            let r = PictureGeometry.pictureRect(in: size, fit: .fit)
            #expect(r.minX >= -0.001 && r.minY >= -0.001 && r.maxX <= size.width + 0.001 && r.maxY <= size.height + 0.001)
            #expect(near(r.width / r.height, 16 / 9))
            #expect(near(r.midX, size.width / 2) && near(r.midY, size.height / 2))
            // Touches two opposite edges.
            #expect(near(r.width, size.width) || near(r.height, size.height))
        }
    }

    @Test func fillCoversTheScreen() {
        for size in [iPad, iPhone, ultrawide, mac16x10, tv] {
            let r = PictureGeometry.pictureRect(in: size, fit: .fill)
            #expect(r.minX <= 0.001 && r.minY <= 0.001 && r.maxX >= size.width - 0.001 && r.maxY >= size.height - 0.001)
            #expect(near(r.width, size.width) || near(r.height, size.height))
        }
        // A 4:3 iPad loses an eighth of the picture's width at each side.
        #expect(near(trim(PictureGeometry.pictureRect(in: iPad, fit: .fill), in: iPad).x, 0.125))
    }

    @Test func safeZoomNeverTrimsMoreThanTheCap() {
        for size in [iPad, iPhone, ultrawide, mac16x10, tv] {
            let r = PictureGeometry.pictureRect(in: size, fit: .safeZoom)
            let t = trim(r, in: size)
            #expect(t.x <= PictureGeometry.safeTrim + 0.0001 && t.y <= PictureGeometry.safeTrim + 0.0001)
            #expect(r.width >= PictureGeometry.pictureRect(in: size, fit: .fit).width - 0.001)
            #expect(r.width <= PictureGeometry.pictureRect(in: size, fit: .fill).width + 0.001)
        }
        #expect(PictureGeometry.safeTrim == 0.05)
        // A 16:10 Mac needs exactly the cap: no bars, as with Fill.
        let mac = PictureGeometry.pictureRect(in: mac16x10, fit: .safeZoom)
        #expect(mac.minY <= 0.001 && mac.maxY >= 1080 - 0.001)
        // The iPad and the iPhone stop at the cap and keep thinner bars.
        let pad = PictureGeometry.pictureRect(in: iPad, fit: .safeZoom)
        #expect(near(trim(pad, in: iPad).x, 0.05) && pad.minY > 0)
        #expect(pad.height > PictureGeometry.pictureRect(in: iPad, fit: .fit).height)
        let phone = PictureGeometry.pictureRect(in: iPhone, fit: .safeZoom)
        #expect(near(trim(phone, in: iPhone).y, 0.05) && phone.minX > 0)
        // A 16:9 screen is the same in every fit.
        #expect(PictureGeometry.pictureRect(in: tv, fit: .safeZoom) == PictureGeometry.pictureRect(in: tv, fit: .fit))
    }

    @Test func layerShowsTheOnScreenPartOfAFullSizeDrawable() throws {
        // Fit covers the view, bars and all, so full screen can skip the compositor.
        let fit = try #require(PictureGeometry.layer(in: iPad, fit: .fit, zoom: .none, pixelScale: 2))
        #expect(fit.drawable == CGSize(width: 2048, height: 1536))
        #expect(fit.contentsRect == CGRect(x: 0, y: 0, width: 1, height: 1))
        // Pinched, it holds the picture again and shows the part on screen.
        let pinched = try #require(PictureGeometry.layer(in: iPad, fit: .fit, zoom: PictureZoom(scale: 1.5), pixelScale: 2))
        #expect(near(pinched.drawable.width / pinched.drawable.height, 16 / 9, 0.01))

        let fill = try #require(PictureGeometry.layer(in: iPad, fit: .fill, zoom: .none, pixelScale: 2))
        // Drawn at the size it is shown, so the crop costs no scaling.
        #expect(near(fill.drawable.height, 1536) && near(fill.drawable.width, (768 * 16 / 9 * 2).rounded()))
        #expect(near(fill.contentsRect.minX, 0.125) && near(fill.contentsRect.width, 0.75))
        #expect(near(fill.contentsRect.minY, 0) && near(fill.contentsRect.height, 1))
        // What is shown has the view's shape, so `resizeAspect` lays it over the whole view.
        #expect(near(fill.drawable.width * fill.contentsRect.width / (fill.drawable.height * fill.contentsRect.height),
                     iPad.width / iPad.height, 0.01))

        #expect(PictureGeometry.layer(in: .zero, fit: .fit, zoom: .none, pixelScale: 2) == nil)
    }

    @Test func pinchStaysBetweenOneAndTwoTimes() {
        let big = PictureGeometry.clamped(PictureZoom(scale: 5), in: iPad, fit: .fit)
        #expect(big.scale == 2)
        let small = PictureGeometry.clamped(PictureZoom(scale: 0.3), in: iPad, fit: .fit)
        #expect(small.scale == 1)
        #expect(!small.isZoomed && big.isZoomed)
    }

    @Test func panKeepsTheScreenCoveredAndBarsEven() {
        // Fit on an iPad at 1.2x: wider than the screen, still shorter than it.
        let z = PictureGeometry.clamped(PictureZoom(scale: 1.2, offset: CGSize(width: 1000, height: 300)),
                                        in: iPad, fit: .fit)
        #expect(near(z.offset.width, (1024 * 1.2 - 1024) / 2))
        #expect(z.offset.height == 0)
        let r = PictureGeometry.zoomedRect(in: iPad, fit: .fit, zoom: z)
        #expect(near(r.minX, 0) && r.maxX > 1024)
        // Unzoomed, Fill stays centred: its trim is even on both sides.
        let fill = PictureGeometry.clamped(PictureZoom(scale: 1, offset: CGSize(width: -999, height: 0)),
                                           in: iPad, fit: .fill)
        #expect(fill == .none)
    }

    @Test func pinchZoomsAboutTheFingers() {
        let anchor = CGPoint(x: 900, y: 300)
        let before = PictureGeometry.zoomedRect(in: iPad, fit: .fill, zoom: .none)
        // Where the anchor is in the picture, as a share of its size.
        let u = (anchor.x - before.minX) / before.width, v = (anchor.y - before.minY) / before.height
        let z = PictureGeometry.zoom(.none, to: 1.5, about: anchor, in: iPad, fit: .fill)
        let after = PictureGeometry.zoomedRect(in: iPad, fit: .fill, zoom: z)
        #expect(near(after.minX + u * after.width, anchor.x, 0.01))
        #expect(near(after.minY + v * after.height, anchor.y, 0.01))

        // The layer then shows that part: the anchor's picture point stays at the anchor.
        let layer = PictureGeometry.layer(in: iPad, fit: .fill, zoom: z, pixelScale: 1)!
        let c = layer.contentsRect
        #expect(near((u - c.minX) / c.width * iPad.width, anchor.x, 0.01))
        #expect(near((v - c.minY) / c.height * iPad.height, anchor.y, 0.01))

        // Back to 1x is the plain fit, wherever the fingers are.
        let back = PictureGeometry.zoom(z, to: 1, about: CGPoint(x: 10, y: 10), in: iPad, fit: .fill)
        #expect(back.scale == 1)
        #expect(PictureGeometry.zoomedRect(in: iPad, fit: .fill, zoom: back) == before)
    }

    /// A fixed shape lays the kept part out as a picture of its own shape, and the drawable still
    /// holds the whole 16:9 picture, of which the layer shows only the kept middle.
    @Test func aFixedShapeKeepsTheMiddleAndFillsAScreenOfThatShape() throws {
        let mac = CGSize(width: 1600, height: 1000) // 16:10
        let r = PictureGeometry.pictureRect(in: mac, fit: .ratio16x10)
        #expect(near(r.width, 1600) && near(r.height, 1000), "16:10 fills a 16:10 screen: \(r)")
        let placed = try #require(PictureGeometry.layer(in: mac, fit: .ratio16x10, zoom: .none, pixelScale: 2))
        #expect(near(placed.drawable.height, 2000) && placed.drawable.width == (2000 * 16.0 / 9).rounded())
        let kept = PictureFit.ratio16x10.keptWidth
        #expect(near(placed.contentsRect.minX, (1 - kept) / 2) && near(placed.contentsRect.width, kept))
        #expect(near(placed.contentsRect.minY, 0) && near(placed.contentsRect.height, 1))
        // Following the screen: the whole drawable, as before.
        let whole = try #require(PictureGeometry.layer(in: mac, fit: .fit, zoom: .none, pixelScale: 2))
        #expect(whole.contentsRect == CGRect(x: 0, y: 0, width: 1, height: 1))
        // On a 16:10 screen Fill and the 16:10 shape show the same: one choice where two were.
        let fill = try #require(PictureGeometry.layer(in: mac, fit: .fill, zoom: .none, pixelScale: 2))
        #expect(near(fill.contentsRect.minX, placed.contentsRect.minX) && near(fill.contentsRect.width, placed.contentsRect.width))
        // Super Resolution fixes the drawable's rows whatever the window.
        let fixed = try #require(PictureGeometry.layer(in: mac, fit: .fit, zoom: .none, pixelScale: 2,
                                                       drawableHeight: SuperResolution.k4.height))
        #expect(fixed.drawable == CGSize(width: 3840, height: 2160))
    }

    /// The old Edge Cropping setting becomes the matching fixed shape, once; 16:9 changes nothing.
    @Test func theOldEdgeCropBecomesAFixedShape() throws {
        let defaults = try #require(UserDefaults(suiteName: "EdgeCropMigration"))
        defaults.removePersistentDomain(forName: "EdgeCropMigration")
        defaults.set("4:3", forKey: "picture.edgeCrop")
        PictureFit.migrateEdgeCrop(defaults)
        #expect(defaults.string(forKey: SettingKey.pictureFit) == PictureFit.ratio4x3.rawValue)
        #expect(defaults.object(forKey: "picture.edgeCrop") == nil)
        defaults.set(PictureFit.fill.rawValue, forKey: SettingKey.pictureFit)
        defaults.set("16:9", forKey: "picture.edgeCrop")
        PictureFit.migrateEdgeCrop(defaults)
        #expect(defaults.string(forKey: SettingKey.pictureFit) == PictureFit.fill.rawValue)
    }

    /// The old "Cleaner picture when enlarged" switch moves to Super Resolution once, and a
    /// Super Resolution already chosen is kept.
    @Test func theOldUpscaleSwitchBecomesMatchWindow() throws {
        let defaults = try #require(UserDefaults(suiteName: "PictureOptionsMigration"))
        defaults.removePersistentDomain(forName: "PictureOptionsMigration")
        defaults.set(true, forKey: SettingKey.upscale)
        PictureOptions.migrate(defaults)
        #expect(defaults.integer(forKey: SettingKey.superResolution) == SuperResolution.window.rawValue)
        #expect(defaults.object(forKey: SettingKey.upscale) == nil)
        defaults.set(true, forKey: SettingKey.upscale)
        defaults.set(SuperResolution.k4.rawValue, forKey: SettingKey.superResolution)
        PictureOptions.migrate(defaults)
        #expect(defaults.integer(forKey: SettingKey.superResolution) == SuperResolution.k4.rawValue)
        defaults.set(false, forKey: SettingKey.upscale)
        defaults.removeObject(forKey: SettingKey.superResolution)
        PictureOptions.migrate(defaults)
        #expect(defaults.object(forKey: SettingKey.superResolution) == nil)
    }

    @Test func windowPlaceFollowsDisplays() {
        let main = CGRect(x: 0, y: 0, width: 1728, height: 1079)
        let side = CGRect(x: -2560, y: 0, width: 2560, height: 1415)
        let onSide = CGRect(x: -2000, y: 300, width: 1120, height: 740)
        // Back on the display it was left on.
        #expect(WindowPlace.restored(onSide, on: [main, side]) == onSide)
        // That display unplugged: the system places it.
        #expect(WindowPlace.restored(onSide, on: [main]) == nil)
        // That display smaller now: shrunk and moved inside it.
        let small = CGRect(x: -1280, y: 0, width: 1280, height: 720)
        #expect(WindowPlace.restored(onSide, on: [main, small]) == CGRect(x: -1280, y: 0, width: 1120, height: 720))
    }

    @Test func submenuOpensBesideItsRow() {
        let screen = CGRect(x: 0, y: 0, width: 1728, height: 1080)
        let parent = CGRect(x: 100, y: 100, width: 200, height: 160)
        let row = CGRect(x: 105, y: 200, width: 190, height: 22)
        let size = CGSize(width: 150, height: 100)
        // Right of the parent, a little over it; its first row level with the opener.
        #expect(PopMenuGeometry.submenuFrame(size: size, row: row, parent: parent, screen: screen)
                == CGRect(x: 298, y: 127, width: 150, height: 100))
        // No room on the right: on the left.
        let atEdge = CGRect(x: 1500, y: 100, width: 200, height: 160)
        #expect(PopMenuGeometry.submenuFrame(size: size, row: row, parent: atEdge, screen: screen).maxX == 1502)
        // Its row low on the screen: lifted to stay on it.
        let low = CGRect(x: 105, y: 10, width: 190, height: 22)
        #expect(PopMenuGeometry.submenuFrame(size: size, row: low, parent: parent, screen: screen).minY == 0)
    }

    @Test func pointerHeadingForSubmenuHoldsIt() {
        let submenu = CGRect(x: 300, y: 100, width: 150, height: 200)
        // Toward it, crossing other rows on the way: held.
        #expect(PopMenuGeometry.isAiming(from: CGPoint(x: 200, y: 150), to: CGPoint(x: 210, y: 152), at: submenu))
        // A slow drift its way, a few points across: not, or the next row never lights.
        #expect(!PopMenuGeometry.isAiming(from: CGPoint(x: 200, y: 150), to: CGPoint(x: 203, y: 151), at: submenu))
        // Straight down the list: not.
        #expect(!PopMenuGeometry.isAiming(from: CGPoint(x: 200, y: 150), to: CGPoint(x: 199, y: 120), at: submenu))
        // Away from it: not.
        #expect(!PopMenuGeometry.isAiming(from: CGPoint(x: 200, y: 150), to: CGPoint(x: 190, y: 150), at: submenu))
        // Not moving: not.
        #expect(!PopMenuGeometry.isAiming(from: CGPoint(x: 200, y: 150), to: CGPoint(x: 200, y: 150), at: submenu))
    }
}
