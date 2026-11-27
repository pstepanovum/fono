import AVFoundation
import Foundation

/// `waveform.json` for a phone recording: 600 bins of peaks. One microphone hears everyone, so the
/// peaks go on the "them" side and "you" stays silent, the same split the Mac's importer makes.
public enum WaveformBuilder {
    public static let bins = 600

    /// The loudest absolute sample in each of `bins` equal slices, rounded to 4 places.
    public static func peaks(_ samples: [Float], bins: Int = WaveformBuilder.bins) -> [Float] {
        var out = [Float](repeating: 0, count: bins)
        guard !samples.isEmpty, bins > 0 else { return out }
        let perBin = max(1, samples.count / bins)
        for (i, sample) in samples.enumerated() {
            let bin = min(i / perBin, bins - 1)
            out[bin] = max(out[bin], abs(sample))
        }
        return out.map(round4)
    }

    public static func waveform(fromPeaks them: [Float]) -> Waveform {
        Waveform(you: [Float](repeating: 0, count: them.count), them: them)
    }

    /// Reads an audio file in chunks (an hour of audio never sits in memory at once).
    public static func fromFile(_ url: URL, bins: Int = WaveformBuilder.bins) throws -> Waveform {
        let file = try AVAudioFile(forReading: url)
        let total = max(1, Int(file.length))
        let perBin = max(1, total / bins)
        var out = [Float](repeating: 0, count: bins)
        let chunk: AVAudioFrameCount = 32_768
        guard let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: chunk) else {
            return waveform(fromPeaks: out)
        }
        var frame = 0
        while file.framePosition < file.length {
            try file.read(into: buffer, frameCount: chunk)
            let count = Int(buffer.frameLength)
            if count == 0 { break }
            guard let channels = buffer.floatChannelData else { break }
            for c in 0..<Int(buffer.format.channelCount) {
                let data = channels[c]
                for i in 0..<count {
                    let bin = min((frame + i) / perBin, bins - 1)
                    let v = abs(data[i])
                    if v > out[bin] { out[bin] = v }
                }
            }
            frame += count
        }
        return waveform(fromPeaks: out.map { round4(min($0, 1)) })
    }

    /// Seconds of audio in a file, 0 when it cannot be read.
    public static func duration(_ url: URL) -> Double {
        guard let file = try? AVAudioFile(forReading: url), file.fileFormat.sampleRate > 0 else { return 0 }
        return Double(file.length) / file.fileFormat.sampleRate
    }

    private static func round4(_ v: Float) -> Float { (v * 10_000).rounded() / 10_000 }
}
