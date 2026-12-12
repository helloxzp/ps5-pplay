import SwiftUI

/// Where a pop-up menu's levels go and when the pointer heads for one, in AppKit's screen
/// coordinates (y up). Plain arithmetic, apart from the windows, for the tests.
enum PopMenuGeometry {
    /// A submenu of `size` beside `row` of a level whose window is `parent`: on the right, its
    /// first row level with `row` (`inset` is a level's own padding), slightly over the parent
    /// as a menu's; on the left when the right has no room; moved up or down to stay on `screen`.
    static func submenuFrame(size: CGSize, row: CGRect, parent: CGRect, screen: CGRect,
                             inset: CGFloat = 5, overlap: CGFloat = 2) -> CGRect {
        var x = parent.maxX - overlap
        if x + size.width > screen.maxX { x = parent.minX + overlap - size.width }
        x = max(screen.minX, min(x, screen.maxX - size.width))
        var y = row.maxY + inset - size.height
        y = max(screen.minY, min(y, screen.maxY - size.height))
        return CGRect(origin: CGPoint(x: x, y: y), size: size)
    }

    /// The pointer, moving from `from` to `to`, heads for `target`: `to` lies in the triangle
    /// between `from` and the target's near edge. Rows passed on the way then don't take over,
    /// as a menu keeps its open submenu while the pointer crosses to it.
    /// Only a move that makes `progress` toward it across counts: a slow drift along the list
    /// lies in the triangle too, nearly whichever way it goes, and the next row would never light.
    static func isAiming(from: CGPoint, to: CGPoint, at target: CGRect, progress: CGFloat = 6) -> Bool {
        let toward = target.midX >= from.x ? to.x - from.x : from.x - to.x
        guard toward >= progress else { return false }
        let x = target.midX >= from.x ? target.minX : target.maxX
        let a = from, b = CGPoint(x: x, y: target.maxY), c = CGPoint(x: x, y: target.minY)
        func side(_ p: CGPoint, _ q: CGPoint, _ r: CGPoint) -> CGFloat {
            (p.x - r.x) * (q.y - r.y) - (q.x - r.x) * (p.y - r.y)
        }
        let d1 = side(to, a, b), d2 = side(to, b, c), d3 = side(to, c, a)
        let negative = d1 < 0 || d2 < 0 || d3 < 0
        let positive = d1 > 0 || d2 > 0 || d3 > 0
        return !(negative && positive)
    }
}

#if os(macOS)
/// A menu that opens in a popover (its arrow, corners and animation), its submenus beside it in
/// windows of the same look, and behaves as a menu: a row lights under the pointer, a submenu
/// opens when the pointer rests on its row and stays while the pointer heads for it, the keys
/// move through it, and choosing, a click elsewhere, Esc or another app closes it.
///
/// One controller owns every level, the pointer and the keys while it is open: a level's own
/// views would lose the pointer to another level's window, and SwiftUI's updates would make and
/// free its windows at times of their own.
@MainActor
final class PopMenu {
    static let shared = PopMenu()

    struct Section {
        var title: String?
        /// Laid out across, each a round icon over its caption, as the bar's buttons; else rows.
        var tiles = false
        var items: [Item]
    }

    struct Item {
        /// A row's text; a tile's name for VoiceOver.
        let title: String
        var symbol: String?
        /// Under a tile, as printed on what it presses; else its title.
        var caption: String?
        var checked = false
        var enabled = true
        /// Choosing it leaves the menu open, for pressing again.
        var keepsOpen = false
        var run: (() -> Void)?
        /// Made when it opens, from the settings then.
        var submenu: (() -> [Section])?

        static func submenu(_ title: String, symbol: String? = nil, _ make: @escaping () -> [Section]) -> Item {
            Item(title: title, symbol: symbol, submenu: make)
        }
    }

    /// The choices of a stored setting, grouped as the option groups them, the stored one checked.
    static func choices<T: SettingOption & RawRepresentable>(_ key: String, _ fallback: T,
                                                            title: String? = nil) -> [Section] {
        let stored = (UserDefaults.standard.object(forKey: key) as? T.RawValue).flatMap(T.init) ?? fallback
        return T.sections.enumerated().map { i, section in
            Section(title: section.title ?? (i == 0 ? title : nil), items: section.cases.map { value in
                Item(title: value.title, checked: value == stored, run: {
                    UserDefaults.standard.set(value.rawValue, forKey: key)
                })
            })
        }
    }

    /// A stored switch, checked when on.
    static func toggle(_ title: String, _ key: String, _ fallback: Bool) -> Item {
        let on = UserDefaults.standard.object(forKey: key) as? Bool ?? fallback
        return Item(title: title, checked: on, run: { UserDefaults.standard.set(!on, forKey: key) })
    }

    /// One open level: what it lists and which row is lit, for its view; its window, for the
    /// controller.
    @MainActor @Observable final class Level {
        let sections: [Section]
        /// The rows, all sections in order: a row's number in it is its index.
        let items: [Item]
        /// Icons in a gutter, when any row has one; else room for a check mark.
        let icons: Bool
        var lit: Int?
        /// The row whose submenu is open.
        var open: Int?
        /// Each row's frame in the level's view.
        var frames: [Int: CGRect] = [:]
        @ObservationIgnored weak var view: NSView?
        @ObservationIgnored var panel: NSPanel?

        init(_ sections: [Section]) {
            self.sections = sections
            items = sections.flatMap(\.items)
            icons = items.contains { $0.symbol != nil }
        }

        var window: NSWindow? { view?.window }
    }

    private var levels: [Level] = []
    private var popover: NSPopover?
    private var watch: Timer?
    private var monitor: Any?
    private var observers: [NSObjectProtocol] = []
    private var lastPoint = NSEvent.mouseLocation
    /// The pointer's places over the last moment.
    private var trail: [(at: Date, point: CGPoint)] = []
    /// A row whose submenu opens once the pointer has rested on it a moment.
    private var pendingOpen: (level: Int, row: Int, at: Date)?
    /// The pointer heads for an open submenu: the row it is over takes over only after this.
    private var holdUntil: Date?
    /// What it opened over: gone (the quick menu closed by the pad), the menu goes too.
    private weak var anchor: NSView?
    /// The part of `anchor` it opened over, when not the whole of it.
    private var anchorRect: CGRect?

    var isOpen: Bool { popover != nil }

    /// Opens the menu over `anchor` (`edge` of it: above or below), or closes it when it is open
    /// there; open over another, it moves here. `rect`: the part of `anchor` to open over, y down
    /// from its top (a button the stream overlay draws); all of it when nil.
    func toggle(_ sections: [Section], from anchor: NSView, rect: CGRect? = nil, edge: VerticalEdge = .top) {
        if isOpen {
            let same = self.anchor === anchor && anchorRect == rect
            close()
            if same { return }
        }
        anchorRect = rect
        guard let window = anchor.window, window.isVisible else { return }
        let level = Level(sections)
        let host = NSHostingController(rootView: PopMenuLevelView(level: level))
        let popover = NSPopover()
        popover.behavior = .applicationDefined
        popover.animates = true
        popover.contentViewController = host
        popover.contentSize = host.view.fittingSize
        // The anchor is a plain view, its y upward: its top is its maxY.
        let within = rect.map { r in
            anchor.isFlipped ? r : CGRect(x: r.minX, y: anchor.bounds.height - r.maxY, width: r.width, height: r.height)
        } ?? anchor.bounds
        popover.show(relativeTo: within, of: anchor, preferredEdge: edge == .top ? .maxY : .minY)
        level.view = host.view
        self.popover = popover
        self.anchor = anchor
        levels = [level]
        start(watching: window)
    }

    func close() {
        guard let popover else { return }
        self.popover = nil
        stop()
        for level in levels.dropFirst() {
            guard let panel = level.panel else { continue }
            panel.parent?.removeChildWindow(panel)
            NSAnimationContext.runAnimationGroup({ $0.duration = 0.15; panel.animator().alphaValue = 0 }) {
                MainActor.assumeIsolated { panel.orderOut(nil) }
            }
        }
        levels = []
        pendingOpen = nil
        holdUntil = nil
        popover.close()
    }

    // MARK: Watching

    private func start(watching window: NSWindow) {
        lastPoint = NSEvent.mouseLocation
        trail = []
        // The pointer's place, read each frame: a level's window gets no moves while another's
        // does, and a move between them can be missed.
        let watch = Timer(timeInterval: 1.0 / 120, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        RunLoop.main.add(watch, forMode: .common)
        self.watch = watch
        monitor = NSEvent.addLocalMonitorForEvents(
            matching: [.leftMouseDown, .leftMouseUp, .rightMouseDown, .otherMouseDown, .keyDown]
        ) { [weak self] event in
            // A key's fields only from a key: AppKit raises on them for a click.
            let type = event.type
            let keyCode = type == .keyDown ? event.keyCode : 0
            let command = event.modifierFlags.contains(.command)
            let takes = MainActor.assumeIsolated { self?.takes(type, keyCode: keyCode, command: command) ?? false }
            return takes ? nil : event
        }
        let center = NotificationCenter.default
        observers = [
            center.addObserver(forName: NSApplication.didResignActiveNotification, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.close() }
            },
            center.addObserver(forName: NSWindow.willCloseNotification, object: window, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.close() }
            },
            // Closed some other way (its window went): let go too.
            center.addObserver(forName: NSPopover.didCloseNotification, object: popover, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.close() }
            },
        ]
    }

    private func stop() {
        watch?.invalidate()
        watch = nil
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
    }

    private func tick() {
        guard anchor?.window != nil else {
            close()
            return
        }
        let now = Date()
        let point = NSEvent.mouseLocation
        if point != lastPoint {
            lastPoint = point
            // Where the pointer was a moment ago, for which way it is heading.
            trail.append((now, point))
            trail.removeAll { now.timeIntervalSince($0.at) > 0.1 }
            moved(from: trail.first?.point ?? point, to: point)
        }
        if let until = holdUntil, now >= until {
            holdUntil = nil
            if let hit = hit(point), let row = hit.row { light(hit.level, row, opening: true) }
        }
        if let pending = pendingOpen, now >= pending.at {
            pendingOpen = nil
            if pending.level < levels.count, levels[pending.level].lit == pending.row {
                openSubmenu(level: pending.level, row: pending.row)
            }
        }
    }

    private func moved(from: CGPoint, to: CGPoint) {
        guard let hit = hit(to) else {
            // Outside: each level shows only the way to its open submenu.
            for level in levels { level.lit = level.open }
            pendingOpen = nil
            return
        }
        guard let row = hit.row else {
            levels[hit.level].lit = levels[hit.level].open
            return
        }
        let level = levels[hit.level]
        if let open = level.open, open != row, hit.level + 1 < levels.count,
           let child = shown(hit.level + 1),
           PopMenuGeometry.isAiming(from: from, to: to, at: child) {
            // A moment's grace, once: moves within it don't stretch it, or a hand's tremor
            // toward a tall submenu would hold the row under the pointer off for good.
            if holdUntil == nil { holdUntil = Date().addingTimeInterval(0.3) }
            return
        }
        holdUntil = nil
        light(hit.level, row, opening: true)
    }

    /// Lights `row` of level `index`: its submenu stays if open, other levels below close, and
    /// (`opening`) its own submenu opens after a moment.
    private func light(_ index: Int, _ row: Int, opening: Bool) {
        let level = levels[index]
        for parent in levels[..<index] { parent.lit = parent.open }
        if level.open == row {
            closeLevels(after: index + 1)
            levels[index + 1].lit = levels[index + 1].open
        } else {
            closeLevels(after: index)
            if opening, level.items[row].submenu != nil {
                if pendingOpen?.level != index || pendingOpen?.row != row {
                    pendingOpen = (index, row, Date().addingTimeInterval(0.12))
                }
            } else {
                pendingOpen = nil
            }
        }
        level.lit = row
    }

    private func hit(_ point: CGPoint) -> (level: Int, row: Int?)? {
        for index in levels.indices.reversed() {
            guard shown(index)?.contains(point) == true else { continue }
            let row = levels[index].frames.keys.sorted().first { row in
                levels[index].items[row].enabled && (screenRect(index, row)?.contains(point) ?? false)
            }
            return (index, row)
        }
        return nil
    }

    /// What shows of a level, on the screen: a popover's window is larger, by a clear margin for
    /// its shadow and arrow, which is neither in the menu nor out of it to the eye.
    private func shown(_ index: Int) -> CGRect? {
        guard let view = levels[index].view, let window = view.window else { return nil }
        return window.convertToScreen(view.convert(view.bounds, to: nil))
    }

    private func screenRect(_ index: Int, _ row: Int) -> CGRect? {
        let level = levels[index]
        guard let view = level.view, let window = view.window, let frame = level.frames[row] else { return nil }
        return window.convertToScreen(view.convert(frame, to: nil))
    }

    // MARK: Levels

    private func openSubmenu(level index: Int, row: Int) {
        closeLevels(after: index)
        let parent = levels[index]
        guard let make = parent.items[row].submenu, let rowRect = screenRect(index, row),
              let parentWindow = parent.window, parentWindow.isVisible,
              let top = levels.first?.window else { return }
        let level = Level(make())
        let hosting = NSHostingView(rootView: PopMenuLevelView(level: level))
        let size = hosting.fittingSize
        let screen = parentWindow.screen?.visibleFrame ?? parentWindow.frame
        let frame = PopMenuGeometry.submenuFrame(size: size, row: rowRect, parent: shown(index) ?? parentWindow.frame,
                                                 screen: screen)

        let panel = NSPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.isReleasedWhenClosed = false
        panel.appearance = parentWindow.effectiveAppearance
        let material = NSVisualEffectView(frame: CGRect(origin: .zero, size: size))
        material.material = .popover
        material.state = .active
        // A mask, not a layer's corner radius: the window's shadow follows it.
        material.maskImage = Self.rounded(radius: 10)
        hosting.frame = material.bounds
        hosting.autoresizingMask = [.width, .height]
        material.addSubview(hosting)
        panel.contentView = material
        panel.alphaValue = 0
        // With the menu's first window, so all of them go together.
        top.addChildWindow(panel, ordered: .above)
        panel.invalidateShadow()
        NSAnimationContext.runAnimationGroup { $0.duration = 0.1; panel.animator().alphaValue = 1 }

        level.view = hosting
        level.panel = panel
        parent.open = row
        parent.lit = row
        levels.append(level)
    }

    /// Closes the levels below level `index`.
    private func closeLevels(after index: Int) {
        guard index < levels.count else { return }
        if levels.count > index + 1 {
            for level in levels[(index + 1)...] {
                guard let panel = level.panel else { continue }
                panel.parent?.removeChildWindow(panel)
                panel.orderOut(nil)
            }
            levels.removeSubrange((index + 1)...)
        }
        levels[index].open = nil
    }

    private func choose(_ index: Int, _ row: Int) {
        let item = levels[index].items[row]
        guard item.enabled else { return }
        if item.submenu != nil {
            openSubmenu(level: index, row: row)
            return
        }
        if item.keepsOpen {
            item.run?()
            return
        }
        close()
        item.run?()
    }

    // MARK: Clicks and keys

    /// Takes every click and key while open, as a menu does: true when the event is the menu's.
    private func takes(_ type: NSEvent.EventType, keyCode: UInt16, command: Bool) -> Bool {
        let point = NSEvent.mouseLocation
        switch type {
        case .leftMouseDown, .rightMouseDown, .otherMouseDown:
            guard let hit = hit(point) else {
                close()
                return true
            }
            if let row = hit.row, levels[hit.level].items[row].submenu != nil {
                pendingOpen = nil
                if levels[hit.level].open != row { openSubmenu(level: hit.level, row: row) }
            }
            return true
        case .leftMouseUp:
            // Chosen on release, as a menu's.
            if let hit = hit(point), let row = hit.row, levels[hit.level].items[row].submenu == nil {
                choose(hit.level, row)
            }
            return true
        case .keyDown where command:
            // A shortcut (⌘Q, ⌘K) closes the menu and still does what it does.
            close()
            return false
        case .keyDown:
            key(keyCode)
            return true
        default:
            return false
        }
    }

    private func key(_ keyCode: UInt16) {
        // The level the keys move in: the deepest one with a row lit.
        let index = levels.lastIndex { $0.lit != nil } ?? 0
        let level = levels[index]
        let enabled = level.items.indices.filter { level.items[$0].enabled }
        // Tiles lie across: left and right step through them, as up and down through rows.
        let across = level.sections.allSatisfy(\.tiles)
        let steps: (next: UInt16, back: UInt16) = across ? (124, 123) : (125, 126)
        switch keyCode {
        case steps.next, steps.back:
            let down = keyCode == steps.next
            let next: Int?
            if let lit = level.lit {
                next = down ? enabled.first { $0 > lit } : enabled.last { $0 < lit }
            } else {
                next = down ? enabled.first : enabled.last
            }
            if let next { light(index, next, opening: false) }
        case 124:  // right
            if let lit = level.lit, level.items[lit].submenu != nil {
                openSubmenu(level: index, row: lit)
                if let child = levels.last, child !== level {
                    child.lit = child.items.indices.first { child.items[$0].enabled }
                }
            }
        case 123:  // left
            back(from: index)
        case 53:  // Esc
            if levels.count > 1 { back(from: index) } else { close() }
        case 36, 76, 49:  // return, enter, space
            if let lit = level.lit {
                choose(index, lit)
                if level.items[lit].submenu != nil, let child = levels.last, child !== level {
                    child.lit = child.items.indices.first { child.items[$0].enabled }
                }
            }
        default:
            break
        }
    }

    /// Left or Esc in a submenu: back to the row that opened it.
    private func back(from index: Int) {
        // In the top level, a submenu opened by the pointer with nothing lit in it closes.
        let parent = max(index - 1, 0)
        let row = levels[parent].open ?? levels[parent].lit
        closeLevels(after: parent)
        levels[parent].lit = row
    }

    /// A stretchable rounded rectangle: the corners stay, the middle stretches.
    private static func rounded(radius: CGFloat) -> NSImage {
        let side = radius * 2 + 1
        let image = NSImage(size: NSSize(width: side, height: side), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }
}

/// One level of a `PopMenu`, drawn: the controller says which row is lit.
private struct PopMenuLevelView: View {
    let level: PopMenu.Level

    var body: some View {
        let starts = level.sections.indices.map { i in level.sections[..<i].reduce(0) { $0 + $1.items.count } }
        VStack(alignment: .leading, spacing: 0) {
            ForEach(level.sections.indices, id: \.self) { i in
                if i > 0 { Divider().padding(.vertical, 4) }
                if let title = level.sections[i].title {
                    Text(title)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                }
                if level.sections[i].tiles {
                    HStack(alignment: .top, spacing: 12) {
                        ForEach(level.sections[i].items.indices, id: \.self) { j in
                            tile(starts[i] + j)
                        }
                    }
                    .padding(5)
                } else {
                    ForEach(level.sections[i].items.indices, id: \.self) { j in
                        row(starts[i] + j)
                    }
                }
            }
        }
        .padding(5)
        .fixedSize()
        // The rows' frames from the level's own corner, which is its hosting view's: SwiftUI's
        // global space starts at the window's, and a popover's window has a margin around it.
        .coordinateSpace(.named(Self.space))
        .onPreferenceChange(RowFrames.self) { frames in
            MainActor.assumeIsolated { level.frames = frames }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Menu")
    }

    /// A round icon over its caption, as the bar's buttons; brighter when lit.
    private func tile(_ index: Int) -> some View {
        let item = level.items[index]
        let lit = level.lit == index && item.enabled
        return VStack(spacing: 5) {
            Image(systemName: item.symbol ?? "circle")
                .font(.body.weight(.semibold))
                .frame(width: 32, height: 32)
                .background(.white.opacity(lit ? 0.3 : 0.14), in: .circle)
            Text(verbatim: item.caption ?? item.title)
                .font(.caption)
                .foregroundStyle(lit ? .primary : .secondary)
        }
        .opacity(item.enabled ? 1 : 0.4)
        .contentShape(.rect)
        .background(GeometryReader { geo in
            Color.clear.preference(key: RowFrames.self, value: [index: geo.frame(in: .named(Self.space))])
        })
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(item.title)
        .accessibilityAddTraits(.isButton)
    }

    private func row(_ index: Int) -> some View {
        let item = level.items[index]
        let lit = level.lit == index && item.enabled
        return HStack(spacing: 6) {
            if level.icons {
                Image(systemName: item.symbol ?? "circle")
                    .frame(width: 18)
                    .opacity(item.symbol == nil ? 0 : 1)
            } else {
                Image(systemName: "checkmark")
                    .font(.caption.weight(.bold))
                    .frame(width: 12)
                    .opacity(item.checked ? 1 : 0)
            }
            Text(item.title)
            Spacer(minLength: 16)
            if item.submenu != nil {
                Image(systemName: "chevron.right").font(.caption.weight(.semibold))
            }
        }
        .padding(.horizontal, 8)
        .frame(height: 22)
        .foregroundStyle(lit ? Color.white : item.enabled ? Color.primary : Color.secondary)
        .background(lit ? Color.accentColor : .clear, in: .rect(cornerRadius: 5))
        .background(GeometryReader { geo in
            Color.clear.preference(key: RowFrames.self, value: [index: geo.frame(in: .named(Self.space))])
        })
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(item.title)
        .accessibilityValue(item.checked ? Text("Selected") : Text(""))
        .accessibilityAddTraits(.isButton)
    }

    private static let space = "popMenuLevel"

    private struct RowFrames: PreferenceKey {
        static let defaultValue: [Int: CGRect] = [:]
        static func reduce(value: inout [Int: CGRect], nextValue: () -> [Int: CGRect]) {
            value.merge(nextValue()) { $1 }
        }
    }
}

/// A button that opens a `PopMenu` over itself; the menu's sections are made as it opens.
struct PopMenuButton<Label: View>: View {
    let sections: () -> [PopMenu.Section]
    @ViewBuilder let label: Label
    @State private var anchor = PopMenuAnchor()

    var body: some View {
        Button {
            if let view = anchor.view { PopMenu.shared.toggle(sections(), from: view) }
        } label: { label }
            .popMenuAnchor(anchor)
    }
}

/// The AppKit view a `PopMenu` opens over: put on a view with `popMenuAnchor(_:)`.
@MainActor final class PopMenuAnchor { weak var view: NSView? }

extension View {
    func popMenuAnchor(_ anchor: PopMenuAnchor) -> some View {
        background(PopMenuAnchorView(anchor: anchor))
    }
}

private struct PopMenuAnchorView: NSViewRepresentable {
    let anchor: PopMenuAnchor
    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        anchor.view = view
        return view
    }
    func updateNSView(_ view: NSView, context: Context) { anchor.view = view }
}
#endif
