import SwiftUI

/// Corner radii of floating panels and the cards inside them, as the system rounds its own:
/// the wide, concentric corners of macOS and iPadOS 26, or the tighter ones before (a window
/// there has 10 pt corners; a panel a little more, a card inside a little less).
enum SystemCorner {
    /// The system draws Liquid Glass (macOS and iPadOS 26): glass edges and highlights belong.
    static let hasGlass: Bool = { if #available(macOS 26.0, iOS 26.0, *) { true } else { false } }()
    static let panel: CGFloat = { if #available(macOS 26.0, iOS 26.0, *) { 28 } else { 12 } }()
    static let card: CGFloat = { if #available(macOS 26.0, iOS 26.0, *) { 14 } else { 8 } }()
}

/// Liquid Glass where the system has it (macOS and iPadOS 26), a material that reads the same way
/// on macOS 15. Only the parts of `Glass` the app uses: regular or clear, a tint, interactive.
struct GlassLook {
    var isClear = false
    var tintColor: Color?
    var isInteractive = false

    static let regular = GlassLook()
    static let clear = GlassLook(isClear: true)

    func tint(_ color: Color) -> GlassLook { var g = self; g.tintColor = color; return g }
    func interactive() -> GlassLook { var g = self; g.isInteractive = true; return g }

    @available(macOS 26.0, iOS 26.0, *)
    var native: Glass {
        var g: Glass = isClear ? .clear : .regular
        if let tintColor { g = g.tint(tintColor) }
        return isInteractive ? g.interactive() : g
    }
}

extension View {
    @ViewBuilder
    func glass(_ look: GlassLook = .regular, in shape: some Shape) -> some View {
        if #available(macOS 26.0, iOS 26.0, *) {
            glassEffect(look.native, in: shape)
        } else {
            background {
                shape.fill(look.isClear ? .ultraThinMaterial : .regularMaterial)
                    .overlay { if let tint = look.tintColor { shape.fill(tint) } }
            }
        }
    }

    /// One dark plate behind a whole bar over the game, before glass: its pills have no glass of
    /// their own there, and the picture would show through between and under them.
    @ViewBuilder
    func barBackdrop() -> some View {
        if #available(macOS 26.0, iOS 26.0, *) {
            self
        } else {
            // The plate adds its own margin, so the bar sits closer to the top edge than bare pills do.
            padding(6).background(.black.opacity(0.72), in: .capsule).padding(.top, -8)
        }
    }

    /// Before glass, the bar in a window sits in the title bar's strip instead of under it,
    /// as near the top edge as it is in full screen.
    @ViewBuilder
    func barOverTitleBar() -> some View {
        if #available(macOS 26.0, iOS 26.0, *) { self } else { ignoresSafeArea(.container, edges: .top) }
    }

    /// The bar's status text, before glass: one width whatever it says, so the plate behind the
    /// bar and the buttons beside it don't move as the words change.
    @ViewBuilder
    func barStatusWidth() -> some View {
        if #available(macOS 26.0, iOS 26.0, *) { self } else { frame(width: 200, alignment: .leading) }
    }

    /// A round glass button or menu. Before glass a bordered menu ignores the circle shape and
    /// draws unlike a bordered button, so both are drawn by hand and look the same. Its label
    /// takes `glassCircleLabel`, so the whole circle is the label and takes the click.
    @ViewBuilder
    func glassCircle(_ size: ControlSize = .large, menu: Bool = false) -> some View {
        if #available(macOS 26.0, iOS 26.0, *) {
            buttonStyle(.glass).buttonBorderShape(.circle).controlSize(size)
        } else if menu {
            // A menu takes none of a custom style: it keeps the plain one and a still circle.
            menuStyle(.button).buttonStyle(.plain)
                .background(.white.opacity(0.14), in: .circle)
                .fixedSize()
        } else {
            buttonStyle(PressableStyle(shape: .circle, fill: .white.opacity(0.14), pressedFill: .white.opacity(0.3)))
                .fixedSize()
        }
    }

    /// On the label of a `glassCircle`: before glass, the circle's size and its click area.
    @ViewBuilder
    func glassCircleLabel(_ size: ControlSize = .large) -> some View {
        if #available(macOS 26.0, iOS 26.0, *) {
            self
        } else {
            // extraLarge sits beside the Play button (`playCapsule`), the same height.
            let side: CGFloat = size == .regular ? 26 : size == .extraLarge ? 44 : 32
            frame(width: side, height: side).contentShape(.circle)
        }
    }

    /// A card inside a floating panel: one look for every panel. A faint fill at the system's
    /// card radius; where the system has glass, light also catches its top lip and fades down
    /// its sides, so the edge reads as pressed into the glass. On a flat panel that line would
    /// just be an outline, so it is left out.
    func cardSurface() -> some View {
        let shape = RoundedRectangle(cornerRadius: SystemCorner.card, style: .continuous)
        return background(.white.opacity(0.06), in: shape)
            .overlay {
                if SystemCorner.hasGlass {
                    shape.strokeBorder(
                        LinearGradient(
                            colors: [.white.opacity(0.22), .white.opacity(0.04), .white.opacity(0.08)],
                            startPoint: .top, endPoint: .bottom),
                        lineWidth: 0.75)
                }
            }
    }

    /// The Play button: prominent white glass, or before glass a white capsule drawn by hand
    /// (a prominent bordered button there is a grey rounded box that ignores the white tint).
    @ViewBuilder
    func playCapsule() -> some View {
        if #available(macOS 26.0, iOS 26.0, *) {
            buttonStyle(.glassProminent)
        } else {
            buttonStyle(PressableStyle(shape: .capsule, fill: .white, pressedFill: .white.opacity(0.8), height: 44, padding: 10))
        }
    }

    /// A glass button with a word on it, over the backdrop. Before glass it is a capsule drawn
    /// by hand, the look of the round buttons (`glassCircle`), not a small grey box.
    @ViewBuilder
    func glassCapsuleButton() -> some View {
        if #available(macOS 26.0, iOS 26.0, *) {
            buttonStyle(.glass)
        } else {
            buttonStyle(CapsuleButtonStyle())
        }
    }

    /// The main button of a full screen (Try Again, Search This Network): prominent glass, or
    /// before glass a capsule in the accent color, the shape of the plain ones beside it.
    @ViewBuilder
    func glassProminentCapsuleButton() -> some View {
        if #available(macOS 26.0, iOS 26.0, *) {
            buttonStyle(.glassProminent)
        } else {
            buttonStyle(PressableStyle(shape: .capsule, fill: .accentColor, pressedFill: .accentColor.opacity(0.75),
                                       height: 40, padding: 18))
                .foregroundStyle(.white)
        }
    }

    /// `.buttonStyle(.glass)`, or `.bordered` before glass.
    @ViewBuilder
    func glassButton() -> some View {
        if #available(macOS 26.0, iOS 26.0, *) { buttonStyle(.glass) } else { buttonStyle(.bordered) }
    }

    /// `.buttonStyle(.glassProminent)`, or `.borderedProminent` before glass.
    @ViewBuilder
    func glassProminentButton() -> some View {
        if #available(macOS 26.0, iOS 26.0, *) { buttonStyle(.glassProminent) } else { buttonStyle(.borderedProminent) }
    }

    @ViewBuilder
    func scrollEdgeEffectHiddenIfAvailable(_ hidden: Bool, for edges: Edge.Set) -> some View {
        if #available(macOS 26.0, iOS 26.0, *) { scrollEdgeEffectHidden(hidden, for: edges) } else { self }
    }
}

private struct CapsuleButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        PressableStyle(shape: .capsule, fill: .white.opacity(0.14), pressedFill: .white.opacity(0.3), height: 40, padding: 26)
            .makeBody(configuration: configuration)
            .font(.body.weight(.semibold))
    }
}

/// A hand-drawn button before glass: its fill brightens and it dips a little under the press,
/// then springs back, as a glass button does.
private struct PressableStyle<S: Shape>: ButtonStyle {
    let shape: S
    let fill: Color
    let pressedFill: Color
    var height: CGFloat?
    var padding: CGFloat = 0
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, padding)
            .frame(height: height)
            .background(configuration.isPressed ? pressedFill : fill, in: shape)
            .contentShape(shape)
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.92 : 1)
            .opacity(isEnabled ? 1 : 0.5)
            .animation(.spring(duration: 0.25, bounce: 0.4), value: configuration.isPressed)
    }
}

/// `GlassEffectContainer` (glass shapes that blend), or the content alone before glass.
struct GlassGroup<Content: View>: View {
    var spacing: CGFloat?
    @ViewBuilder var content: Content

    init(spacing: CGFloat? = nil, @ViewBuilder content: () -> Content) {
        self.spacing = spacing
        self.content = content()
    }

    var body: some View {
        if #available(macOS 26.0, iOS 26.0, *) {
            GlassEffectContainer(spacing: spacing) { content }
        } else {
            content
        }
    }
}
