#if os(macOS)
import AppKit
#endif
import QuartzCore
import SwiftUI

/// The layer the engine draws the game into. One per stream window, made before connecting so
/// its address can go to the engine; the engine retains it too (rp-media `VtMetalSink`), and sets
/// its pixel format, colour space and device itself. The view keeps its size and scale current.
@MainActor
final class VideoLayer {
    let layer: CAMetalLayer = {
        let layer = CAMetalLayer()
        layer.backgroundColor = CGColor(gray: 0, alpha: 1)
        layer.contentsGravity = .resizeAspect
        layer.isOpaque = true
        return layer
    }()

    #if os(iOS)
    /// Picture in Picture's copy of the picture, laid out under `layer`.
    let pip = PictureInPicture()
    #endif

    /// For `StreamOptions.videoLayer`.
    var address: UInt64 { engineAddress(of: layer) }
}

#if os(macOS)
/// The SF Symbols the overlay draws, drawn here once each in white and handed to rp-media
/// (`overlay_set_image`), which tints them.
/// In full screen, the game window keeps the menu bar and the Dock hidden even with the pointer
/// at the top edge: the menu bar slid down over the picture (seen 2026-12-13) and took it off
/// the direct path. In a full-screen space macOS asks only the window's delegate
/// (`window(_:willUseFullScreenPresentationOptions:)`), and SwiftUI owns that delegate, so the
/// method is added to its class (or wrapped, if it has one) for the game windows alone.
@MainActor
enum FullScreenMenuBar {
    private static let games = NSHashTable<NSWindow>.weakObjects()
    private static var classes = Set<ObjectIdentifier>()
    private typealias Options = @convention(c) (AnyObject, Selector, NSWindow, UInt) -> UInt

    static func hide(in window: NSWindow) {
        games.add(window)
        guard let delegate = window.delegate else { return }
        let cls: AnyClass = type(of: delegate)
        guard classes.insert(ObjectIdentifier(cls)).inserted else { return }
        let selector = #selector(NSWindowDelegate.window(_:willUseFullScreenPresentationOptions:))
        let original = class_getInstanceMethod(cls, selector).map { unsafeBitCast(method_getImplementation($0), to: Options.self) }
        let block: @convention(block) (AnyObject, NSWindow, UInt) -> UInt = { delegate, window, proposed in
            let asked = original?(delegate, selector, window, proposed) ?? proposed
            let game = MainActor.assumeIsolated { games.contains(window) }
            guard game else { return asked }
            var options = NSApplication.PresentationOptions(rawValue: asked)
            options.subtract([.autoHideDock, .autoHideMenuBar])
            options.formUnion([.fullScreen, .hideDock, .hideMenuBar])
            return options.rawValue
        }
        let imp = imp_implementationWithBlock(block)
        if let method = class_getInstanceMethod(cls, selector) {
            method_setImplementation(method, imp)
        } else {
            class_addMethod(cls, selector, imp, "Q@:@Q")
        }
        snapWhileResizing(cls)
    }

    private typealias Resize = @convention(c) (AnyObject, Selector, NSWindow, NSSize) -> NSSize

    /// A game window being resized near 16:9 snaps to it, the picture's shape, so no black
    /// edges are left.
    private static func snapWhileResizing(_ cls: AnyClass) {
        let selector = #selector(NSWindowDelegate.windowWillResize(_:to:))
        let original = class_getInstanceMethod(cls, selector).map { unsafeBitCast(method_getImplementation($0), to: Resize.self) }
        let block: @convention(block) (AnyObject, NSWindow, NSSize) -> NSSize = { delegate, window, proposed in
            let asked = original?(delegate, selector, window, proposed) ?? proposed
            let game = MainActor.assumeIsolated { games.contains(window) }
            guard game else { return asked }
            return snapped(asked, from: window.frame.size)
        }
        let imp = imp_implementationWithBlock(block)
        if let method = class_getInstanceMethod(cls, selector) {
            method_setImplementation(method, imp)
        } else {
            class_addMethod(cls, selector, imp, "{CGSize=dd}@:@{CGSize=dd}")
        }
    }

    /// How near 16:9 a window must come, in points of the side that follows, to snap.
    static let snapRange: CGFloat = 24

    /// `proposed` at 16:9 when within `snapRange` of it. The side the person moves leads (the
    /// one that changed more from `current`); the other follows.
    static func snapped(_ proposed: NSSize, from current: NSSize) -> NSSize {
        let widthLeads = abs(proposed.width - current.width) >= abs(proposed.height - current.height)
        if widthLeads {
            let height = (proposed.width * 9 / 16).rounded()
            return abs(height - proposed.height) <= snapRange ? NSSize(width: proposed.width, height: height) : proposed
        }
        let width = (proposed.height * 16 / 9).rounded()
        return abs(width - proposed.width) <= snapRange ? NSSize(width: width, height: proposed.height) : proposed
    }
}

@MainActor
enum OverlaySymbols {
    private static var sent = Set<String>()

    static func ensure(_ names: [String]) {
        for name in names where !sent.contains(name) {
            guard let (width, height, rgba) = render(name) else { continue }
            sent.insert(name)
            overlaySetImage(name: name, width: UInt32(width), height: UInt32(height), scale: Float(scale), rgba: rgba)
        }
    }

    /// Drawn for the sharpest screen: a smaller one gets it scaled down.
    private static let scale: CGFloat = 2

    /// `name` at `.body` semibold, the stream bar's, as premultiplied RGBA rows from the top.
    private static func render(_ name: String) -> (Int, Int, Data)? {
        let config = NSImage.SymbolConfiguration(pointSize: NSFont.systemFontSize, weight: .semibold)
            .applying(NSImage.SymbolConfiguration(paletteColors: [.white]))
        guard let symbol = NSImage(systemSymbolName: name, accessibilityDescription: nil)?.withSymbolConfiguration(config),
              let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        let width = Int((symbol.size.width * scale).rounded(.up)), height = Int((symbol.size.height * scale).rounded(.up))
        guard width > 0, height > 0,
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                      space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
        symbol.draw(in: NSRect(x: 0, y: 0, width: width, height: height))
        NSGraphicsContext.restoreGraphicsState()
        guard let pixels = context.data else { return nil }
        // A bitmap context keeps its top row first.
        return (width, height, Data(bytes: pixels, count: width * height * 4))
    }
}
#endif

/// An object's address as the engine takes it (a layer or renderer, passed without a reference).
func engineAddress(of object: AnyObject) -> UInt64 {
    UInt64(UInt(bitPattern: Unmanaged.passUnretained(object).toOpaque()))
}

/// Hosts a `VideoLayer`. Always in the stream window, under the connecting screen, so the layer
/// has a real size before the first frame arrives.
struct VideoLayerView: PlatformViewWrapper {
    let video: VideoLayer
    /// The Sharpening setting. Applied only while the window is on a built-in display.
    var sharpen = SharpenLevel.off
    /// The "Smoother motion" setting.
    var generatedFrames = false
    /// The "Picture fit" setting. Picture in Picture asks for `.fit`.
    var fit = PictureFit.fit
    /// A pinch on top of it (iPad and iPhone).
    var zoom = PictureZoom.none
    /// Drawn into the picture by rp-media (`OverlayState.json`).
    var overlay = ""
    #if os(macOS)
    /// A click on the picture, not on the overlay's buttons.
    var onClick: (() -> Void)?
    /// A right click on the picture.
    var onRightClick: (() -> Void)?
    #endif
    @AppStorage(SettingKey.deband) private var deband = false
    @AppStorage(SettingKey.chroma) private var chroma = false
    @AppStorage(SettingKey.latencyMode) private var latencyMode = LatencyMode.lowest
    @AppStorage(SettingKey.colorRange) private var colorRange = ColorRange.auto
    @AppStorage(SettingKey.colorGamut) private var colorGamut = ColorGamut.standard
    @AppStorage(SettingKey.hdrColorRange) private var hdrColorRange = ColorRange.auto
    @AppStorage(SettingKey.superResolution) private var superResolution = SuperResolution.off
    @AppStorage(SettingKey.superSampling) private var superSampling = SuperSampling.off

    final class Host: PlatformView {
        let metal: CAMetalLayer
        #if os(iOS)
        /// Under `metal`, covered by it: the system wants Picture in Picture's layer on screen
        /// before it can take it into the small window.
        let pip: CALayer
        #endif
        var sharpen = SharpenLevel.off { didSet { applySharpen() } }
        var upscale = false { didSet { metal.setValue(upscale, forKey: "rpUpscale") } }
        var generatedFrames = false { didSet { applyGeneratedFrames() } }
        var deband = false { didSet { metal.setValue(deband, forKey: "rpDeband") } }
        var chroma = false { didSet { metal.setValue(chroma, forKey: "rpChroma") } }
        /// `PictureColor.layerCode`s, for SDR and HDR streams; rp-media reads the one that applies.
        var color = 0 { didSet { metal.setValue(color, forKey: "rpColor") } }
        var hdrColor = 0 { didSet { metal.setValue(hdrColor, forKey: "rpColorHdr") } }
        /// The playback buffer's depth in milliseconds (`LatencyMode.bufferMs`).
        var buffer = 0 { didSet { metal.setValue(buffer, forKey: "rpBuffer") } }
        /// What rp-media draws into the picture (`OverlayState`), as JSON; empty for nothing.
        var overlay = "" { didSet { if overlay != oldValue { overlaySetState(json: overlay) } } }
        var superResolution = SuperResolution.off { didSet { if superResolution != oldValue { place() } } }
        var superSampling = SuperSampling.off { didSet { if superSampling != oldValue { place() } } }
        var fit = PictureFit.fit { didSet { if fit != oldValue { place() } } }
        var zoom = PictureZoom.none { didSet { if zoom != oldValue { place() } } }

        init(video: VideoLayer) {
            metal = video.layer
            #if os(iOS)
            pip = video.pip.layer
            #endif
            super.init(frame: .zero)
            #if os(macOS)
            // Layer-hosting: the view never draws; AppKit only lays the layer out.
            layer = metal
            wantsLayer = true
            #else
            // A UIView's own layer can't be swapped, so the engine's layer rides on top of it.
            layer.addSublayer(pip)
            layer.addSublayer(metal)
            // Taps go through to SwiftUI, which brings the bar back (StreamView).
            isUserInteractionEnabled = false
            #endif
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }

        #if os(macOS)
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            NotificationCenter.default.removeObserver(self, name: NSWindow.didChangeScreenNotification, object: nil)
            if let window {
                NotificationCenter.default.addObserver(
                    self, selector: #selector(applyScreen),
                    name: NSWindow.didChangeScreenNotification, object: window)
                FullScreenMenuBar.hide(in: window)
            }
            applyScreen()
            compositionWatch?.invalidate()
            compositionWatch = nil
            if window != nil, ProcessInfo.processInfo.environment["RP_VERBOSE"] != nil {
                compositionWatch = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in
                    MainActor.assumeIsolated { self?.reportComposition() }
                }
            }
        }

        /// Polls what the window composites over the picture, with `RP_VERBOSE`.
        private var compositionWatch: Timer?
        private var lastComposition = ""

        /// Logs, when it changes, what stands between the picture and the display: macOS hands
        /// the layer straight to the display only full screen with nothing drawn over it. Every
        /// layer painted after it (later in the tree) that shows and overlaps it is listed.
        private func reportComposition() {
            guard let window, let root = window.contentView?.superview?.layer ?? window.contentView?.layer else { return }
            let picture = metal.convert(metal.bounds, to: root)
            var over: [String] = []
            var passed = false
            func walk(_ layer: CALayer) {
                if layer === metal {
                    passed = true
                    return
                }
                guard !layer.isHidden, layer.opacity > 0.01 else { return }
                let frame = layer.convert(layer.bounds, to: root)
                if passed, frame.intersects(picture), Self.draws(layer) {
                    let view = (layer.delegate as? NSView).map { String(describing: type(of: $0)) } ?? "-"
                    over.append("\(type(of: layer))/\(view) \(Int(frame.minX)),\(Int(frame.minY)) \(Int(frame.width))x\(Int(frame.height)) a=\(layer.opacity)")
                }
                for sub in layer.sublayers ?? [] { walk(sub) }
            }
            walk(root)
            let edr = metal.wantsExtendedDynamicRangeContent
            let report = "composition: fullscreen=\(window.styleMask.contains(.fullScreen))"
                + " picture=\(Int(picture.minX)),\(Int(picture.minY)) \(Int(picture.width))x\(Int(picture.height))"
                + " window=\(Int(root.bounds.width))x\(Int(root.bounds.height))"
                + " pf=\(metal.pixelFormat.rawValue) cs=\(metal.colorspace?.name as String? ?? "-") edr=\(edr)"
                + " opaque=\(metal.isOpaque) drawables=\(metal.maximumDrawableCount) sync=\(metal.displaySyncEnabled)"
                + " sublayers=\(metal.sublayers?.count ?? 0) over=\(over.count) [\(over.joined(separator: "; "))]"
            guard report != lastComposition else { return }
            lastComposition = report
            FileHandle.standardError.write(Data((report + "\n").utf8))
        }

        /// A layer that puts something on screen of its own: contents, a fill, an edge, a
        /// shadow, or one of the kinds that draw themselves (blur backdrops among them).
        private static func draws(_ layer: CALayer) -> Bool {
            if layer.contents != nil || (layer.backgroundColor?.alpha ?? 0) > 0 || layer.borderWidth > 0 || layer.shadowOpacity > 0 {
                return true
            }
            if layer is CAShapeLayer || layer is CATextLayer || layer is CAGradientLayer || layer is CAMetalLayer {
                return true
            }
            return String(describing: type(of: layer)).contains("Backdrop")
        }
        #else
        override func didMoveToWindow() {
            super.didMoveToWindow()
            applyScreen()
        }
        #endif

        /// The settings that depend on which display the window is on.
        @objc private func applyScreen() {
            applySharpen()
            applyGeneratedFrames()
        }

        /// The engine generates frames only while the game renders 30 pictures a second, one
        /// between each two (rp-media `framegen.rs`), so the display has to show 60: any
        /// display of 60 Hz and up will do.
        private func applyGeneratedFrames() {
            let refresh = window?.display?.maximumFramesPerSecond ?? 60
            // The engine lays its slots on this display's refresh (rp-media `framegen.rs`).
            metal.setValue(Double(refresh), forKey: "rpRefresh")
            metal.setValue(generatedFrames && refresh >= GeneratedFramesReach.minRefresh, forKey: "rpFrameGen")
        }

        /// The engine reads these keys from the layer on every frame (rp-media `present.rs` and
        /// `framegen.rs`): `rpSharpen` here, `rpUpscale`, `rpFrameGen`, `rpDeband` and `rpChroma` above.
        @objc private func applySharpen() {
            metal.setValue(window?.onBuiltInDisplay == true ? sharpen.rawValue : 0, forKey: "rpSharpen")
        }

        #if os(macOS)
        // The pointer, for the overlay rp-media draws into the picture: in the view's points
        // from its top left. A click on one of its buttons stays with it.
        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            trackingAreas.forEach(removeTrackingArea)
            addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
                                           owner: self))
        }

        private func point(_ event: NSEvent) -> (Float, Float) {
            let p = convert(event.locationInWindow, from: nil)
            return (Float(p.x), Float(isFlipped ? p.y : bounds.height - p.y))
        }

        override func mouseMoved(with event: NSEvent) {
            let (x, y) = point(event)
            overlayPush(input: .moved(x: x, y: y))
            super.mouseMoved(with: event)
        }

        override func mouseDragged(with event: NSEvent) {
            let (x, y) = point(event)
            overlayPush(input: .moved(x: x, y: y))
            super.mouseDragged(with: event)
        }

        override func mouseExited(with event: NSEvent) {
            overlayPush(input: .left)
            super.mouseExited(with: event)
        }

        /// A click on the picture, not on the overlay's buttons.
        var onClick: (() -> Void)?

        override func mouseDown(with event: NSEvent) {
            let (x, y) = point(event)
            overlayPush(input: .button(x: x, y: y, pressed: true))
            guard !overlayWantsPointer() else { return }
            // The strip a title bar would have drags the window, its own being hidden while
            // the game plays (StreamView `applyTitleBar`); a press there that doesn't move it
            // is a click like any other.
            if y < Self.dragStrip, let window, !window.styleMask.contains(.fullScreen) {
                let before = window.frame.origin
                window.performDrag(with: event)
                // AppKit took the release.
                overlayPush(input: .button(x: x, y: y, pressed: false))
                if window.frame.origin != before { return }
            }
            onClick?()
            super.mouseDown(with: event)
        }

        /// A title bar's height, from the top.
        private static let dragStrip: Float = 28

        /// A right click on the picture.
        var onRightClick: (() -> Void)?

        override func rightMouseDown(with event: NSEvent) {
            onRightClick?()
        }

        override func mouseUp(with event: NSEvent) {
            let (x, y) = point(event)
            overlayPush(input: .button(x: x, y: y, pressed: false))
            if !overlayWantsPointer() { super.mouseUp(with: event) }
        }

        override func scrollWheel(with event: NSEvent) {
            overlayPush(input: .scroll(dx: Float(event.scrollingDeltaX), dy: Float(event.scrollingDeltaY)))
            super.scrollWheel(with: event)
        }

        override func layout() {
            super.layout()
            layOutPicture()
        }

        override func viewDidChangeBackingProperties() {
            super.viewDidChangeBackingProperties()
            layOutPicture()
        }
        #else
        override func layoutSubviews() {
            super.layoutSubviews()
            layOutPicture()
        }
        #endif

        private var layerScale: CGFloat {
            #if os(macOS)
            window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2
            #else
            window?.display?.scale ?? traitCollection.displayScale
            #endif
        }

        private func layOutPicture() {
            // Also here: `window.screen` can still be nil when the view first joins its window.
            applyScreen()
            CATransaction.begin()
            defer { CATransaction.commit() }
            CATransaction.setDisableActions(true)
            #if !os(macOS)
            metal.frame = bounds
            pip.frame = bounds
            #endif
            metal.contentsScale = layerScale
            place(settling: true)
        }

        /// A pending `place()` once a resize has stopped (see `place(settling:)`), and the
        /// drawable size it waits to set.
        private var settle: Task<Void, Never>?
        private var settleTarget: CGSize?

        /// Sizes the drawable to the picture as laid out (see `PictureGeometry`) and shows the
        /// part of it on screen. No extra pass: the presenter draws into the drawable as for Fit,
        /// and a crop or pinch only changes which part of it the layer shows.
        ///
        /// `settling`: called from layout, which a resize (a drag, a zoom, going full screen)
        /// runs at every step. A new drawable size there waits until the size has held for
        /// 150 ms, and the layer meanwhile fits the last drawable to the view: each new size
        /// makes the engine build its MetalFX scaler again, and a build a step stuttered
        /// (seen 2026-12-13). Only a new size restarts the wait: layout runs for other reasons
        /// too (the performance overlay updating), and restarting on each one kept the full
        /// screen drawable in the window for good after leaving full screen.
        private func place(settling: Bool = false) {
            guard let placed = PictureGeometry.layer(in: bounds.size, fit: fit, zoom: zoom,
                                                     pixelScale: layerScale * superSampling.factor,
                                                     drawableHeight: superResolution.height)
            else { return }
            // Without MetalFX nothing is built again, and waiting only showed the last drawable
            // stretched, overlay and all: the window's buttons away from their corner, black
            // edges where the shape changed.
            if settling, upscale, metal.drawableSize != placed.drawable, metal.drawableSize.width > 0 {
                if settleTarget == placed.drawable { return } // already waiting for this size
                settle?.cancel()
                settleTarget = placed.drawable
                settle = Task { @MainActor [weak self] in
                    try? await Task.sleep(for: .milliseconds(150))
                    guard !Task.isCancelled else { return }
                    self?.place()
                }
                return
            }
            settle?.cancel()
            settle = nil
            settleTarget = nil
            CATransaction.begin()
            defer { CATransaction.commit() }
            // A pinch follows the fingers: no implicit animation of `contentsRect`.
            CATransaction.setDisableActions(true)
            // Only on a real change: layout runs far more often than the size changes.
            if metal.drawableSize != placed.drawable { metal.drawableSize = placed.drawable }
            // Unit coordinates from the top left; a Mac layer's contents start at the bottom.
            // The crop there is always centred, so only the pinch (iPad and iPhone) cares.
            if metal.contentsRect != placed.contentsRect { metal.contentsRect = placed.contentsRect }
        }
    }

    func make(_ context: Context) -> Host { Host(video: video) }

    func update(_ view: Host, _ context: Context) {
        #if os(macOS)
        view.onClick = onClick
        view.onRightClick = onRightClick
        #endif
        view.sharpen = sharpen
        // The extra pixels of Super Sampling are only worth it through MetalFX too.
        view.upscale = superResolution != .off || superSampling != .off
        view.generatedFrames = generatedFrames
        view.deband = deband
        view.chroma = chroma
        view.buffer = latencyMode.bufferMs
        view.overlay = overlay
        view.color = PictureColor.layerCode(colorRange, colorGamut)
        view.hdrColor = PictureColor.layerCode(hdrColorRange)
        view.superResolution = superResolution
        view.superSampling = superSampling
        view.fit = fit
        view.zoom = zoom
    }
}
