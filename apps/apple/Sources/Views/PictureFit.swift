import CoreGraphics
import Foundation

/// How the 16:9 picture meets the view (`SettingKey.pictureFit`): following the screen's shape,
/// or cut to a fixed shape and shown whole. One choice, so no two ever trim the same edges.
enum PictureFit: String, SettingOption {
    /// The whole picture, with black bars where the shapes differ.
    case fit
    /// Covers the screen and trims what hangs over.
    case fill
    /// Enlarged until the bars go, but trims no more than `PictureGeometry.safeTrim` per edge.
    case safeZoom
    /// The sides trimmed to a fixed shape, which is then shown whole. Top and bottom never are.
    case ratio16x9_5 = "16:9.5", ratio16x10 = "16:10", ratio4x3 = "4:3", ratio5x4 = "5:4"

    var id: Self { self }

    static var sections: [(title: String?, cases: [Self])] {
        [(String(localized: "Follow the Screen"), [.fit, .safeZoom, .fill]),
         (String(localized: "Fixed Shape"), [.ratio16x9_5, .ratio16x10, .ratio4x3, .ratio5x4])]
    }

    var title: String {
        switch self {
        case .fit: String(localized: "Fit")
        case .fill: String(localized: "Fill")
        case .safeZoom: String(localized: "Safe zoom")
        default: rawValue
        }
    }

    /// The setting's description. On iPad and iPhone the picture can also be pinched.
    var note: String? {
        let note = switch self {
        case .fit: String(localized: "Shows the whole picture. Black bars fill the rest of the screen.")
        case .fill: String(localized: "Fills the screen and trims the edges of the picture.")
        case .safeZoom: String(localized: "Enlarges the picture to hide most of the bars, but keeps scores and maps on screen.")
        default: String(localized: "Trims the sides of the picture to \(rawValue) and shows the rest whole, for a screen of that shape.")
        }
        #if os(iOS)
        return note + String(localized: " Pinch to zoom in, double tap to zoom back out. Works while the on-screen controls are hidden.")
        #else
        return note
        #endif
    }

    /// The shape of the part of the picture kept: 16:9 unless a fixed shape trims the sides.
    var keptAspect: CGFloat {
        switch self {
        case .fit, .fill, .safeZoom: PictureGeometry.aspect
        case .ratio16x9_5: 16 / 9.5
        case .ratio16x10: 16 / 10
        case .ratio4x3: 4 / 3
        case .ratio5x4: 5 / 4
        }
    }

    /// The share of the picture's width kept, centred.
    var keptWidth: CGFloat { keptAspect / PictureGeometry.aspect }

    /// The old Edge Cropping setting (`picture.edgeCrop`) becomes the matching fixed shape. Once.
    static func migrateEdgeCrop(_ defaults: UserDefaults = .standard) {
        let key = "picture.edgeCrop"
        guard let crop = defaults.string(forKey: key) else { return }
        if let shape = PictureFit(rawValue: crop) { defaults.set(shape.rawValue, forKey: SettingKey.pictureFit) }
        defaults.removeObject(forKey: key)
    }
}

/// A pinch on top of the fit: how much bigger, and how far the picture was moved, in points.
struct PictureZoom: Equatable {
    var scale: CGFloat = 1
    var offset: CGSize = .zero

    static let none = PictureZoom()
    static let range: ClosedRange<CGFloat> = 1...2

    var isZoomed: Bool { scale > 1.001 }
}

/// Where the picture sits in its view. Pure, so the layer (`VideoLayerView`) and the gestures
/// (`StreamView`) agree on it and the tests can check it.
///
/// The layer shows it without a pass of its own: the drawable is sized to the picture as laid
/// out (the presenter draws into it at its real size, as it does for Fit), and `contentsRect`
/// picks the part of it that is on screen, which `resizeAspect` lays over the view.
enum PictureGeometry {
    static let aspect: CGFloat = 16 / 9

    /// Safe zoom trims at most 5% of the picture at each edge. Console games keep their HUD inside
    /// the title-safe area, the inner 90% of the picture (5% per edge), so a trim up to that line
    /// leaves scores, maps and prompts whole. A 16:10 Mac loses its bars entirely (it needs exactly
    /// 5%); a 4:3 iPad and an iPhone keep thinner ones.
    static let safeTrim: CGFloat = 0.05

    /// The whole picture's rect in a view of `size`, centred, before any pinch. In Fill and Safe
    /// zoom it hangs over the view's edges.
    /// A fixed shape lays out the part of the picture kept, shown whole.
    static func pictureRect(in size: CGSize, fit: PictureFit) -> CGRect {
        guard size.width > 0, size.height > 0 else { return .zero }
        let aspect = fit.keptAspect
        // Picture heights, in points, at which it fits the width or the height.
        let byWidth = size.width / aspect, byHeight = size.height
        let height = switch fit {
        case .fill: max(byWidth, byHeight)
        case .safeZoom: min(max(byWidth, byHeight), min(byWidth, byHeight) / (1 - 2 * safeTrim))
        default: min(byWidth, byHeight)
        }
        let width = height * aspect
        return CGRect(x: (size.width - width) / 2, y: (size.height - height) / 2, width: width, height: height)
    }

    /// The picture's rect with `zoom` applied, its offset held to what keeps it in view.
    static func zoomedRect(in size: CGSize, fit: PictureFit, zoom: PictureZoom) -> CGRect {
        let base = pictureRect(in: size, fit: fit)
        let z = clamped(zoom, in: size, fit: fit)
        let width = base.width * z.scale, height = base.height * z.scale
        return CGRect(x: (size.width - width) / 2 + z.offset.width,
                      y: (size.height - height) / 2 + z.offset.height,
                      width: width, height: height)
    }

    /// `zoom` with its scale in `PictureZoom.range` and its offset no further than keeps the view
    /// covered on an axis where the picture is bigger than the view; centred on an axis where it
    /// is not, so its bars stay even. Unzoomed is always the plain fit, centred, as Fill and Safe
    /// zoom trim evenly.
    static func clamped(_ zoom: PictureZoom, in size: CGSize, fit: PictureFit) -> PictureZoom {
        let base = pictureRect(in: size, fit: fit)
        let scale = min(max(zoom.scale, PictureZoom.range.lowerBound), PictureZoom.range.upperBound)
        guard PictureZoom(scale: scale).isZoomed else { return .none }
        func hold(_ offset: CGFloat, _ picture: CGFloat, _ view: CGFloat) -> CGFloat {
            let slack = max(0, (picture * scale - view) / 2)
            return min(max(offset, -slack), slack)
        }
        return PictureZoom(scale: scale,
                           offset: CGSize(width: hold(zoom.offset.width, base.width, size.width),
                                          height: hold(zoom.offset.height, base.height, size.height)))
    }

    /// `zoom` changed to `scale` about `anchor` (a point in the view), so the part of the picture
    /// under the fingers stays under them.
    static func zoom(_ zoom: PictureZoom, to scale: CGFloat, about anchor: CGPoint,
                     in size: CGSize, fit: PictureFit) -> PictureZoom {
        let from = clamped(zoom, in: size, fit: fit)
        let to = min(max(scale, PictureZoom.range.lowerBound), PictureZoom.range.upperBound)
        let ratio = to / from.scale
        // From the anchor to the picture's centre, which the ratio stretches.
        let dx = size.width / 2 + from.offset.width - anchor.x
        let dy = size.height / 2 + from.offset.height - anchor.y
        let offset = CGSize(width: anchor.x + dx * ratio - size.width / 2,
                            height: anchor.y + dy * ratio - size.height / 2)
        return clamped(PictureZoom(scale: to, offset: offset), in: size, fit: fit)
    }

    /// What the layer is set to: the drawable's size in pixels (the picture before any pinch, at
    /// `pixelScale`), and the part of the drawable on screen in unit coordinates (top left
    /// origin), for `contentsRect`. Nil while the view has no size.
    ///
    /// Fit, unpinched, takes the view's own shape and the presenter draws the bars: a drawable
    /// that covers the screen lets a full-screen window skip the compositor (drawable to glass 6
    /// against 28 ms, rp play on an M4 Max, 2026-12-12, tmp/lat). Otherwise the drawable holds
    /// the whole 16:9 picture and a fixed shape only narrows the part shown. `drawableHeight`
    /// fixes its height in pixels instead (Super Resolution).
    static func layer(in size: CGSize, fit: PictureFit, zoom: PictureZoom, pixelScale: CGFloat,
                      drawableHeight: CGFloat? = nil) -> (drawable: CGSize, contentsRect: CGRect)? {
        let base = pictureRect(in: size, fit: fit)
        guard base.width >= 1 else { return nil }
        if fit == .fit, !zoom.isZoomed, drawableHeight == nil {
            let drawable = CGSize(width: (size.width * pixelScale).rounded(), height: (size.height * pixelScale).rounded())
            return (drawable, CGRect(x: 0, y: 0, width: 1, height: 1))
        }
        let height = drawableHeight ?? (base.height * pixelScale).rounded()
        let drawable = CGSize(width: (height * aspect).rounded(), height: height)
        let picture = zoomedRect(in: size, fit: fit, zoom: zoom)
        let shown = picture.intersection(CGRect(origin: .zero, size: size))
        guard !shown.isNull, shown.width > 0, shown.height > 0 else { return nil }
        // In the kept part's unit coordinates, then in the whole picture's.
        let kept = fit.keptWidth
        let unit = CGRect(x: (1 - kept) / 2 + (shown.minX - picture.minX) / picture.width * kept,
                          y: (shown.minY - picture.minY) / picture.height,
                          width: shown.width / picture.width * kept,
                          height: shown.height / picture.height)
        return (drawable, unit)
    }
}
