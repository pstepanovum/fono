import Foundation

/// Every read and write of the mirror goes through `NSFileCoordinator`, so iCloud's own process
/// never sees a half-written file and never swaps one out from under a read (docs/SYNC.md,
/// "Writing to the mirror").
public struct CoordinatedFiles: Sendable {
    /// Where files are written before being moved into place. Same volume as the app's data.
    public let staging: URL

    public init(staging: URL = FileManager.default.temporaryDirectory.appendingPathComponent("sync-staging", isDirectory: true)) {
        self.staging = staging
    }

    public enum FileError: LocalizedError {
        case coordination(Error)
        public var errorDescription: String? {
            switch self {
            case .coordination(let error): return error.localizedDescription
            }
        }
    }

    /// Reads a file's bytes. Without `.withoutChanges` the coordinator first has iCloud bring the
    /// file down if it is not on the device, so only call this for files known to be downloaded or
    /// small enough to wait for.
    public func read(_ url: URL) throws -> Data {
        var result: Result<Data, Error> = .failure(CocoaError(.fileReadUnknown))
        var coordError: NSError?
        NSFileCoordinator().coordinate(readingItemAt: url, options: [], error: &coordError) { actual in
            result = Result { try Data(contentsOf: actual) }
        }
        if let coordError { throw FileError.coordination(coordError) }
        return try result.get()
    }

    /// Lists a folder with a coordinated read, hidden files included (iCloud placeholders are
    /// hidden `.<name>.icloud` files).
    public func list(_ folder: URL) throws -> [URL] {
        var result: Result<[URL], Error> = .success([])
        var coordError: NSError?
        NSFileCoordinator().coordinate(readingItemAt: folder, options: [.immediatelyAvailableMetadataOnly], error: &coordError) { actual in
            result = Result {
                try FileManager.default.contentsOfDirectory(
                    at: actual,
                    includingPropertiesForKeys: [.isDirectoryKey, .ubiquitousItemDownloadingStatusKey],
                    options: []
                ).map { folder.appendingPathComponent($0.lastPathComponent) }
            }
        }
        if let coordError { throw FileError.coordination(coordError) }
        return try result.get()
    }

    /// Writes `data` to `url` by staging it first, then replacing the destination in one
    /// coordinated move. Skips the write when the file already holds exactly these bytes.
    @discardableResult
    public func write(_ data: Data, to url: URL) throws -> Bool {
        if let existing = try? Data(contentsOf: url), existing == data { return false }
        let fm = FileManager.default
        try fm.createDirectory(at: staging, withIntermediateDirectories: true)
        let staged = staging.appendingPathComponent(UUID().uuidString + "-" + url.lastPathComponent)
        try data.write(to: staged)
        defer { try? fm.removeItem(at: staged) }

        var result: Result<Void, Error> = .success(())
        var coordError: NSError?
        NSFileCoordinator().coordinate(writingItemAt: url, options: [.forReplacing], error: &coordError) { actual in
            result = Result {
                try fm.createDirectory(at: actual.deletingLastPathComponent(), withIntermediateDirectories: true)
                if fm.fileExists(atPath: actual.path) {
                    _ = try fm.replaceItemAt(actual, withItemAt: staged)
                } else {
                    try fm.moveItem(at: staged, to: actual)
                }
            }
        }
        if let coordError { throw FileError.coordination(coordError) }
        try result.get()
        return true
    }

    /// Copies a file (audio) into place the same way: staged copy, then one coordinated move.
    public func copy(_ source: URL, to url: URL) throws {
        let fm = FileManager.default
        try fm.createDirectory(at: staging, withIntermediateDirectories: true)
        let staged = staging.appendingPathComponent(UUID().uuidString + "-" + url.lastPathComponent)
        try fm.copyItem(at: source, to: staged)
        defer { try? fm.removeItem(at: staged) }

        var result: Result<Void, Error> = .success(())
        var coordError: NSError?
        NSFileCoordinator().coordinate(writingItemAt: url, options: [.forReplacing], error: &coordError) { actual in
            result = Result {
                try fm.createDirectory(at: actual.deletingLastPathComponent(), withIntermediateDirectories: true)
                if fm.fileExists(atPath: actual.path) {
                    _ = try fm.replaceItemAt(actual, withItemAt: staged)
                } else {
                    try fm.moveItem(at: staged, to: actual)
                }
            }
        }
        if let coordError { throw FileError.coordination(coordError) }
        try result.get()
    }

    public func makeFolder(_ url: URL) throws {
        var result: Result<Void, Error> = .success(())
        var coordError: NSError?
        NSFileCoordinator().coordinate(writingItemAt: url, options: [], error: &coordError) { actual in
            result = Result { try FileManager.default.createDirectory(at: actual, withIntermediateDirectories: true) }
        }
        if let coordError { throw FileError.coordination(coordError) }
        try result.get()
    }
}

/// What a file in the mirror looks like on this device right now.
public enum MirrorFile: Hashable, Sendable {
    /// Its bytes are here.
    case local(URL)
    /// iCloud knows it but has not downloaded it (a dataless file, or a legacy `.name.icloud`).
    case inCloud(URL)

    public var url: URL {
        switch self {
        case .local(let url), .inCloud(let url): return url
        }
    }

    public var isLocal: Bool {
        if case .local = self { return true }
        return false
    }

    /// Classifies a listed URL: legacy placeholders map to their real name, and a file whose
    /// downloading status says it is not current counts as in the cloud. Outside iCloud (tests,
    /// the simulator's sample folder) the status is absent, which means the file is local.
    public static func classify(_ listed: URL) -> (name: String, file: MirrorFile) {
        let name = listed.lastPathComponent
        if name.hasPrefix("."), name.hasSuffix(".icloud") {
            let real = String(name.dropFirst().dropLast(".icloud".count))
            return (real, .inCloud(listed.deletingLastPathComponent().appendingPathComponent(real)))
        }
        let values = try? listed.resourceValues(forKeys: [.ubiquitousItemDownloadingStatusKey])
        if let status = values?.ubiquitousItemDownloadingStatus, status == .notDownloaded {
            return (name, .inCloud(listed))
        }
        return (name, .local(listed))
    }
}
