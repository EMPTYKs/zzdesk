import Cocoa
import AVFoundation
import GameController
import CoreHaptics
import FlutterMacOS
import desktop_multi_window
// import bitsdojo_window_macos

import desktop_drop
import device_info_plus
import flutter_custom_cursor
import package_info_plus
import path_provider_foundation
import screen_retriever
import sqflite
// import tray_manager
import uni_links_desktop
import url_launcher_macos
import wakelock_plus
import window_manager
import window_size
import texture_rgba_renderer

// Global state for relative mouse mode
// All properties and methods must be accessed on the main thread since they
// interact with NSEvent monitors, CoreGraphics APIs, and Flutter channels.
// Note: We avoid @MainActor to maintain macOS 10.14 compatibility.
class RelativeMouseState {
    static let shared = RelativeMouseState()

    var enabled = false
    var eventMonitor: Any?
    var deltaChannel: FlutterMethodChannel?
    var accumulatedDeltaX: CGFloat = 0
    var accumulatedDeltaY: CGFloat = 0

    private init() {}
}

// Native foreground-only gamepad bridge shared across the Flutter desktop windows.
// The wire here is strictly local (49 bytes); the Rust session adds its own authenticated
// input framing and enforces the remote session/permission checks. No USB passthrough.
@available(macOS 10.15, *)
private final class MacGamepadBridge {
    static let shared = MacGamepadBridge()
    private static let count = 4
    private static let leaseSeconds: TimeInterval = 0.5
    private static let rumbleInterval: TimeInterval = 0.04
    private weak var owner: NSWindow?
    private var slots: [GCController?] = Array(repeating: nil, count: MacGamepadBridge.count)
    private var reuseAfter = [TimeInterval](repeating: 0, count: MacGamepadBridge.count)
    private var feedbackAfter = [TimeInterval](repeating: 0, count: MacGamepadBridge.count)
    private var lastFeedback = [TimeInterval](repeating: -1, count: MacGamepadBridge.count)
    private var lastPoll: TimeInterval = 0
    private var leaseTimer: Timer?
    private var observers: [NSObjectProtocol] = []
    // The concrete type is only used on >=11, when controller haptics are available.
    private var haptics: [Int: Any] = [:]
    private var ownerGeneration: UInt64 = 0

    private init() {
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: NSApplication.didResignActiveNotification, object: nil, queue: .main) { [weak self] _ in
            self?.releaseOwner()
        })
        observers.append(center.addObserver(forName: NSWindow.didResignKeyNotification, object: nil, queue: .main) { [weak self] notification in
            guard let self = self, let window = notification.object as? NSWindow, self.owner === window else { return }
            self.releaseOwner()
        })
        observers.append(center.addObserver(forName: NSWindow.willCloseNotification, object: nil, queue: .main) { [weak self] notification in
            guard let self = self, let window = notification.object as? NSWindow, self.owner === window else { return }
            self.releaseOwner()
        })
    }

    deinit {
        leaseTimer?.invalidate()
        for observer in observers {
            NotificationCenter.default.removeObserver(observer)
        }
    }

    private var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    static func emptyReport() -> FlutterStandardTypedData {
        FlutterStandardTypedData(bytes: Data(repeating: 0, count: 49))
    }

    private func isForeground(_ window: NSWindow?) -> Bool {
        guard let window = window else { return false }
        return NSApplication.shared.isActive && window.isKeyWindow && window.isVisible && !window.isMiniaturized
    }

    private func ownsLease(_ window: NSWindow?) -> Bool {
        owner != nil && owner === window && isForeground(window) && now - lastPoll < Self.leaseSeconds
    }

    private func releaseOwner() {
        assert(Thread.isMainThread)
        owner = nil
        ownerGeneration &+= 1
        lastPoll = 0
        leaseTimer?.invalidate()
        leaseTimer = nil
        // Keep only controller identities, not input snapshots. This preserves slot
        // identity after temporary focus loss; no reads happen while the lease is gone.
        // Any actual device detachment is reconciled on the next active poll.
        for slot in 0..<Self.count {
            stopFeedback(slot)
            feedbackAfter[slot] = now + Self.leaseSeconds
            lastFeedback[slot] = -1
        }
    }

    func stop(window: NSWindow?) {
        assert(Thread.isMainThread)
        // A stale isolate from a closed/lost-focus window cannot revoke a newer lease.
        guard owner != nil, owner === window else { return }
        releaseOwner()
    }

    private func renewLease(window: NSWindow) {
        if owner !== window || !ownsLease(window) {
            releaseOwner()
            owner = window
        }
        lastPoll = now
        if leaseTimer == nil {
            let timer = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in
                guard let self = self else { return }
                if !self.ownsLease(self.owner) {
                    self.releaseOwner()
                }
            }
            leaseTimer = timer
            RunLoop.main.add(timer, forMode: .common)
        }
    }

    private func detach(_ slot: Int, at time: TimeInterval) {
        slots[slot] = nil
        reuseAfter[slot] = time + Self.leaseSeconds
        feedbackAfter[slot] = reuseAfter[slot]
        lastFeedback[slot] = -1
        stopFeedback(slot)
    }

    private func reconcile(_ controllers: [GCController], at time: TimeInterval) {
        for slot in 0..<Self.count {
            if let controller = slots[slot], !controllers.contains(where: { $0 === controller }) {
                // Let the remote receive a detached slot before admitting another
                // physical controller into it; short quarantine also rejects old rumble.
                detach(slot, at: time)
            }
        }
        for controller in controllers {
            guard !slots.contains(where: { $0 === controller }) else { continue }
            guard let slot = slots.indices.first(where: { slots[$0] == nil && time >= reuseAfter[$0] }) else { break }
            slots[slot] = controller
            feedbackAfter[slot] = time + Self.leaseSeconds
        }
    }

    // Explicitly clamp any malformed system input. Preserve both signed extrema.
    private static func axis(_ value: Float) -> Int16 {
        guard value.isFinite else { return 0 }
        let x = max(-1, min(1, value))
        let scale: Float = x < 0 ? 32768 : 32767
        return Int16((x * scale).rounded())
    }

    private static func trigger(_ value: Float) -> UInt8 {
        guard value.isFinite else { return 0 }
        return UInt8((max(0, min(1, value)) * 255).rounded())
    }

    private static func writeWord(_ value: UInt16, _ bytes: inout [UInt8], _ offset: Int) {
        bytes[offset] = UInt8(truncatingIfNeeded: value)
        bytes[offset + 1] = UInt8(truncatingIfNeeded: value >> 8)
    }

    private static func buttons(_ pad: GCExtendedGamepad) -> UInt16 {
        // GameController maps position (not printed label); Windows standard XInput
        // accepts A=south, B=east, X=west, Y=north. Never forward Guide/reserved bits.
        var b: UInt16 = 0
        if pad.dpad.up.isPressed { b |= 0x0001 }
        if pad.dpad.down.isPressed { b |= 0x0002 }
        if pad.dpad.left.isPressed { b |= 0x0004 }
        if pad.dpad.right.isPressed { b |= 0x0008 }
        if pad.buttonMenu.isPressed { b |= 0x0010 }
        if pad.buttonOptions?.isPressed == true { b |= 0x0020 }
        if pad.leftThumbstickButton?.isPressed == true { b |= 0x0040 }
        if pad.rightThumbstickButton?.isPressed == true { b |= 0x0080 }
        if pad.leftShoulder.isPressed { b |= 0x0100 }
        if pad.rightShoulder.isPressed { b |= 0x0200 }
        if pad.buttonA.isPressed { b |= 0x1000 }
        if pad.buttonB.isPressed { b |= 0x2000 }
        if pad.buttonX.isPressed { b |= 0x4000 }
        if pad.buttonY.isPressed { b |= 0x8000 }
        return b
    }

    func poll(window: NSWindow?) -> FlutterStandardTypedData {
        assert(Thread.isMainThread)
        guard let window = window, isForeground(window) else {
            stop(window: window)
            return Self.emptyReport()
        }
        renewLease(window: window)
        let controllers = GCController.controllers().filter { !$0.isSnapshot && $0.extendedGamepad != nil }
        reconcile(controllers, at: now)
        var bytes = [UInt8](repeating: 0, count: 49)
        for slot in 0..<Self.count {
            guard let controller = slots[slot],
                  let pad = controller.capture().extendedGamepad else { continue }
            bytes[0] |= UInt8(1 << slot)
            let base = 1 + slot * 12
            Self.writeWord(Self.buttons(pad), &bytes, base)
            bytes[base + 2] = Self.trigger(pad.leftTrigger.value)
            bytes[base + 3] = Self.trigger(pad.rightTrigger.value)
            // Both Apple's extended profile and XInput use positive Y for up.
            let axes = [pad.leftThumbstick.xAxis.value, pad.leftThumbstick.yAxis.value,
                        pad.rightThumbstick.xAxis.value, pad.rightThumbstick.yAxis.value]
            for i in 0..<4 {
                Self.writeWord(UInt16(bitPattern: Self.axis(axes[i])), &bytes, base + 4 + i * 2)
            }
        }
        return FlutterStandardTypedData(bytes: Data(bytes))
    }

    private func stopFeedback(_ slot: Int) {
        if #available(macOS 11.0, *), let motors = haptics.removeValue(forKey: slot) as? MacControllerHaptics {
            motors.stop()
        }
    }

    func rumble(window: NSWindow?, arguments: Any?) -> Bool {
        assert(Thread.isMainThread)
        guard #available(macOS 11.0, *), ownsLease(window),
              let args = arguments as? [String: Any],
              let slot = args["slot"] as? Int, slots.indices.contains(slot),
              let low = args["low"] as? Int, (0...65535).contains(low),
              let high = args["high"] as? Int, (0...65535).contains(high),
              let duration = args["durationMs"] as? Int, (0...500).contains(duration),
              let controller = slots[slot] else { return false }

        let time = now
        if !GCController.controllers().contains(where: { $0 === controller }) {
            detach(slot, at: time)
            return false
        }
        if duration == 0 || (low == 0 && high == 0) {
            // A release/zero report must never be delayed by the rate limiter.
            stopFeedback(slot)
            return true
        }
        guard time >= feedbackAfter[slot], time - lastFeedback[slot] >= Self.rumbleInterval,
              let device = controller.haptics else { return false }
        lastFeedback[slot] = time

        let motors: MacControllerHaptics
        if let existing = haptics[slot] as? MacControllerHaptics {
            motors = existing
        } else {
            guard let created = MacControllerHaptics(device: device) else { return false }
            motors = created
            haptics[slot] = created
        }

        let generation = ownerGeneration
        let expiry = time + TimeInterval(duration) / 1000
        // Starting engines is asynchronous. Recheck after startup, not just when
        // queued, so a backgrounded window or replaced controller cannot vibrate.
        return motors.play(low: Float(low) / 65535, high: Float(high) / 65535, expiresAt: expiry) {
            [weak self, weak window, weak controller] in
            guard let self = self, let controller = controller else { return false }
            return self.ownerGeneration == generation && self.ownsLease(window)
                && self.slots[slot] === controller
                && GCController.controllers().contains(where: { $0 === controller })
        }
    }
}

// One bounded-duration haptic motor. All access is on the main thread; Core Haptics'
// asynchronous completion is delivered back to the main thread before touching state.
@available(macOS 11.0, *)
private final class MacHapticMotor {
    private struct Request {
        let intensity: Float
        let sharpness: Float
        let expiresAt: TimeInterval
        let authorized: () -> Bool
    }

    private let engine: CHHapticEngine
    private var player: CHHapticPatternPlayer?
    private var pending: Request?
    private var starting = false
    private var running = false
    private var disposed = false

    init(engine: CHHapticEngine) {
        self.engine = engine
        engine.stoppedHandler = { [weak self] _ in
            DispatchQueue.main.async {
                guard let self = self, !self.disposed else { return }
                self.running = false
                self.player = nil
            }
        }
        engine.resetHandler = { [weak self] in
            DispatchQueue.main.async {
                guard let self = self, !self.disposed else { return }
                // Fail closed; a fresh authorized request can start the engine again.
                self.running = false
                self.pending = nil
                self.player = nil
            }
        }
    }

    func play(intensity: Float, sharpness: Float, expiresAt: TimeInterval, authorized: @escaping () -> Bool) -> Bool {
        guard !disposed else { return false }
        if intensity == 0 {
            pending = nil
            stopPlayer()
            return true
        }
        // Latest value only, never accumulate asynchronous playback work.
        pending = Request(intensity: intensity, sharpness: sharpness, expiresAt: expiresAt, authorized: authorized)
        if running {
            return drain()
        }
        if starting { return true }
        starting = true
        let startingEngine = engine
        engine.start(completionHandler: { [weak self] error in
            DispatchQueue.main.async {
                guard let self = self, !self.disposed else {
                    // Startup may finish after the owning lease was revoked.
                    startingEngine.stop(completionHandler: nil)
                    return
                }
                self.starting = false
                guard error == nil else {
                    self.pending = nil
                    return
                }
                self.running = true
                _ = self.drain()
            }
        })
        return true // Accepted pending startup, not a promise of physical vibration.
    }

    private func drain() -> Bool {
        guard let request = pending else { return true }
        pending = nil
        let remaining = request.expiresAt - ProcessInfo.processInfo.systemUptime
        guard remaining > 0, request.authorized() else {
            stopPlayer()
            return false
        }
        stopPlayer()
        do {
            let event = CHHapticEvent(eventType: .hapticContinuous, parameters: [
                CHHapticEventParameter(parameterID: .hapticIntensity, value: request.intensity),
                CHHapticEventParameter(parameterID: .hapticSharpness, value: request.sharpness)
            ], relativeTime: 0, duration: min(remaining, 0.5))
            let pattern = try CHHapticPattern(events: [event], parameters: [])
            let next = try engine.makePlayer(with: pattern)
            guard request.authorized(), request.expiresAt > ProcessInfo.processInfo.systemUptime else { return false }
            try next.start(atTime: CHHapticTimeImmediate)
            player = next
            return true
        } catch {
            running = false
            return false
        }
    }

    private func stopPlayer() {
        if let player = player {
            try? player.stop(atTime: CHHapticTimeImmediate)
        }
        player = nil
    }

    func stop() {
        disposed = true
        pending = nil
        stopPlayer()
        engine.stop(completionHandler: nil)
    }
}

@available(macOS 11.0, *)
private final class MacControllerHaptics {
    private var left: MacHapticMotor?
    private var right: MacHapticMotor?
    private var combined: MacHapticMotor?

    init?(device: GCDeviceHaptics) {
        let supported = device.supportedLocalities
        if supported.contains(.leftHandle), supported.contains(.rightHandle),
           let l = device.createEngine(withLocality: .leftHandle),
           let r = device.createEngine(withLocality: .rightHandle) {
            left = MacHapticMotor(engine: l)
            right = MacHapticMotor(engine: r)
        } else if supported.contains(.default), let engine = device.createEngine(withLocality: .default) {
            combined = MacHapticMotor(engine: engine)
        } else if supported.contains(.handles), let engine = device.createEngine(withLocality: .handles) {
            combined = MacHapticMotor(engine: engine)
        } else {
            return nil
        }
    }

    func play(low: Float, high: Float, expiresAt: TimeInterval, authorized: @escaping () -> Bool) -> Bool {
        if let combined = combined {
            // Single/default motor is best-effort; never drive Mac system haptics.
            let peak = max(low, high)
            let sharpness = peak > 0 ? high / (low + high) : 0
            return combined.play(intensity: peak, sharpness: sharpness, expiresAt: expiresAt, authorized: authorized)
        }
        let l = left?.play(intensity: low, sharpness: 0, expiresAt: expiresAt, authorized: authorized) ?? false
        let r = right?.play(intensity: high, sharpness: 1, expiresAt: expiresAt, authorized: authorized) ?? false
        return l && r
    }

    func stop() {
        left?.stop()
        right?.stop()
        combined?.stop()
    }
}

// Separate channel: does not intercept any existing host method (relative mouse,
// window/privacy settings, audio/camera permissions, etc.).
func registerMacGamepadChannel(registrar: FlutterPluginRegistrar) {
    let channel = FlutterMethodChannel(name: "zzdesk/gamepad", binaryMessenger: registrar.messenger)
    channel.setMethodCallHandler { call, result in
        // Like the existing desktop host channel, Flutter invokes the handlers on
        // the platform main thread. Fail closed if that contract is not met.
        guard Thread.isMainThread else {
            result(FlutterError(code: "GAMEPAD_THREAD", message: "Main thread required", details: nil))
            return
        }
        guard #available(macOS 10.15, *) else {
            switch call.method {
            case "poll":
                result(FlutterStandardTypedData(bytes: Data(repeating: 0, count: 49)))
            case "stop": result(true)
            case "rumble": result(false)
            default: result(FlutterMethodNotImplemented)
            }
            return
        }
        let window = registrar.view?.window
        let bridge = MacGamepadBridge.shared
        switch call.method {
        case "poll": result(bridge.poll(window: window))
        case "stop":
            bridge.stop(window: window)
            result(true)
        case "rumble":
            result(bridge.rumble(window: window, arguments: call.arguments))
        default: result(FlutterMethodNotImplemented)
        }
    }
}

class MainFlutterWindow: NSWindow {
    private static let fullscreenWorkAreaSizes = NSMapTable<NSWindow, NSValue>(
        keyOptions: [.weakMemory, .objectPointerPersonality],
        valueOptions: .strongMemory
    )
    private static let fullscreenObserver = NotificationCenter.default.addObserver(
        forName: NSWindow.willEnterFullScreenNotification,
        object: nil,
        queue: .main
    ) { notification in
        guard let window = notification.object as? NSWindow,
              let screen = window.screen else {
            return
        }
        fullscreenWorkAreaSizes.setObject(
            NSValue(size: screen.visibleFrame.size),
            forKey: window
        )
    }

    override func awakeFromNib() {
        zzdesk_core_main();
        _ = MainFlutterWindow.fullscreenObserver
        let flutterViewController = FlutterViewController.init()
        let windowFrame = self.frame
        self.contentViewController = flutterViewController
        self.setFrame(windowFrame, display: true)
        // register self method handler
        let registrar = flutterViewController.registrar(forPlugin: "ZZDeskPlugin")
        setMethodHandler(registrar: registrar)

        RegisterGeneratedPlugins(registry: flutterViewController)

        FlutterMultiWindowPlugin.setOnWindowCreatedCallback { controller in
            // Register the plugin which you want access from other isolate.
            // DesktopLifecyclePlugin.register(with: controller.registrar(forPlugin: "DesktopLifecyclePlugin"))
            // Note: copy below from above RegisterGeneratedPlugins
            self.setMethodHandler(registrar: controller.registrar(forPlugin: "ZZDeskPlugin"))
            DesktopDropPlugin.register(with: controller.registrar(forPlugin: "DesktopDropPlugin"))
            DeviceInfoPlusMacosPlugin.register(with: controller.registrar(forPlugin: "DeviceInfoPlusMacosPlugin"))
            FlutterCustomCursorPlugin.register(with: controller.registrar(forPlugin: "FlutterCustomCursorPlugin"))
            FPPPackageInfoPlusPlugin.register(with: controller.registrar(forPlugin: "FPPPackageInfoPlusPlugin"))
            PathProviderPlugin.register(with: controller.registrar(forPlugin: "PathProviderPlugin"))
            SqflitePlugin.register(with: controller.registrar(forPlugin: "SqflitePlugin"))
            // TrayManagerPlugin.register(with: controller.registrar(forPlugin: "TrayManagerPlugin"))
            UniLinksDesktopPlugin.register(with: controller.registrar(forPlugin: "UniLinksDesktopPlugin"))
            UrlLauncherPlugin.register(with: controller.registrar(forPlugin: "UrlLauncherPlugin"))
            WakelockPlusMacosPlugin.register(with: controller.registrar(forPlugin: "WakelockPlusMacosPlugin"))
            WindowSizePlugin.register(with: controller.registrar(forPlugin: "WindowSizePlugin"))
            TextureRgbaRendererPlugin.register(with: controller.registrar(forPlugin: "TextureRgbaRendererPlugin"))
        }

        super.awakeFromNib()
    }

    override public func order(_ place: NSWindow.OrderingMode, relativeTo otherWin: Int) {
        super.order(place, relativeTo: otherWin)
        hiddenWindowAtLaunch()
    }

    /// Override window theme.
    public func setWindowInterfaceMode(window: NSWindow, themeName: String) {
        window.appearance = NSAppearance(named: themeName == "light" ? .aqua : .darkAqua)
    }

    private func enableNativeRelativeMouseMode(channel: FlutterMethodChannel) -> Bool {
        assert(Thread.isMainThread, "enableNativeRelativeMouseMode must be called on the main thread")
        let state = RelativeMouseState.shared
        if state.enabled {
            // Already enabled: update the channel so this caller receives deltas.
            state.deltaChannel = channel
            return true
        }

        // Dissociate mouse from cursor position - this locks the cursor in place
        // Do this FIRST before setting any state
        let result = CGAssociateMouseAndMouseCursorPosition(0)
        if result != CGError.success {
            NSLog("[ZZDesk] Failed to dissociate mouse from cursor position: %d", result.rawValue)
            return false
        }

        // Only set state after CG call succeeds
        state.deltaChannel = channel
        state.accumulatedDeltaX = 0
        state.accumulatedDeltaY = 0

        // Add local event monitor to capture mouse delta.
        // Note: Local event monitors are always called on the main thread,
        // so accessing main-thread-only state is safe here.
        state.eventMonitor = NSEvent.addLocalMonitorForEvents(matching: [.mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged]) { [weak state] event in
            guard let state = state else { return event }
            // Guard against race: mode may be disabled between weak capture and this check.
            guard state.enabled else { return event }
            let deltaX = event.deltaX
            let deltaY = event.deltaY

            if deltaX != 0 || deltaY != 0 {
                // Accumulate delta (main thread only - NSEvent local monitors always run on main thread)
                state.accumulatedDeltaX += deltaX
                state.accumulatedDeltaY += deltaY

                // Only send if we have integer movement
                let intX = Int(state.accumulatedDeltaX)
                let intY = Int(state.accumulatedDeltaY)

                if intX != 0 || intY != 0 {
                    state.accumulatedDeltaX -= CGFloat(intX)
                    state.accumulatedDeltaY -= CGFloat(intY)

                    // Send delta to Flutter (already on main thread)
                    state.deltaChannel?.invokeMethod("onMouseDelta", arguments: ["dx": intX, "dy": intY])
                }
            }

            return event
        }

        // Check if monitor was created successfully
        if state.eventMonitor == nil {
            NSLog("[ZZDesk] Failed to create event monitor for relative mouse mode")
            // Re-associate mouse since we failed
            CGAssociateMouseAndMouseCursorPosition(1)
            state.deltaChannel = nil
            return false
        }

        // Set enabled LAST after everything succeeds
        state.enabled = true
        return true
    }

    private func disableNativeRelativeMouseMode() {
        assert(Thread.isMainThread, "disableNativeRelativeMouseMode must be called on the main thread")
        let state = RelativeMouseState.shared
        if !state.enabled { return }

        state.enabled = false

        // Remove event monitor
        if let monitor = state.eventMonitor {
            NSEvent.removeMonitor(monitor)
            state.eventMonitor = nil
        }

        state.deltaChannel = nil
        state.accumulatedDeltaX = 0
        state.accumulatedDeltaY = 0

        // Re-associate mouse with cursor position (non-blocking with async retry)
        let result = CGAssociateMouseAndMouseCursorPosition(1)
        if result != CGError.success {
            NSLog("[ZZDesk] Failed to re-associate mouse with cursor position: %d, scheduling retry...", result.rawValue)
            // Non-blocking retry after 50ms
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
                let retryResult = CGAssociateMouseAndMouseCursorPosition(1)
                if retryResult != CGError.success {
                    NSLog("[ZZDesk] Retry failed to re-associate mouse: %d. Cursor may remain locked.", retryResult.rawValue)
                }
            }
        }
    }

    public func setMethodHandler(registrar: FlutterPluginRegistrar) {
        registerMacGamepadChannel(registrar: registrar)
        let channel = FlutterMethodChannel(name: "org.zzdesk.zzdesk/host", binaryMessenger: registrar.messenger)
        channel.setMethodCallHandler({
            (call, result) -> Void in
                switch call.method {
                case "setWindowTheme":
                    let arg = call.arguments as! [String: Any]
                    let themeName = arg["themeName"] as? String
                    guard let window = registrar.view?.window else {
                        result(nil)
                        return
                    }
                    self.setWindowInterfaceMode(window: window,themeName: themeName ?? "light")
                    result(nil)
                    break;
                case "terminate":
                    NSApplication.shared.terminate(self)
                    result(nil)
                case "canRecordAudio":
                    switch AVCaptureDevice.authorizationStatus(for: .audio) {
                    case .authorized:
                        result(1)
                        break
                    case .notDetermined:
                        result(0)
                        break
                    default:
                        result(-1)
                        break
                    }
                case "requestRecordAudio":
                    AVCaptureDevice.requestAccess(for: .audio, completionHandler: { granted in
                        DispatchQueue.main.async {
                            result(granted)
                        }
                    })
                    break
                case "bumpMouse":
                    var dx = 0
                    var dy = 0

                    if let argMap = call.arguments as? [String: Any] {
                        dx = (argMap["dx"] as? Int) ?? 0
                        dy = (argMap["dy"] as? Int) ?? 0
                    }
                    else if let argList = call.arguments as? [Any] {
                        dx = argList.count >= 1 ? (argList[0] as? Int) ?? 0 : 0
                        dy = argList.count >= 2 ? (argList[1] as? Int) ?? 0 : 0
                    }

                    var mouseLoc: CGPoint

                    if let dummyEvent = CGEvent(source: nil) { // can this ever fail?
                        mouseLoc = dummyEvent.location
                    }
                    else if let screenFrame = NSScreen.screens.first?.frame {
                        // NeXTStep: Origin is lower-left of primary screen, positive is up
                        // Cocoa Core Graphics: Origin is upper-left of primary screen, positive is down
                        let nsMouseLoc = NSEvent.mouseLocation

                        mouseLoc = CGPoint(
                            x: nsMouseLoc.x,
                            y: NSHeight(screenFrame) - nsMouseLoc.y)
                    }
                    else {
                        result(false)
                        break
                    }

                    let newLoc = CGPoint(x: mouseLoc.x + CGFloat(dx), y: mouseLoc.y + CGFloat(dy))

                    CGDisplayMoveCursorToPoint(0, newLoc)

                    // By default, Cocoa suppresses mouse events briefly after a call to warp the
                    // cursor to a new location. This is good if you want to draw the user's
                    // attention to the fact that the mouse is now in a particular location, but
                    // it's bad in this case; we get called as part of the handling of edge
                    // scrolling, which means the mouse is typically still in motion, and we want
                    // the cursor to keep moving smoothly uninterrupted.
                    //
                    // This function's main action is to toggle whether the mouse cursor is
                    // associated with the mouse position, but setting it to true when it's
                    // already true has the side-effect of cancelling this motion suppression.
                    //
                    // However, we must NOT call this when relative mouse mode is active,
                    // as it would break the pointer lock established by enableNativeRelativeMouseMode.
                    if !RelativeMouseState.shared.enabled {
                        CGAssociateMouseAndMouseCursorPosition(1 /* true */)
                    }

                    result(true)

                case "enableNativeRelativeMouseMode":
                    let success = self.enableNativeRelativeMouseMode(channel: channel)
                    result(success)

                case "disableNativeRelativeMouseMode":
                    self.disableNativeRelativeMouseMode()
                    result(true)

                case "getMacOSWorkAreaSize":
                    guard Thread.isMainThread,
                          let window = registrar.view?.window,
                          let size = MainFlutterWindow.fullscreenWorkAreaSizes
                            .object(forKey: window)?.sizeValue else {
                        result(nil)
                        break
                    }
                    result([Double(size.width), Double(size.height)])

                default:
                    result(FlutterMethodNotImplemented)
                }
        })
    }
}
