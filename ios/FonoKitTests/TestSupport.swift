import Foundation
import XCTest
@testable import FonoKit

/// Paths inside the repo. The Simulator runs on this Mac, so tests read the fixtures in place.
enum Repo {
    static let iosFolder = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
    static let root = iosFolder.deletingLastPathComponent()
    static let sampleMirror = iosFolder.appendingPathComponent("Fixtures/sample-mirror", isDirectory: true)
    static let mergeFixtures = root.appendingPathComponent("sync-fixtures/merge", isDirectory: true)
}

/// A scratch copy of the sample mirror, removed after the test.
func scratchMirror(_ test: XCTestCase) throws -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("fono-tests-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let mirror = dir.appendingPathComponent("Fono", isDirectory: true)
    try FileManager.default.copyItem(at: Repo.sampleMirror, to: mirror)
    test.addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
    return mirror
}

let sampleMac = "mac-3f9a2c"
let samplePhone = "iphone-81d0e4"

func date(_ text: String) -> Date { FonoDate.parse(text)! }
