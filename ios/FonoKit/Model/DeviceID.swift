import Foundation

/// Device ids look like `mac-3f9a2c` or `iphone-81d0e4` and appear in file names, so nothing else is
/// ever accepted as one.
public enum DeviceID {
    public static func isValid(_ id: String) -> Bool {
        let parts = id.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 2, parts[0] == "mac" || parts[0] == "iphone" else { return false }
        let hex = parts[1]
        return hex.count == 6 && hex.allSatisfy { ("0"..."9").contains($0) || ("a"..."f").contains($0) }
    }

    public static func makeIPhone() -> String {
        let hex = (0..<6).map { _ in String("0123456789abcdef".randomElement()!) }.joined()
        return "iphone-\(hex)"
    }

    /// This install's id, made once and kept in UserDefaults.
    public static func current(defaults: UserDefaults = .standard) -> String {
        if let saved = defaults.string(forKey: "syncDevice"), isValid(saved) { return saved }
        let made = makeIPhone()
        defaults.set(made, forKey: "syncDevice")
        return made
    }
}
