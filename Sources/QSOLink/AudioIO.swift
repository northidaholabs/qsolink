import AVFoundation

/// Speaker and microphone at EchoLink's 8 kHz mono. The microphone only runs while transmitting.
final class AudioIO {
    enum AudioError: Error { case noInput }

    private let playEngine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private let floatFormat = AVAudioFormat(standardFormatWithSampleRate: 8000, channels: 1)!
    private let pcmFormat = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 8000, channels: 1, interleaved: true)!
    private var lastPlay: TimeInterval = 0

    private var captureEngine: AVAudioEngine?
    private let captureQueue = DispatchQueue(label: "qsolink.capture")
    private var pending: [Int16] = []
    private var onBlock: (([Int16]) -> Void)?

    /// Peak level 0...1 of the audio being played or captured, on the main queue.
    var onLevel: ((Float) -> Void)?

    init() {
        playEngine.attach(player)
        playEngine.connect(player, to: playEngine.mainMixerNode, format: floatFormat)
    }

    // MARK: Playback

    func play(_ samples: [Int16]) {
        if !playEngine.isRunning {
            do { try playEngine.start() } catch { return }
        }
        let now = ProcessInfo.processInfo.systemUptime
        if now - lastPlay > 0.3 {
            // Start of an over: a short cushion so network jitter does not chop the audio.
            schedule([Int16](repeating: 0, count: 960))
        }
        lastPlay = now
        schedule(samples)
        if !player.isPlaying { player.play() }
        report(samples)
    }

    private func schedule(_ samples: [Int16]) {
        guard let buffer = AVAudioPCMBuffer(pcmFormat: floatFormat, frameCapacity: AVAudioFrameCount(samples.count)),
              let channel = buffer.floatChannelData?[0] else { return }
        buffer.frameLength = AVAudioFrameCount(samples.count)
        for (i, s) in samples.enumerated() { channel[i] = Float(s) / 32768 }
        player.scheduleBuffer(buffer, completionHandler: nil)
    }

    func stopPlayback() {
        player.stop()
        playEngine.stop()
    }

    private func report(_ samples: [Int16]) {
        let peak = Float(samples.reduce(0) { max($0, abs(Int($1))) }) / 32768
        DispatchQueue.main.async { self.onLevel?(peak) }
    }

    // MARK: Capture

    /// Start the microphone and deliver 640-sample blocks (one voice packet each).
    func startCapture(_ onBlock: @escaping ([Int16]) -> Void) throws {
        stopCapture()
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let inFormat = input.outputFormat(forBus: 0)
        guard inFormat.sampleRate > 0, inFormat.channelCount > 0,
              let converter = AVAudioConverter(from: inFormat, to: pcmFormat) else { throw AudioError.noInput }
        captureQueue.sync {
            self.pending.removeAll()
            self.onBlock = onBlock
        }
        let outFormat = pcmFormat
        input.installTap(onBus: 0, bufferSize: 2048, format: inFormat) { [weak self] buffer, _ in
            let capacity = AVAudioFrameCount(Double(buffer.frameLength) * 8000 / inFormat.sampleRate) + 64
            guard let self, let out = AVAudioPCMBuffer(pcmFormat: outFormat, frameCapacity: capacity) else { return }
            var fed = false
            var error: NSError?
            converter.convert(to: out, error: &error) { _, status in
                if fed {
                    status.pointee = .noDataNow
                    return nil
                }
                fed = true
                status.pointee = .haveData
                return buffer
            }
            guard error == nil, let channel = out.int16ChannelData?[0], out.frameLength > 0 else { return }
            let samples = Array(UnsafeBufferPointer(start: channel, count: Int(out.frameLength)))
            self.report(samples)
            self.captureQueue.async {
                self.pending += samples
                while self.pending.count >= 640 {
                    let block = Array(self.pending.prefix(640))
                    self.pending.removeFirst(640)
                    self.onBlock?(block)
                }
            }
        }
        try engine.start()
        captureEngine = engine
    }

    /// Stop the microphone and send whatever is left, padded with silence.
    func stopCapture() {
        guard let engine = captureEngine else { return }
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        captureEngine = nil
        captureQueue.sync {
            if !self.pending.isEmpty {
                var block = self.pending
                block += [Int16](repeating: 0, count: 640 - block.count)
                self.onBlock?(block)
            }
            self.pending.removeAll()
            self.onBlock = nil
        }
    }
}
