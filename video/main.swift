// fono-video: records one window plus the webcam as a 1920x1080 video, composed live.
//
//   fono-video list
//       JSON: the windows that can be recorded, the cameras, and the permission states.
//   fono-video record --bundle <id> [--title <t>] [--camera <uniqueID>|none] [--corner br|bl|tr|tl]
//                     [--bubble s|m|l] --out <file.mp4> [--seconds <n>]
//       Writes H.264 video (no sound; Fono adds the call audio afterwards). Stops when stdin
//       closes, on SIGTERM, or after --seconds. While recording it takes commands on stdin, one per
//       line: "camera on", "camera off", "camera <uniqueID>", "corner br|bl|tr|tl", "bubble s|m|l", "stop".
//       Prints one JSON object per line:
//       {"event":"started","epochMs":…}  the wall-clock time of the first frame (video time 0)
//       {"event":"warning","message":…}  something to tell the owner; recording goes on
//       {"event":"error","message":…}    nothing was recorded
//       {"event":"done","frames":…,"seconds":…}

import AppKit
import AVFoundation
import CoreImage
import Foundation
import ScreenCaptureKit

let width = 1920
let height = 1080
let fps = 30.0

func emit(_ object: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: object) else { return }
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write("\n".data(using: .utf8)!)
}

func fail(_ message: String) -> Never {
    emit(["event": "error", "message": message])
    exit(1)
}

func option(_ name: String) -> String? {
    let args = CommandLine.arguments
    guard let i = args.firstIndex(of: name), i + 1 < args.count else { return nil }
    return args[i + 1]
}

// MARK: - Sources

func cameras() -> [AVCaptureDevice] {
    var types: [AVCaptureDevice.DeviceType] = [.builtInWideAngleCamera, .external]
    if #available(macOS 14.0, *) { types.append(.continuityCamera) }
    return AVCaptureDevice.DiscoverySession(deviceTypes: types, mediaType: .video, position: .unspecified).devices
}

func cameraPermission() -> String {
    switch AVCaptureDevice.authorizationStatus(for: .video) {
    case .authorized: return "granted"
    case .denied, .restricted: return "denied"
    default: return "unknown"
    }
}

func recordableWindows() async throws -> [SCWindow] {
    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
    return content.windows.filter { w in
        w.windowLayer == 0 && w.frame.width >= 320 && w.frame.height >= 240
            && w.owningApplication != nil && !(w.title ?? "").isEmpty
    }
}

func list() async {
    var out: [String: Any] = [:]
    do {
        let windows = try await recordableWindows()
        out["windows"] = windows.map { w in
            [
                "bundle": w.owningApplication?.bundleIdentifier ?? "",
                "app": w.owningApplication?.applicationName ?? "",
                "title": w.title ?? "",
                "width": Int(w.frame.width),
                "height": Int(w.frame.height),
                "onScreen": w.isOnScreen,
            ] as [String: Any]
        }
        out["screen"] = "granted"
    } catch {
        out["windows"] = []
        out["screen"] = CGPreflightScreenCaptureAccess() ? "granted" : "denied"
    }
    let preferred = AVCaptureDevice.default(for: .video)?.uniqueID
    out["cameras"] = cameras().map { ["id": $0.uniqueID, "name": $0.localizedName, "isDefault": $0.uniqueID == preferred] }
    out["camera"] = cameraPermission()
    emit(out)
    exit(0)
}

/// The window to record: same app, the same title if it is still there, else that app's
/// largest window (titles change as tabs and documents do).
func pickWindow(bundle: String, title: String?) async throws -> SCWindow? {
    let mine = try await recordableWindows().filter { $0.owningApplication?.bundleIdentifier == bundle }
    if let title, let exact = mine.first(where: { $0.title == title }) { return exact }
    let visible = mine.filter(\.isOnScreen)
    return (visible.isEmpty ? mine : visible).max { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
}

// MARK: - Recorder

final class Recorder: NSObject, SCStreamOutput, SCStreamDelegate, AVCaptureVideoDataOutputSampleBufferDelegate {
    let writer: AVAssetWriter
    let input: AVAssetWriterInput
    let adaptor: AVAssetWriterInputPixelBufferAdaptor
    let context = CIContext(options: [.cacheIntermediates: false])
    let compose = DispatchQueue(label: "compose")
    let captures = DispatchQueue(label: "captures")
    let lock = NSLock()
    var screen: CIImage?
    var camera: CIImage?
    var stream: SCStream?
    var session: AVCaptureSession?
    var timer: DispatchSourceTimer?
    var startHost: CFTimeInterval = 0
    var frames = 0
    var stopping = false
    // Layout, changeable while recording; read and written under `lock`.
    var corner: String
    var diameter: CGFloat = 0
    var cameraShown = true
    var cameraId: String?
    var mask = CIImage.empty()
    var ring = CIImage.empty()
    let black = CIImage(color: .black).cropped(to: CGRect(x: 0, y: 0, width: width, height: height))

    static func diameter(_ bubble: String) -> CGFloat {
        CGFloat(height) * (bubble == "s" ? 0.2 : bubble == "l" ? 0.34 : 0.26)
    }

    func setBubble(_ bubble: String) {
        let d = Recorder.diameter(bubble)
        let m = circle(radius: d / 2, color: .white)
        let r = circle(radius: d / 2 + 3, color: CIColor(red: 1, green: 1, blue: 1, alpha: 0.85))
        lock.lock(); diameter = d; mask = m; ring = r; camera = nil; lock.unlock()
    }

    init(out: URL, corner: String, bubble: String) throws {
        try? FileManager.default.removeItem(at: out)
        writer = try AVAssetWriter(outputURL: out, fileType: .mp4)
        input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: 8_000_000,
                AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
                AVVideoMaxKeyFrameIntervalKey: 60,
                AVVideoExpectedSourceFrameRateKey: 30,
            ],
        ])
        input.expectsMediaDataInRealTime = true
        adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: width,
            kCVPixelBufferHeightKey as String: height,
            kCVPixelBufferIOSurfacePropertiesKey as String: [:],
        ])
        writer.add(input)
        self.corner = corner
        super.init()
        setBubble(bubble)
    }

    func circle(radius: CGFloat, color: CIColor) -> CIImage {
        let d = radius * 2
        return CIFilter(name: "CIRadialGradient", parameters: [
            "inputCenter": CIVector(x: radius, y: radius),
            "inputRadius0": radius - 1,
            "inputRadius1": radius,
            "inputColor0": color,
            "inputColor1": CIColor.clear,
        ])!.outputImage!.cropped(to: CGRect(x: 0, y: 0, width: d, height: d))
    }

    // MARK: Screen

    func startScreen(_ window: SCWindow) async throws {
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let config = SCStreamConfiguration()
        let k = min(CGFloat(width) / window.frame.width, CGFloat(height) / window.frame.height)
        // Capture at the window's own pixels when they are fewer: scaling up happens once, when composing.
        let scale = min(k, CGFloat(filter.pointPixelScale))
        config.width = max(2, Int(window.frame.width * scale) / 2 * 2)
        config.height = max(2, Int(window.frame.height * scale) / 2 * 2)
        config.scalesToFit = true
        config.pixelFormat = kCVPixelFormatType_32BGRA
        config.minimumFrameInterval = CMTime(value: 1, timescale: 30)
        config.showsCursor = true
        config.queueDepth = 6
        let stream = SCStream(filter: filter, configuration: config, delegate: self)
        try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: captures)
        try await stream.startCapture()
        self.stream = stream
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sampleBuffer.isValid,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let raw = attachments.first?[.status] as? Int, SCFrameStatus(rawValue: raw) == .complete,
              let buffer = sampleBuffer.imageBuffer
        else { return }
        let image = CIImage(cvPixelBuffer: buffer)
        lock.lock(); screen = image; lock.unlock()
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        emit(["event": "warning", "message": "The window stopped being recorded (\(error.localizedDescription)); the video keeps its last picture."])
    }

    // MARK: Camera

    func startCamera(id: String?) async {
        lock.lock(); cameraId = id; lock.unlock()
        if id == "none" {
            lock.lock(); cameraShown = false; lock.unlock()
            return
        }
        if AVCaptureDevice.authorizationStatus(for: .video) == .notDetermined {
            _ = await AVCaptureDevice.requestAccess(for: .video)
        }
        guard AVCaptureDevice.authorizationStatus(for: .video) == .authorized else {
            emit(["event": "warning", "message": "Fono may not use the camera, so the video has no webcam bubble. Allow it in System Settings › Privacy & Security › Camera."])
            return
        }
        let device = id.flatMap { want in cameras().first { $0.uniqueID == want } } ?? AVCaptureDevice.default(for: .video)
        guard let device, let input = try? AVCaptureDeviceInput(device: device) else {
            emit(["event": "warning", "message": "No camera is available, so the video has no webcam bubble."])
            return
        }
        let session = AVCaptureSession()
        session.beginConfiguration()
        if session.canSetSessionPreset(.hd1280x720) { session.sessionPreset = .hd1280x720 }
        guard session.canAddInput(input) else {
            emit(["event": "warning", "message": "\(device.localizedName) is busy, so the video has no webcam bubble."])
            return
        }
        session.addInput(input)
        lock.lock(); cameraShown = true; lock.unlock()
        let output = AVCaptureVideoDataOutput()
        output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
        output.alwaysDiscardsLateVideoFrames = true
        output.setSampleBufferDelegate(self, queue: captures)
        if session.canAddOutput(output) { session.addOutput(output) }
        session.commitConfiguration()
        session.startRunning()
        self.session = session
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        guard let buffer = sampleBuffer.imageBuffer else { return }
        lock.lock(); let diameter = self.diameter; let mask = self.mask; lock.unlock()
        // Copy out of the camera's small buffer pool so holding the latest frame never stalls it.
        let image = CIImage(cvPixelBuffer: buffer)
        let e = image.extent
        let side = min(e.width, e.height)
        let square = image.cropped(to: CGRect(x: e.midX - side / 2, y: e.midY - side / 2, width: side, height: side))
        let k = diameter / side
        let fitted = square
            .transformed(by: CGAffineTransform(translationX: -square.extent.minX, y: -square.extent.minY))
            .transformed(by: CGAffineTransform(scaleX: k, y: k))
        guard let cg = context.createCGImage(fitted, from: CGRect(x: 0, y: 0, width: diameter, height: diameter)) else { return }
        let bubble = CIImage(cgImage: cg).applyingFilter("CIBlendWithMask", parameters: [
            kCIInputBackgroundImageKey: CIImage.empty(),
            kCIInputMaskImageKey: mask,
        ])
        lock.lock(); camera = bubble; lock.unlock()
    }

    // MARK: Writing

    func begin(seconds: Double?) {
        guard writer.startWriting() else { fail("Could not start the video file: \(writer.error?.localizedDescription ?? "unknown")") }
        writer.startSession(atSourceTime: .zero)
        startHost = CACurrentMediaTime()
        emit(["event": "started", "epochMs": Int64(Date().timeIntervalSince1970 * 1000)])
        let timer = DispatchSource.makeTimerSource(queue: compose)
        timer.schedule(deadline: .now(), repeating: 1.0 / fps, leeway: .milliseconds(2))
        timer.setEventHandler { [weak self] in self?.tick() }
        timer.resume()
        self.timer = timer
        if let seconds { DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { self.finish() } }
    }

    func tick() {
        guard !stopping, input.isReadyForMoreMediaData, let pool = adaptor.pixelBufferPool else { return }
        lock.lock()
        let s = screen, c = cameraShown ? camera : nil, corner = self.corner, diameter = self.diameter, ring = self.ring
        lock.unlock()
        var frame = black
        if let s {
            let e = s.extent
            let k = min(CGFloat(width) / e.width, CGFloat(height) / e.height)
            let w = e.width * k, h = e.height * k
            frame = s
                .transformed(by: CGAffineTransform(translationX: -e.minX, y: -e.minY))
                .transformed(by: CGAffineTransform(scaleX: k, y: k))
                .transformed(by: CGAffineTransform(translationX: (CGFloat(width) - w) / 2, y: (CGFloat(height) - h) / 2))
                .composited(over: black)
        }
        if let c {
            let margin: CGFloat = 36
            let x = corner.hasSuffix("l") ? margin : CGFloat(width) - diameter - margin
            let y = corner.hasPrefix("t") ? CGFloat(height) - diameter - margin : margin  // Core Image's origin is bottom left
            frame = c.transformed(by: CGAffineTransform(translationX: x, y: y))
                .composited(over: ring.transformed(by: CGAffineTransform(translationX: x - 3, y: y - 3)))
                .composited(over: frame)
        }
        var buffer: CVPixelBuffer?
        guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer) == kCVReturnSuccess, let buffer else { return }
        context.render(frame, to: buffer, bounds: CGRect(x: 0, y: 0, width: width, height: height), colorSpace: CGColorSpace(name: CGColorSpace.sRGB))
        // Times come from the clock, not a frame count, so an hour of video stays in step with the audio.
        let time = CMTime(seconds: CACurrentMediaTime() - startHost, preferredTimescale: 600)
        if adaptor.append(buffer, withPresentationTime: time) { frames += 1 }
    }

    /// A command from Fono while recording.
    func control(_ line: String) {
        let parts = line.split(separator: " ", maxSplits: 1).map(String.init)
        guard parts.count == 2 else { return }
        switch parts[0] {
        case "corner" where ["br", "bl", "tr", "tl"].contains(parts[1]):
            lock.lock(); corner = parts[1]; lock.unlock()
        case "bubble" where ["s", "m", "l"].contains(parts[1]):
            setBubble(parts[1])
        case "camera" where parts[1] == "off":
            lock.lock(); cameraShown = false; lock.unlock()
            session?.stopRunning()  // the camera light goes off too
            session = nil
            lock.lock(); camera = nil; lock.unlock()
        case "camera":
            let want: String? = parts[1] == "on" ? { lock.lock(); defer { lock.unlock() }; return cameraId == "none" ? nil : cameraId }() : parts[1]
            session?.stopRunning()
            session = nil
            lock.lock(); camera = nil; lock.unlock()
            Task { await self.startCamera(id: want) }
        default:
            break
        }
    }

    func finish() {
        compose.sync {
            if stopping { return }
            stopping = true
            timer?.cancel()
        }
        let seconds = CACurrentMediaTime() - startHost
        session?.stopRunning()
        let done = { [self] in
            input.markAsFinished()
            writer.finishWriting { [self] in
                if writer.status == .completed {
                    emit(["event": "done", "frames": frames, "seconds": seconds])
                    exit(0)
                }
                fail("The video could not be finished: \(writer.error?.localizedDescription ?? "unknown")")
            }
        }
        if let stream { stream.stopCapture { _ in done() } } else { done() }
    }
}

// MARK: - Main

_ = NSApplication.shared
NSApplication.shared.setActivationPolicy(.prohibited)
signal(SIGTERM, SIG_IGN)
signal(SIGPIPE, SIG_IGN)

var recorder: Recorder?
var terminate: DispatchSourceSignal?

Task {
    let command = CommandLine.arguments.dropFirst().first ?? ""
    if command == "list" { await list() }
    guard command == "record", let bundle = option("--bundle"), let out = option("--out") else {
        fail("usage: fono-video list | record --bundle <id> [--title t] [--camera id|none] [--corner br] [--bubble m] --out file.mp4 [--seconds n]")
    }
    let window: SCWindow?
    do {
        window = try await pickWindow(bundle: bundle, title: option("--title"))
    } catch {
        fail("Fono may not record the screen. Allow it in System Settings › Privacy & Security › Screen & System Audio Recording, then try again.")
    }
    guard let window else {
        fail("The window chosen for video is not open (\(bundle)). Open it, or choose another in Settings › Video.")
    }
    let r: Recorder
    do {
        r = try Recorder(out: URL(fileURLWithPath: out), corner: option("--corner") ?? "br", bubble: option("--bubble") ?? "m")
        recorder = r
        try await r.startScreen(window)
    } catch {
        fail("The window could not be recorded: \(error.localizedDescription)")
    }
    await r.startCamera(id: option("--camera"))
    r.begin(seconds: option("--seconds").flatMap(Double.init))

    terminate = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
    terminate?.setEventHandler { r.finish() }
    terminate?.resume()
    // Fono stops the video by closing stdin, so the video also ends if Fono itself goes away.
    if option("--seconds") == nil {
        Thread.detachNewThread {
            while let line = readLine(strippingNewline: true) {
                if line == "stop" { break }
                DispatchQueue.main.async { r.control(line) }
            }
            DispatchQueue.main.async { r.finish() }
        }
    }
}

dispatchMain()
