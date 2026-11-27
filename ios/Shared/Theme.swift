import FonoKit
import SwiftUI
import UIKit

/// Fono's colours, the same tokens as src/styles.css on the Mac: green on near-black in dark mode,
/// deeper green on soft white in light mode.
enum Palette {
    static let bg = dynamic(light: 0xF3F5F2, dark: 0x0A0F0C)
    static let panel = dynamic(light: 0xEAEEE9, dark: 0x0E1511)
    static let raised = dynamic(light: 0xFFFFFF, dark: 0x131C17)
    static let hover = dynamic(light: 0xE1E7E1, dark: 0x18231D)
    static let line = dynamic(light: 0xDDE3DD, dark: 0x1E2A23)
    static let lineStrong = dynamic(light: 0xC9D2CA, dark: 0x2A3A31)
    static let text = dynamic(light: 0x0C1610, dark: 0xECF3EE)
    static let muted = dynamic(light: 0x56665D, dark: 0x8B9C92)
    static let faint = dynamic(light: 0x879489, dark: 0x5C6C63)
    static let accent = dynamic(light: 0x0F8F52, dark: 0x19B36B)
    static let accentStrong = dynamic(light: 0x0B7743, dark: 0x12985A)
    static let accentSoft = dynamic(light: 0x0F8F52, dark: 0x19B36B, alpha: (0.10, 0.12))
    static let accentInk = dynamic(light: 0xFFFFFF, dark: 0x04150C)
    static let rec = dynamic(light: 0xE2402F, dark: 0xFF5B49)
    static let warn = dynamic(light: 0xA67A06, dark: 0xE9B949)

    /// Speaker colours: the Mac's palette (src/transcript.ts) in dark mode, and the same hues
    /// darkened in light mode, where the Mac's amber and blue names fall under 2:1 on the soft white.
    static let speakers: [Color] = zip(
        [0x9A6F00, 0x2D74B3, 0xBF4A35, 0x7D52C4, 0x1F7F76, 0xA84C96] as [UInt32],
        [0xE9B949, 0x5AA9E6, 0xE3735E, 0xB48EF0, 0x4FC1B6, 0xD98ACB] as [UInt32]
    ).map { dynamic(light: $0.0, dark: $0.1) }

    static func speaker(_ key: String) -> Color {
        guard let index = TranscriptFormat.colorIndex(key, paletteCount: speakers.count) else { return accent }
        return speakers[index]
    }

    private static func dynamic(light: UInt32, dark: UInt32, alpha: (CGFloat, CGFloat) = (1, 1)) -> Color {
        Color(UIColor { traits in
            traits.userInterfaceStyle == .dark ? UIColor(hex: dark, alpha: alpha.1) : UIColor(hex: light, alpha: alpha.0)
        })
    }
}

extension UIColor {
    convenience init(hex: UInt32, alpha: CGFloat = 1) {
        self.init(red: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255, blue: CGFloat(hex & 0xFF) / 255, alpha: alpha)
    }
}

extension Color {
    init(hex: UInt32) { self.init(uiColor: UIColor(hex: hex)) }
}

/// 2 to 3 points of radius, never pills.
enum Radius {
    static let small: CGFloat = 2
    static let base: CGFloat = 3
}

/// The three families the Mac uses, bundled as variable fonts: Unbounded for the wordmark and call
/// titles, Bricolage Grotesque for text, JetBrains Mono for times and numbers. Sizes follow Dynamic
/// Type relative to `style`.
enum FonoFont {
    enum Family: String {
        case display = "Unbounded"
        case body = "Bricolage Grotesque"
        case mono = "JetBrains Mono"
    }

    static func display(_ size: CGFloat, weight: CGFloat = 500, relativeTo style: UIFont.TextStyle = .title2) -> Font {
        make(.display, size, weight, style)
    }

    static func body(_ size: CGFloat, weight: CGFloat = 400, relativeTo style: UIFont.TextStyle = .body) -> Font {
        make(.body, size, weight, style)
    }

    static func mono(_ size: CGFloat, weight: CGFloat = 400, relativeTo style: UIFont.TextStyle = .caption1) -> Font {
        make(.mono, size, weight, style)
    }

    static func uiFont(_ family: Family, _ size: CGFloat, _ weight: CGFloat, _ style: UIFont.TextStyle) -> UIFont {
        // 'wght' and, for Bricolage, 'opsz' (optical size follows the point size).
        var axes: [NSNumber: NSNumber] = [0x7767_6874: NSNumber(value: Double(weight))]
        if family == .body { axes[0x6F70_737A] = NSNumber(value: Double(min(max(size, 12), 96))) }
        let descriptor = UIFontDescriptor(fontAttributes: [
            .family: family.rawValue,
            UIFontDescriptor.AttributeName(rawValue: kCTFontVariationAttribute as String): axes,
        ])
        let font = UIFont(descriptor: descriptor, size: size)
        let base = font.familyName == family.rawValue ? font : UIFont.systemFont(ofSize: size, weight: weight >= 600 ? .semibold : weight >= 500 ? .medium : .regular)
        return UIFontMetrics(forTextStyle: style).scaledFont(for: base)
    }

    private static func make(_ family: Family, _ size: CGFloat, _ weight: CGFloat, _ style: UIFont.TextStyle) -> Font {
        Font(uiFont(family, size, weight, style))
    }
}

/// A Phosphor icon from the asset catalog (`ios/scripts/phosphor-icons.mjs`).
struct Icon: View {
    let name: String
    var size: CGFloat = 20

    init(_ name: String, size: CGFloat = 20) {
        self.name = name
        self.size = size
    }

    var body: some View {
        Image("Icons/\(name)")
            .renderingMode(.template)
            .resizable()
            .scaledToFit()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

/// The white geometric mark, tinted to the text colour so it reads in both modes.
struct LogoMark: View {
    var size: CGFloat = 28
    var body: some View {
        Image("Logo")
            .renderingMode(.template)
            .resizable()
            .scaledToFit()
            .frame(width: size, height: size)
            .foregroundStyle(Palette.text)
            .accessibilityHidden(true)
    }
}

/// The Fono wordmark: Unbounded, widely spaced, as in the Mac sidebar.
struct Wordmark: View {
    var size: CGFloat = 17
    var body: some View {
        HStack(spacing: size * 0.6) {
            LogoMark(size: size * 1.3)
            Text("FONO")
                .font(FonoFont.display(size, weight: 600))
                .tracking(size * 0.22)
                .foregroundStyle(Palette.text)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Fono")
    }
}

/// A plain outlined button in the Mac's style: raised fill, a hairline, 3 point corners.
struct FonoButtonStyle: ButtonStyle {
    enum Kind { case plain, primary, danger }
    var kind: Kind = .plain

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(FonoFont.body(15, weight: 550))
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .frame(minHeight: 44)
            .foregroundStyle(foreground)
            .background(
                RoundedRectangle(cornerRadius: Radius.base, style: .continuous)
                    .fill(background(pressed: configuration.isPressed))
            )
            .overlay(
                RoundedRectangle(cornerRadius: Radius.base, style: .continuous)
                    .strokeBorder(border, lineWidth: 1)
            )
            .contentShape(Rectangle())
    }

    private var foreground: Color {
        switch kind {
        case .plain: return Palette.text
        case .primary: return Palette.accentInk
        case .danger: return Palette.rec
        }
    }

    private var border: Color {
        kind == .primary ? Palette.accent : Palette.lineStrong
    }

    private func background(pressed: Bool) -> Color {
        switch kind {
        case .primary: return pressed ? Palette.accentStrong : Palette.accent
        default: return pressed ? Palette.hover : Palette.raised
        }
    }
}

extension View {
    /// The app's base surface.
    func fonoBackground() -> some View {
        scrollContentBackground(.hidden).background(Palette.bg)
    }
}
