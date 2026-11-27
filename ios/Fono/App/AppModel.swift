import FonoKit
import Foundation
import Observation
import UIKit

/// The app's state: where the mirror is, the last snapshot of it, and the sync line. File work
/// runs off the main thread through `MirrorStore`; the UI only ever reads `snapshot`.
@MainActor
@Observable
final class AppModel {
    enum SyncState: Equatable {
        case notSetUp
        case checking
        case upToDate(Date)
        case waiting(Int)
        case problem(String)
    }

    /// A folder the owner picked that has no Fono mirror yet, waiting for them to agree to make one.
    struct PendingCreate: Identifiable {
        let id = UUID()
        let picked: URL
        let subpath: String
        var folderName: String { subpath.isEmpty ? picked.lastPathComponent : "\(picked.lastPathComponent) › \(subpath)" }
    }

    let device = DeviceID.current()
    private(set) var snapshot: LibrarySnapshot
    private(set) var location: LibraryLocation?
    private(set) var sync: SyncState = .notSetUp
    var pendingCreate: PendingCreate?
    var pickError: String?

    var me: String {
        didSet { UserDefaults.standard.set(me, forKey: "ownerName") }
    }

    private var access: LibraryLocation.Access?
    private var store: MirrorStore?
    private var refreshTask: Task<Void, Never>?

    /// FONO_MIRROR points the app at a folder directly (tests, the Simulator); see project.yml.
    private let overridePath = ProcessInfo.processInfo.environment["FONO_MIRROR"].flatMap { $0.isEmpty ? nil : $0 }

    init() {
        me = UserDefaults.standard.string(forKey: "ownerName") ?? ""
        snapshot = LibrarySnapshot.load(from: Self.snapshotURL) ?? LibrarySnapshot()
        if let overridePath {
            location = .override(overridePath)
        } else if let data = try? Data(contentsOf: Self.locationURL) {
            location = try? JSONDecoder().decode(LibraryLocation.self, from: data)
        }
        if location != nil { sync = .checking }
    }

    var isSetUp: Bool { location != nil }

    /// The Mac this phone last heard from, for "Synced with Studio MacBook Pro, 2 minutes ago".
    var mac: DeviceInfo? {
        snapshot.devices.filter { $0.kind == "mac" }.max { ($0.lastSeenDate ?? .distantPast) < ($1.lastSeenDate ?? .distantPast) }
    }

    /// Where the library is, in words.
    var locationName: String {
        guard let location else { return "Not chosen" }
        if let path = location.path { return path }
        let picked = access?.picked.lastPathComponent
        let base = (picked == nil || picked == "com~apple~CloudDocs") ? "iCloud Drive" : picked!
        return location.subpath.isEmpty ? base : "\(base) › \(location.subpath)"
    }

    // MARK: Passes

    /// Runs a pass unless one is already running.
    func refresh() {
        guard refreshTask == nil else { return }
        refreshTask = Task { await runPass() }
    }

    /// For pull to refresh: waits for the pass.
    func refreshNow() async {
        if let refreshTask { await refreshTask.value; return }
        let task = Task { await runPass() }
        refreshTask = task
        await task.value
    }

    private func runPass() async {
        defer { refreshTask = nil }
        guard let location else { sync = .notSetUp; return }
        if store == nil {
            do {
                let opened = try location.open()
                if let fresh = opened.refreshedBookmark {
                    var updated = location
                    updated.bookmark = fresh
                    save(location: updated)
                }
                access = opened
                store = MirrorStore(root: opened.mirror, device: device)
            } catch {
                sync = .problem(error.localizedDescription)
                return
            }
        }
        guard let store else { return }
        if case .upToDate = sync {} else if case .waiting = sync {} else { sync = .checking }
        let previous = snapshot
        let name = UIDevice.current.name
        let result: Result<LibrarySnapshot, Error> = await Task.detached(priority: .userInitiated) {
            Result {
                let snap = try store.scan(previous: previous)
                try? store.touchDevice(name: name)
                return snap
            }
        }.value
        switch result {
        case .success(let snap):
            snapshot = snap
            try? snap.save(to: Self.snapshotURL)
            sync = snap.waiting > 0 ? .waiting(snap.waiting) : .upToDate(snap.scannedAt)
            // iCloud delivers asked-for files within seconds to minutes: look again shortly.
            if snap.waiting > 0 { scheduleFollowUp() }
        case .failure(let error):
            sync = .problem(error.localizedDescription)
        }
    }

    private var followUp: Task<Void, Never>?
    private func scheduleFollowUp() {
        followUp?.cancel()
        followUp = Task {
            try? await Task.sleep(for: .seconds(8))
            guard !Task.isCancelled else { return }
            refresh()
        }
    }

    // MARK: Edits

    func setPinned(_ pinned: Bool, _ id: String) {
        mutateLocally(id) { $0.record.pinned = pinned }
        perform { try $0.setPinned(pinned, call: id) }
    }

    func setFolder(_ folder: String?, _ id: String) {
        mutateLocally(id) { $0.record.folder = folder }
        perform { try $0.setFolder(folder, call: id) }
    }

    func addFolder(_ name: String) {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, !snapshot.folders.contains(where: { $0.caseInsensitiveCompare(clean) == .orderedSame }) else { return }
        let names = snapshot.folders + [clean]
        snapshot.folders = names
        perform { try $0.saveFolders(names) }
    }

    func moveFolders(from source: IndexSet, to destination: Int) {
        var names = snapshot.folders
        names.move(fromOffsets: source, toOffset: destination)
        snapshot.folders = names
        perform { try $0.saveFolders(names) }
    }

    private func mutateLocally(_ id: String, _ change: (inout CallEntry) -> Void) {
        guard let index = snapshot.calls.firstIndex(where: { $0.id == id }) else { return }
        change(&snapshot.calls[index])
    }

    /// Runs a write off the main thread, then a pass so the screen shows the merged result.
    private func perform(_ work: @escaping @Sendable (MirrorStore) throws -> Void) {
        guard let store else { return }
        Task {
            let error: Error? = await Task.detached(priority: .userInitiated) {
                do { try work(store); return nil } catch { return error }
            }.value
            if let error { sync = .problem(error.localizedDescription) }
            await refreshNow()
        }
    }

    // MARK: Choosing the folder

    /// Called with the folder the owner picked in the document picker.
    func picked(_ url: URL) {
        pickError = nil
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        switch LibraryLocation.check(url) {
        case .mirror(let subpath):
            adopt(url, subpath: subpath)
        case .canCreate(let subpath):
            pendingCreate = PendingCreate(picked: url, subpath: subpath)
        case .wrongFolder:
            pickError = "That folder isn't Fono's. In iCloud Drive, choose the folder named Fono, or iCloud Drive itself if there is none yet."
        }
    }

    /// The owner agreed to make the Fono folder in the folder they picked.
    func createPending() {
        guard let pending = pendingCreate else { return }
        pendingCreate = nil
        let scoped = pending.picked.startAccessingSecurityScopedResource()
        defer { if scoped { pending.picked.stopAccessingSecurityScopedResource() } }
        let mirror = pending.subpath.isEmpty ? pending.picked : pending.picked.appendingPathComponent(pending.subpath, isDirectory: true)
        do {
            try LibraryLocation.create(at: mirror, device: device)
            adopt(pending.picked, subpath: pending.subpath)
        } catch {
            pickError = "Fono could not make its folder there: \(error.localizedDescription)"
        }
    }

    private func adopt(_ picked: URL, subpath: String) {
        do {
            let made = try LibraryLocation.make(picked: picked, subpath: subpath)
            access = nil
            store = nil
            snapshot = LibrarySnapshot()
            save(location: made)
            sync = .checking
            refresh()
        } catch {
            pickError = "Fono could not keep access to that folder: \(error.localizedDescription)"
        }
    }

    private func save(location: LibraryLocation) {
        self.location = location
        guard overridePath == nil, let data = try? JSONEncoder().encode(location) else { return }
        try? FileManager.default.createDirectory(at: Self.supportFolder, withIntermediateDirectories: true)
        try? data.write(to: Self.locationURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }

    // MARK: Audio

    func audioURL(_ id: String) -> URL? {
        guard let store, snapshot.call(id)?.audio != AudioPresence.none else { return nil }
        return store.audioURL(id)
    }

    func waveform(_ id: String) async -> Waveform? {
        guard let store, snapshot.call(id)?.hasWaveform == true else { return nil }
        return await Task.detached { store.waveform(id) }.value
    }

    // MARK: Storage

    private static var supportFolder: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
    }

    private static var snapshotURL: URL { supportFolder.appendingPathComponent("library.json") }
    private static var locationURL: URL { supportFolder.appendingPathComponent("location.json") }
}
