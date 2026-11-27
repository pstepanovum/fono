import AVFoundation
import Foundation

/// A recording is captured as 16-bit PCM in a CAF file, then encoded to the `audio.m4a` (AAC mono,
/// 24 kHz, 48 kbps) that syncs.
///
/// An M4A, and AAC in any container, only becomes readable once its index is written when
/// recording stops, so a recording cut off by iOS (a crash, the app killed in the background) was
/// lost whole. PCM in CAF stays readable up to the last sample written, so the next launch can
/// still save it. The cost is space while recording: about 170 MB an hour, gone once encoded.
public enum CaptureFile {
    public static let sampleRate: Double = 24_000

    static let outputSettings: [String: Any] = [
        AVFormatIDKey: kAudioFormatMPEG4AAC,
        AVSampleRateKey: sampleRate,
        AVNumberOfChannelsKey: 1,
        AVEncoderBitRateKey: 48_000,
        AVEncoderAudioQualityKey: AVAudioQuality.high.rawValue,
    ]

    /// Encodes `capture` into `output`, then removes the capture. A partial capture left by a
    /// closed app works the same way. On failure the capture is kept and nothing is written.
    public static func finish(_ capture: URL, into output: URL) throws {
        let partial = output.deletingLastPathComponent().appendingPathComponent("audio.partial.m4a")
        try? FileManager.default.removeItem(at: partial)
        do {
            let source = try AVAudioFile(forReading: capture)
            guard source.length > 0 else { throw CaptureError.unreadable }
            let format = source.processingFormat
            let chunk: AVAudioFrameCount = 24_000
            guard let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: chunk) else { throw CaptureError.unreadable }
            do {
                let target = try AVAudioFile(forWriting: partial, settings: outputSettings,
                                             commonFormat: format.commonFormat, interleaved: format.isInterleaved)
                while source.framePosition < source.length {
                    try source.read(into: buffer, frameCount: chunk)
                    if buffer.frameLength == 0 { break }
                    try target.write(from: buffer)
                }
            } // the target is closed (and its index written) here
            guard WaveformBuilder.duration(partial) > 0 else { throw CaptureError.unreadable }
        } catch {
            try? FileManager.default.removeItem(at: partial)
            throw error
        }
        if FileManager.default.fileExists(atPath: output.path) {
            try FileManager.default.removeItem(at: output)
        }
        try FileManager.default.moveItem(at: partial, to: output)
        try? FileManager.default.removeItem(at: capture)
    }

    public enum CaptureError: Error { case unreadable }
}
