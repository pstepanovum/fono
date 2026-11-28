import Foundation

/// Where the mirror is: the `Fono` folder in iCloud Drive, reached through a folder the owner picked
/// once (a security-scoped bookmark), or a path given in `FONO_MIRROR` for tests and the Simulator.
public struct LibraryLocation: Codable, Hashable, Sendable {
    /// The bookmark to the folder the owner picked, nil for an override path.
    public var bookmark: Data?
    /// An absolute path, used instead of a bookmark (`FONO_MIRROR`).
    public var path: String?
    /// Path from the picked folder down to the mirror (empty when the owner picked `Fono` itself,
    /// `Fono` when they picked iCloud Drive).
    public var subpath: String

    public init(bookmark: Data?, path: String?, subpath: String) {
        self.bookmark = bookmark
        self.path = path
        self.subpath = subpath
    }

    public static func override(_ path: String) -> LibraryLocation {
        LibraryLocation(bookmark: nil, path: path, subpath: "")
    }

    /// A folder the app may read and write while it holds the security scope.
    public final class Access: @unchecked Sendable {
        public let picked: URL
        public let mirror: URL
        private let scoped: Bool
        /// A fresh bookmark when the saved one went stale and should be replaced.
        public let refreshedBookmark: Data?

        init(picked: URL, mirror: URL, scoped: Bool, refreshedBookmark: Data?) {
            self.picked = picked
            self.mirror = mirror
            self.scoped = scoped
            self.refreshedBookmark = refreshedBookmark
        }

        deinit {
            if scoped { picked.stopAccessingSecurityScopedResource() }
        }
    }

    public enum ResolveError: LocalizedError {
        case gone
        public var errorDescription: String? { "Choose the Fono folder in iCloud Drive again." }
    }

    /// Resolves the location and opens its security scope for as long as the returned `Access`
    /// lives.
    public func open() throws -> Access {
        if let path {
            let url = URL(fileURLWithPath: path, isDirectory: true)
            return Access(picked: url, mirror: url, scoped: false, refreshedBookmark: nil)
        }
        guard let bookmark else { throw ResolveError.gone }
        var stale = false
        guard let url = try? URL(resolvingBookmarkData: bookmark, options: [], relativeTo: nil, bookmarkDataIsStale: &stale) else {
            throw ResolveError.gone
        }
        let scoped = url.startAccessingSecurityScopedResource()
        let fresh = stale ? try? url.bookmarkData(options: .minimalBookmark, includingResourceValuesForKeys: nil, relativeTo: nil) : nil
        let mirror = subpath.isEmpty ? url : url.appendingPathComponent(subpath, isDirectory: true)
        guard FileManager.default.fileExists(atPath: mirror.path) else {
            if scoped { url.stopAccessingSecurityScopedResource() }
            throw ResolveError.gone
        }
        return Access(picked: url, mirror: mirror, scoped: scoped, refreshedBookmark: fresh)
    }

    // MARK: Checking a picked folder

    public enum Verdict: Equatable, Sendable {
        /// The folder is Fono's mirror (it has fono-sync.json), at `subpath` below the pick.
        case mirror(subpath: String)
        /// An empty folder named Fono, or a folder with no Fono inside: Fono can set up its folder
        /// at `subpath` (after the owner agrees).
        case canCreate(subpath: String)
        /// Something else; picking it was a mistake.
        case wrongFolder
    }

    /// Looks at a folder the owner picked. Call with its security scope open.
    public static func check(_ picked: URL) -> Verdict {
        let fm = FileManager.default
        let files = CoordinatedFiles()
        if fm.fileExists(atPath: picked.appendingPathComponent("fono-sync.json").path) { return .mirror(subpath: "") }
        let child = picked.appendingPathComponent("Fono", isDirectory: true)
        if fm.fileExists(atPath: child.appendingPathComponent("fono-sync.json").path) { return .mirror(subpath: "Fono") }
        // A marker that iCloud has not downloaded yet still counts.
        if (try? files.list(picked))?.contains(where: { $0.lastPathComponent == ".fono-sync.json.icloud" }) == true { return .mirror(subpath: "") }
        if (try? files.list(child))?.contains(where: { $0.lastPathComponent == ".fono-sync.json.icloud" }) == true { return .mirror(subpath: "Fono") }

        let visible = ((try? files.list(picked)) ?? []).filter { !$0.lastPathComponent.hasPrefix(".") }
        if picked.lastPathComponent.caseInsensitiveCompare("Fono") == .orderedSame, visible.isEmpty { return .canCreate(subpath: "") }
        guard picked.lastPathComponent.caseInsensitiveCompare("Fono") != .orderedSame else { return .wrongFolder }
        if !fm.fileExists(atPath: child.path) { return .canCreate(subpath: "Fono") }
        let childVisible = ((try? files.list(child)) ?? []).filter { !$0.lastPathComponent.hasPrefix(".") }
        if childVisible.isEmpty { return .canCreate(subpath: "Fono") }
        return .wrongFolder
    }

    /// Sets up an empty mirror: the format marker and the three folders. The Mac adopts it when its
    /// switch is turned on.
    public static func create(at mirror: URL, device: String, now: Date = Date()) throws {
        let files = CoordinatedFiles()
        for name in ["calls", "library", "devices"] {
            try files.makeFolder(mirror.appendingPathComponent(name, isDirectory: true))
        }
        let marker = SyncMarker(created: FonoDate.format(now), by: device)
        try files.write(MirrorStore.encode(marker), to: mirror.appendingPathComponent("fono-sync.json"))
    }

    /// Makes the location to save after the owner picked `picked` and the check passed.
    public static func make(picked: URL, subpath: String) throws -> LibraryLocation {
        let bookmark = try picked.bookmarkData(options: .minimalBookmark, includingResourceValuesForKeys: nil, relativeTo: nil)
        return LibraryLocation(bookmark: bookmark, path: nil, subpath: subpath)
    }
}
