import Foundation

/// The merge rule from docs/SYNC.md as a pure function. The Mac's `sync_merge.rs` must agree with it;
/// both read the cases in `sync-fixtures/merge/`.
///
/// - Every stamped field (`title`, `folder`, `pinned`, `speakers.<key>`, `transcript`, `summary`)
///   takes the value from the record with the newest stamp for that field. Ties on time go to the
///   greater device id.
/// - Fields nobody edits after the fact (`createdAt`, `origin`, `audioOwner`, `durationSecs`,
///   `hasAudio`, `audioBytes`, `hasVideo`) come from the origin's own record, or, when that has not
///   arrived, from the record with the newest stamp.
/// - `status` comes from the record whose transcript stamp won (it published that transcript and
///   knew whether it succeeded); without any transcript stamp, from the same record as the fields
///   above.
public enum Merge {
    public struct Result: Hashable, Sendable {
        /// The call as every device should see it, with the winning stamps.
        public var merged: CallRecord
        /// True when this device has its own record and it differs from `merged`, so it should
        /// write `merged` back as its `call.<device>.json`.
        public var publish: Bool
    }

    public static func merge(local: CallRecord?, remotes: [CallRecord]) -> Result {
        let all = (local.map { [$0] } ?? []) + remotes
        precondition(!all.isEmpty, "merge needs at least one record")

        let base = all.first { $0.writer == $0.origin && !$0.origin.isEmpty }
            ?? all.max { newestStamp($1).isNewer(than: newestStamp($0)) }!
        let fields = merge(local: local?.fields ?? [:], remotes: remotes.map(\.fields))

        var merged = base
        merged.writer = local?.writer ?? base.writer
        // Unstamped speaker names (written before stamps existed) are kept from the base record;
        // every stamped value comes from the merge.
        merged.speakers = base.speakers.filter { fields["speakers.\($0.key)"] == nil }
        merged.stamps = [:]
        merged.apply(fields)
        if let stamp = fields["transcript"]?.stamp, let publisher = all.first(where: { $0.stamps["transcript"] == stamp }) {
            merged.status = publisher.status
        }

        let publish: Bool = {
            guard let local else { return false }
            var mine = local
            mine.writer = merged.writer
            return mine != merged
        }()
        return Result(merged: merged, publish: publish)
    }

    /// The record whose stamp for `key` is newest.
    static func winner(for key: String, in records: [CallRecord]) -> CallRecord? {
        var best: CallRecord?
        for record in records {
            guard let stamp = record.stamps[key] else { continue }
            if let current = best?.stamps[key], !stamp.isNewer(than: current) { continue }
            best = record
        }
        return best
    }

    static func newestStamp(_ record: CallRecord) -> Stamp {
        record.stamps.values.max { $1.isNewer(than: $0) } ?? Stamp(at: "", by: "")
    }

    /// A local edit: `value` set on `field` by `device` at `date`, on top of the merged call.
    public static func edit(_ merged: CallRecord, device: String, at date: Date = Date(), change: (inout CallRecord) -> [String]) -> CallRecord {
        var record = merged
        record.writer = device
        let fields = change(&record)
        // Never stamp older than the stamp being replaced, even with a slow clock.
        for field in fields {
            var stamp = Stamp(date: date, by: device)
            if let old = merged.stamps[field], !stamp.isNewer(than: old) {
                stamp = Stamp(date: old.date.addingTimeInterval(0.001), by: device)
            }
            record.stamps[field] = stamp
        }
        return record
    }
}

/// Folder lists: the newest stamped list wins, then any folder a call is filed in but the list
/// lacks is added at the end, the way `store::folders()` does on the Mac.
public enum FolderMerge {
    public static func winning(_ lists: [FolderList]) -> FolderList? {
        lists.max { $1.stamp.isNewer(than: $0.stamp) }
    }

    public static func names(lists: [FolderList], calls: [CallRecord]) -> [String] {
        var names = winning(lists)?.names ?? []
        for call in calls.sorted(by: { $0.createdAt > $1.createdAt }) {
            guard let folder = call.folder, !folder.isEmpty else { continue }
            if !names.contains(where: { $0.caseInsensitiveCompare(folder) == .orderedSame }) {
                names.append(folder)
            }
        }
        return names
    }
}
