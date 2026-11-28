import AVFoundation
import XCTest
@testable import FonoKit

final class CaptureFileTests: XCTestCase {
    private var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("capture-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: dir)
    }

    /// 16-bit PCM in CAF, the recorder's capture format, holding `seconds` of a tone.
    private func writeCapture(seconds: Double) throws -> URL {
        let url = dir.appendingPathComponent("audio.caf")
        let settings: [String: Any] = [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 24_000, AVNumberOfChannelsKey: 1,
                                       AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false]
        let format = AVAudioFormat(standardFormatWithSampleRate: 24_000, channels: 1)!
        let frames = AVAudioFrameCount(seconds * 24_000)
        let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frames)!
        buffer.frameLength = frames
        for i in 0..<Int(frames) { buffer.floatChannelData![0][i] = 0.3 * sinf(Float(i) * 2 * .pi * 440 / 24_000) }
        do {
            let file = try AVAudioFile(forWriting: url, settings: settings)
            try file.write(from: buffer)
        }
        return url
    }

    func testFinishEncodesTheCaptureAsM4A() throws {
        let capture = try writeCapture(seconds: 3)
        let output = dir.appendingPathComponent("audio.m4a")
        try CaptureFile.finish(capture, into: output)
        XCTAssertEqual(WaveformBuilder.duration(output), 3, accuracy: 0.1)
        let file = try AVAudioFile(forReading: output)
        XCTAssertEqual(file.fileFormat.streamDescription.pointee.mFormatID, kAudioFormatMPEG4AAC)
        XCTAssertEqual(file.fileFormat.sampleRate, 24_000)
        XCTAssertFalse(FileManager.default.fileExists(atPath: capture.path), "the capture is removed once the m4a is made")
        XCTAssertFalse(FileManager.default.fileExists(atPath: dir.appendingPathComponent("audio.partial.m4a").path))
    }

    /// What a killed app leaves: the CAF's data chunk still says "size unknown" (-1) and the
    /// file simply stops. Everything up to there is saved.
    func testACutOffCaptureIsSavedUpToWhereItStops() throws {
        let capture = try writeCapture(seconds: 4)
        var bytes = try Data(contentsOf: capture)
        // Find the 'data' chunk and mark its size unknown, as CoreAudio does until the file is closed.
        let tag = Data("data".utf8)
        let at = try XCTUnwrap(bytes.range(of: tag)).upperBound
        bytes.replaceSubrange(at..<at + 8, with: Data(repeating: 0xFF, count: 8))
        bytes.removeLast(24_000) // a quarter second of samples never made it to disk
        try bytes.write(to: capture)
        let output = dir.appendingPathComponent("audio.m4a")
        try CaptureFile.finish(capture, into: output)
        XCTAssertEqual(WaveformBuilder.duration(output), 3.5, accuracy: 0.15)
    }

    func testAnUnreadableCaptureIsKept() throws {
        let capture = dir.appendingPathComponent("audio.caf")
        try Data("not audio".utf8).write(to: capture)
        let output = dir.appendingPathComponent("audio.m4a")
        do {
            try CaptureFile.finish(capture, into: output)
            XCTFail("expected a failure")
        } catch {}
        XCTAssertTrue(FileManager.default.fileExists(atPath: capture.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: output.path))
    }
}
