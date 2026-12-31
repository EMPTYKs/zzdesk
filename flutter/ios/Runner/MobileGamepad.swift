import UIKit
import Flutter
import GameController
import CoreHaptics

/// Foreground-only local physical controller input. No wireless discovery or raw HID.
/// The Flutter lease is renewed only by an opted-in current remote page.
/// Controller feedback never targets UIImpactFeedbackGenerator or device-wide haptics.
final class MobileGamepad {
    static let shared = MobileGamepad()
    private static let count = 4
    private static let snapshotSize = 49
    private static let lease: TimeInterval = 0.5

    private final class Slot {
        let controller: GCController
        let assignedAt = ProcessInfo.processInfo.systemUptime
        var lastRumble = -Double.infinity
        var feedbackGeneration: UInt64 = 0
        var engines: [GCHapticsLocality: CHHapticEngine] = [:]
        var players: [GCHapticsLocality: CHHapticPatternPlayer] = [:]

        init(_ controller: GCController) {
            self.controller = controller
        }

        func stopPlayers() {
            feedbackGeneration &+= 1
            for player in players.values {
                try? player.stop(atTime: CHHapticTimeImmediate)
            }
            players.removeAll()
        }

        func stop() {
            stopPlayers()
            for engine in engines.values {
                engine.stop(completionHandler: nil)
            }
            engines.removeAll()
        }
    }

    private weak var window: UIWindow?
    private var channel: FlutterMethodChannel?
    private var slots = [Slot?](repeating: nil, count: MobileGamepad.count)
    private var sceneActive = false
    private var active = false
    private var deadline: TimeInterval = 0
    private var watchdog: Timer?
    private var disconnectObserver: NSObjectProtocol?

    private init() {
        disconnectObserver = NotificationCenter.default.addObserver(
            forName: .GCControllerDidDisconnect, object: nil, queue: .main
        ) { [weak self] notification in
            guard let self = self, let controller = notification.object as? GCController else { return }
            if let index = self.slots.firstIndex(where: { $0?.controller === controller }) {
                self.removeSlot(index)
            }
        }
    }

    func attach(to window: UIWindow, messenger: FlutterBinaryMessenger) {
        stop()
        channel?.setMethodCallHandler(nil)
        self.window = window
        sceneActive = window.windowScene?.activationState == .foregroundActive
        let bridge = FlutterMethodChannel(name: "zzdesk/gamepad", binaryMessenger: messenger)
        bridge.setMethodCallHandler { [weak self] call, result in
            guard let self = self else {
                result(FlutterMethodNotImplemented)
                return
            }
            switch call.method {
            case "poll":
                result(FlutterStandardTypedData(bytes: self.poll()))
            case "stop":
                self.stop()
                result(nil)
            case "rumble":
                guard let args = call.arguments as? [String: Any],
                      let slot = args["slot"] as? Int,
                      let low = args["low"] as? Int,
                      let high = args["high"] as? Int,
                      let duration = args["durationMs"] as? Int else {
                    result(false)
                    return
                }
                result(self.rumble(slot: slot, low: low, high: high, durationMs: duration))
            default:
                result(FlutterMethodNotImplemented)
            }
        }
        channel = bridge
    }

    func setSceneActive(_ value: Bool) {
        sceneActive = value
        if !value { stop() }
    }

    func detach() {
        setSceneActive(false)
        channel?.setMethodCallHandler(nil)
        channel = nil
        window = nil
    }

    private var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    private var foreground: Bool {
        sceneActive && window?.isKeyWindow == true &&
            window?.windowScene?.activationState == .foregroundActive
    }

    private var usable: Bool { active && foreground && now < deadline }

    func stop() {
        active = false
        deadline = 0
        watchdog?.invalidate()
        watchdog = nil
        for i in slots.indices { removeSlot(i) }
    }

    private func removeSlot(_ index: Int) {
        slots[index]?.stop()
        slots[index] = nil
    }

    private func poll() -> Data {
        guard foreground else {
            stop()
            return Data(repeating: 0, count: Self.snapshotSize)
        }
        if !active || now >= deadline {
            stop()
            active = true
            let timer = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in
                guard let self = self else { return }
                if !self.usable { self.stop() }
            }
            RunLoop.main.add(timer, forMode: .common)
            watchdog = timer
        }
        deadline = now + Self.lease
        reconcileControllers()
        return makeSnapshot()
    }

    private func reconcileControllers() {
        // Apple supplies normalized positional face buttons for supported controller profiles.
        // Snapshot objects are detached synthetic objects; never allocate slots for them.
        let connected = GCController.controllers().filter {
            !$0.isSnapshot && $0.extendedGamepad != nil
        }
        for i in slots.indices {
            if let old = slots[i], !connected.contains(where: { $0 === old.controller }) {
                removeSlot(i)
            }
        }
        for controller in connected {
            if slots.contains(where: { $0?.controller === controller }) { continue }
            guard let index = slots.firstIndex(where: { $0 == nil }) else { break }
            slots[index] = Slot(controller)
        }
    }

    private static func stick(_ value: Float) -> Int16 {
        guard value.isFinite else { return 0 }
        let unit = max(-1, min(1, value))
        return Int16((unit * (unit < 0 ? 32768 : 32767)).rounded())
    }

    private static func trigger(_ value: Float) -> UInt8 {
        guard value.isFinite else { return 0 }
        return UInt8((max(0, min(1, value)) * 255).rounded())
    }

    private static func append16(_ value: UInt16, to bytes: inout [UInt8]) {
        bytes.append(UInt8(truncatingIfNeeded: value))
        bytes.append(UInt8(truncatingIfNeeded: value >> 8))
    }

    private func makeSnapshot() -> Data {
        var bytes = [UInt8](repeating: 0, count: 1)
        var mask: UInt8 = 0
        for (index, slot) in slots.enumerated() {
            // capture() obtains an immutable snapshot of the physical profile; it is
            // never registered as a new connected game controller.
            guard let pad = slot?.controller.capture().extendedGamepad else {
                bytes.append(contentsOf: repeatElement(UInt8(0), count: 12))
                continue
            }
            mask |= UInt8(1 << index)
            var bits: UInt16 = 0
            if pad.dpad.up.isPressed { bits |= 0x0001 }
            if pad.dpad.down.isPressed { bits |= 0x0002 }
            if pad.dpad.left.isPressed { bits |= 0x0004 }
            if pad.dpad.right.isPressed { bits |= 0x0008 }
            if pad.buttonMenu.isPressed { bits |= 0x0010 }
            if pad.buttonOptions?.isPressed == true { bits |= 0x0020 }
            if pad.leftThumbstickButton?.isPressed == true { bits |= 0x0040 }
            if pad.rightThumbstickButton?.isPressed == true { bits |= 0x0080 }
            if pad.leftShoulder.isPressed { bits |= 0x0100 }
            if pad.rightShoulder.isPressed { bits |= 0x0200 }
            if pad.buttonA.isPressed { bits |= 0x1000 } // south
            if pad.buttonB.isPressed { bits |= 0x2000 } // east
            if pad.buttonX.isPressed { bits |= 0x4000 } // west
            if pad.buttonY.isPressed { bits |= 0x8000 } // north
            Self.append16(bits, to: &bytes)
            bytes.append(Self.trigger(pad.leftTrigger.value))
            bytes.append(Self.trigger(pad.rightTrigger.value))
            for axis in [pad.leftThumbstick.xAxis.value, pad.leftThumbstick.yAxis.value,
                         pad.rightThumbstick.xAxis.value, pad.rightThumbstick.yAxis.value] {
                // GameController uses +Y up, matching XInput thumbsticks.
                Self.append16(UInt16(bitPattern: Self.stick(axis)), to: &bytes)
            }
        }
        bytes[0] = mask
        return Data(bytes)
    }

    private func rumble(slot index: Int, low: Int, high: Int, durationMs: Int) -> Bool {
        guard usable, slots.indices.contains(index), (0...65535).contains(low),
              (0...65535).contains(high), (0...500).contains(durationMs),
              let slot = slots[index] else { return false }
        guard GCController.controllers().contains(where: { $0 === slot.controller }) else {
            removeSlot(index)
            return false
        }
        if durationMs == 0 || (low == 0 && high == 0) {
            slot.stopPlayers()
            return slot.controller.haptics != nil
        }
        // Fail closed on a recently reassigned slot or a feedback storm.
        guard now - slot.assignedAt >= Self.lease, now - slot.lastRumble >= 0.02,
              let haptics = slot.controller.haptics else { return false }
        slot.lastRumble = now
        slot.stopPlayers()
        let supported = haptics.supportedLocalities
        let intensity: (low: Float, high: Float) = (Float(low) / 65535, Float(high) / 65535)
        var effects: [(GCHapticsLocality, Float)] = []
        // Locality is position, not named motor frequency. Use a single
        // device-supported actuator with the stronger amplitude when necessary.
        if supported.contains(.leftHandle) && supported.contains(.rightHandle) {
            effects = [(.leftHandle, intensity.low), (.rightHandle, intensity.high)]
        } else if supported.contains(.default) {
            effects = [(.default, max(intensity.low, intensity.high))]
        } else if supported.contains(.leftHandle) {
            effects = [(.leftHandle, max(intensity.low, intensity.high))]
        } else if supported.contains(.rightHandle) {
            effects = [(.rightHandle, max(intensity.low, intensity.high))]
        } else {
            return false
        }
        // Starting Core Haptics synchronously on Flutter's platform thread
        // can stall the next controller poll. Start asynchronously and validate
        // the current slot + generation + foreground lease again before playback.
        let generation = slot.feedbackGeneration
        let expiry = now + Double(durationMs) / 1000
        var scheduled = false
        for (locality, amount) in effects where amount > 0 {
            let engine: CHHapticEngine
            if let existing = slot.engines[locality] {
                engine = existing
            } else {
                guard let created = haptics.createEngine(withLocality: locality) else { continue }
                engine = created
                slot.engines[locality] = engine
            }
            scheduled = true
            engine.start(completionHandler: { [weak self, weak slot] error in
                DispatchQueue.main.async {
                    guard let self = self, let slot = slot,
                          self.slots[index] === slot, slot.engines[locality] === engine else {
                        engine.stop(completionHandler: nil)
                        return
                    }
                    guard slot.feedbackGeneration == generation else { return }
                    if error != nil {
                        slot.engines.removeValue(forKey: locality)?.stop(completionHandler: nil)
                        return
                    }
                    let remaining = expiry - self.now
                    guard self.usable, remaining > 0 else { return }
                    do {
                        let event = CHHapticEvent(
                            eventType: .hapticContinuous,
                            parameters: [CHHapticEventParameter(parameterID: .hapticIntensity, value: amount)],
                            relativeTime: 0,
                            duration: remaining
                        )
                        let pattern = try CHHapticPattern(events: [event], parameters: [])
                        let player = try engine.makePlayer(with: pattern)
                        try player.start(atTime: CHHapticTimeImmediate)
                        slot.players[locality] = player
                    } catch {
                        slot.engines.removeValue(forKey: locality)?.stop(completionHandler: nil)
                    }
                }
            })
        }
        return scheduled
    }
}
