package com.zzk.zzdesk

import android.app.Activity
import android.content.Context
import android.hardware.input.InputManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.os.VibrationEffect
import android.os.Vibrator
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * A foreground, local-opt-in gamepad bridge. No USB discovery/claiming or raw HID permission.
 * Android supplies the positional standard gamepad key/axis mapping for wired / Bluetooth pads.
 * The wire snapshot exactly matches the macOS/iOS/native Rust 4-slot normalized pad layout.
 */
internal class MobileGamepad(private val activity: Activity) : InputManager.InputDeviceListener {
    private val main = Handler(Looper.getMainLooper())
    private val inputManager = activity.getSystemService(Context.INPUT_SERVICE) as InputManager
    private val slots = arrayOfNulls<Slot>(COUNT)
    private var methodChannel: MethodChannel? = null
    private var resumed = false
    private var deadline = 0L
    private var registered = false
    private var active = false

    private data class Slot(
        val id: Int,
        val assignedAt: Long,
        val ltAnalog: Boolean,
        val rtAnalog: Boolean,
        var keys: Int = 0,
        var hat: Int = 0,
        var ltButton: Boolean = false,
        var rtButton: Boolean = false,
        var lt: Int = 0,
        var rt: Int = 0,
        var lx: Int = 0,
        var ly: Int = 0,
        var rx: Int = 0,
        var ry: Int = 0,
        var vibrator: Vibrator? = null,
        var lastRumble: Long = Long.MIN_VALUE
    )

    // Activity dispatch and Flutter platform-channel calls are on the main thread.
    private val watchdog = object : Runnable {
        override fun run() {
            if (!usable()) {
                stop()
            } else {
                main.postDelayed(this, (deadline - SystemClock.uptimeMillis()).coerceAtLeast(1))
            }
        }
    }

    fun attach(messenger: BinaryMessenger) {
        stop()
        methodChannel?.setMethodCallHandler(null)
        methodChannel = MethodChannel(messenger, CHANNEL).also { channel ->
            channel.setMethodCallHandler { call, result ->
                when (call.method) {
                    "poll" -> result.success(poll())
                    "stop" -> {
                        stop()
                        result.success(null)
                    }
                    "rumble" -> {
                        val args = call.arguments as? Map<*, *>
                        val slot = args?.get("slot") as? Int
                        val low = args?.get("low") as? Int
                        val high = args?.get("high") as? Int
                        val duration = args?.get("durationMs") as? Int
                        result.success(
                            slot != null && low != null && high != null && duration != null &&
                                rumble(slot, low, high, duration)
                        )
                    }
                    else -> result.notImplemented()
                }
            }
        }
    }

    fun setResumed(value: Boolean) {
        resumed = value
        if (!value) stop()
    }

    fun detach() {
        stop()
        methodChannel?.setMethodCallHandler(null)
        methodChannel = null
    }

    private fun foreground(): Boolean =
        resumed && activity.hasWindowFocus() && !activity.isFinishing && !activity.isDestroyed

    private fun usable(): Boolean =
        active && foreground() && SystemClock.uptimeMillis() < deadline

    /** Renew only by a poll from the foreground opted-in Flutter remote view. */
    private fun poll(): ByteArray {
        if (!foreground()) {
            stop()
            return ByteArray(SNAPSHOT_SIZE)
        }
        val now = SystemClock.uptimeMillis()
        if (!active || now >= deadline) {
            stop()
            active = true
            try {
                inputManager.registerInputDeviceListener(this, main)
                registered = true
            } catch (_: RuntimeException) {
                // Without hotplug notification, reconcile on every poll.
                registered = false
            }
            reconcile()
        } else if (!registered) {
            reconcile()
        }
        deadline = now + LEASE_MS
        main.removeCallbacks(watchdog)
        main.postDelayed(watchdog, LEASE_MS)
        return pack()
    }

    fun stop() {
        active = false
        deadline = 0
        main.removeCallbacks(watchdog)
        if (registered) {
            inputManager.unregisterInputDeviceListener(this)
            registered = false
        }
        for (i in slots.indices) remove(i)
    }

    private fun remove(index: Int) {
        val old = slots[index] ?: return
        try { old.vibrator?.cancel() } catch (_: RuntimeException) {}
        slots[index] = null
    }

    private fun reconcile() {
        // Keep connected slot IDs stable. Never invent an attached slot for a keyboard.
        for (i in slots.indices) {
            val slot = slots[i] ?: continue
            if (!gamepadDevice(inputManager.getInputDevice(slot.id))) remove(i)
        }
        for (id in inputManager.inputDeviceIds.sorted()) {
            val device = inputManager.getInputDevice(id)
            if (gamepadDevice(device)) attachDevice(id)
        }
    }

    private fun attachDevice(id: Int): Slot? {
        slots.firstOrNull { it?.id == id }?.let { return it }
        val empty = slots.indexOfFirst { it == null }
        if (empty < 0) return null
        val device = inputManager.getInputDevice(id) ?: return null
        return newSlot(device).also { slots[empty] = it }
    }

    private fun newSlot(device: InputDevice): Slot {
        fun analog(axis: Int): Boolean {
            val range = device.getMotionRange(axis, InputDevice.SOURCE_JOYSTICK)
                ?: device.getMotionRange(axis)?.takeIf { source(it.source, InputDevice.SOURCE_JOYSTICK) }
            return range != null && range.min.isFinite() && range.max.isFinite() && range.max > range.min
        }
        return Slot(
            device.id, SystemClock.uptimeMillis(),
            analog(MotionEvent.AXIS_LTRIGGER) || analog(MotionEvent.AXIS_BRAKE),
            analog(MotionEvent.AXIS_RTRIGGER) || analog(MotionEvent.AXIS_GAS)
        )
    }

    override fun onInputDeviceAdded(deviceId: Int) {
        if (usable() && gamepadDevice(inputManager.getInputDevice(deviceId))) attachDevice(deviceId)
    }

    override fun onInputDeviceRemoved(deviceId: Int) {
        val index = slots.indexOfFirst { it?.id == deviceId }
        if (index >= 0) remove(index)
        if (usable()) reconcile()
    }

    override fun onInputDeviceChanged(deviceId: Int) {
        // Reconfiguration may change axes/input maps. Clear previous values first.
        val index = slots.indexOfFirst { it?.id == deviceId }
        if (index >= 0) {
            remove(index)
            val device = inputManager.getInputDevice(deviceId)
            if (usable() && gamepadDevice(device) && device != null) {
                slots[index] = newSlot(device)
            }
        } else if (usable()) {
            reconcile()
        }
    }

    /** Unknown keys, keyboards, BACK and volume shortcuts retain default Activity handling. */
    fun key(event: KeyEvent): Boolean {
        if (!usable()) return false
        val device = event.device ?: return false
        if (!gamepadDevice(device)) return false
        val code = event.keyCode
        val dpad = code in KeyEvent.KEYCODE_DPAD_UP..KeyEvent.KEYCODE_DPAD_RIGHT
        val padSource = source(event.source, InputDevice.SOURCE_GAMEPAD) ||
            source(event.source, InputDevice.SOURCE_JOYSTICK)
        if (!padSource && !(dpad && source(event.source, InputDevice.SOURCE_DPAD))) return false
        if (event.action != KeyEvent.ACTION_DOWN && event.action != KeyEvent.ACTION_UP) return false
        val down = event.action == KeyEvent.ACTION_DOWN && !event.isCanceled
        val bit = buttonBit(code)
        if (bit == 0 && code != KeyEvent.KEYCODE_BUTTON_L2 && code != KeyEvent.KEYCODE_BUTTON_R2) return false
        // Do not forward or consume a fifth pad; it is not assigned to this session.
        val slot = attachDevice(event.deviceId) ?: return false
        when (code) {
            KeyEvent.KEYCODE_BUTTON_L2 -> slot.ltButton = down
            KeyEvent.KEYCODE_BUTTON_R2 -> slot.rtButton = down
            else -> slot.keys = if (down) slot.keys or bit else slot.keys and bit.inv()
        }
        return true
    }

    fun motion(event: MotionEvent): Boolean {
        if (!usable() || event.actionMasked != MotionEvent.ACTION_MOVE ||
            !source(event.source, InputDevice.SOURCE_JOYSTICK)) return false
        val device = event.device ?: return false
        if (!gamepadDevice(device)) return false
        val slot = attachDevice(event.deviceId) ?: return false
        fun range(axis: Int): InputDevice.MotionRange? =
            device.getMotionRange(axis, event.source)
                ?: device.getMotionRange(axis)?.takeIf { source(it.source, InputDevice.SOURCE_JOYSTICK) }
        fun centered(axis: Int, invert: Boolean = false): Int {
            val r = range(axis) ?: return 0
            return normalizeStick(event.getAxisValue(axis), r.min, r.max, r.flat, invert)
        }
        fun bipolar(axis: Int): Boolean {
            val r = range(axis) ?: return false
            return r.min < 0f && r.max > 0f
        }
        fun trigger(primary: Int, alternative: Int): Int {
            val axis = if (range(primary) != null) primary else alternative
            val r = range(axis) ?: return 0
            return normalizeTrigger(event.getAxisValue(axis), r.min, r.max, r.flat)
        }
        slot.lx = centered(MotionEvent.AXIS_X)
        slot.ly = centered(MotionEvent.AXIS_Y, invert = true)
        // Android's canonical right thumbstick is Z/RZ. Some HID layouts expose RX/RY.
        // Do not mistake non-bipolar Z/RZ pedals/triggers for a thumbstick.
        if (bipolar(MotionEvent.AXIS_Z) && bipolar(MotionEvent.AXIS_RZ)) {
            slot.rx = centered(MotionEvent.AXIS_Z)
            slot.ry = centered(MotionEvent.AXIS_RZ, invert = true)
        } else if (range(MotionEvent.AXIS_RX) != null && range(MotionEvent.AXIS_RY) != null) {
            slot.rx = centered(MotionEvent.AXIS_RX)
            slot.ry = centered(MotionEvent.AXIS_RY, invert = true)
        } else {
            slot.rx = 0
            slot.ry = 0
        }
        slot.lt = trigger(MotionEvent.AXIS_LTRIGGER, MotionEvent.AXIS_BRAKE)
        slot.rt = trigger(MotionEvent.AXIS_RTRIGGER, MotionEvent.AXIS_GAS)
        val hx = if (range(MotionEvent.AXIS_HAT_X) != null) event.getAxisValue(MotionEvent.AXIS_HAT_X) else 0f
        val hy = if (range(MotionEvent.AXIS_HAT_Y) != null) event.getAxisValue(MotionEvent.AXIS_HAT_Y) else 0f
        slot.hat = hatBits(hx, hy)
        return true
    }

    private fun pack(): ByteArray = packSnapshot(Array(COUNT) { index ->
        slots[index]?.let { slot ->
            WirePad(
                slot.keys or slot.hat,
                triggerValue(slot.lt, slot.ltButton, slot.ltAnalog),
                triggerValue(slot.rt, slot.rtButton, slot.rtAnalog),
                slot.lx, slot.ly, slot.rx, slot.ry
            )
        }
    })

    @Suppress("DEPRECATION")
    private fun rumble(index: Int, low: Int, high: Int, durationMs: Int): Boolean {
        if (!usable() || index !in slots.indices || low !in 0..65535 ||
            high !in 0..65535 || durationMs !in 0..500) return false
        val slot = slots[index] ?: return false
        val device = inputManager.getInputDevice(slot.id)
        if (!gamepadDevice(device) || device == null) {
            remove(index)
            return false
        }
        // Zero intensity is always an immediate stop, not subject to motor rate limits.
        if (durationMs == 0 || (low == 0 && high == 0)) {
            try { slot.vibrator?.cancel() } catch (_: RuntimeException) {}
            return slot.vibrator != null
        }
        val now = SystemClock.uptimeMillis()
        // Avoid stale host feedback reaching an immediately reused slot after hotplug.
        if (now - slot.assignedAt < LEASE_MS ||
            (slot.lastRumble != Long.MIN_VALUE && now - slot.lastRumble < 20L)) return false
        return try {
            // InputDevice's vibrator targets the controller, not the phone's system vibrator.
            val vibrator = slot.vibrator ?: (if (Build.VERSION.SDK_INT >= 31)
                device.vibratorManager.defaultVibrator else device.vibrator)
            if (!vibrator.hasVibrator()) return false
            slot.vibrator = vibrator
            slot.lastRumble = now
            val amplitude = (maxOf(low, high) / 65535f * 255).roundToInt().coerceIn(1, 255)
            if (Build.VERSION.SDK_INT >= 26) {
                val level = if (vibrator.hasAmplitudeControl()) amplitude else VibrationEffect.DEFAULT_AMPLITUDE
                vibrator.vibrate(VibrationEffect.createOneShot(durationMs.toLong(), level))
            } else {
                vibrator.vibrate(durationMs.toLong())
            }
            true
        } catch (_: RuntimeException) {
            false
        }
    }

    companion object {
        const val CHANNEL = "zzdesk/gamepad"
        private const val COUNT = 4
        private const val PAD_BYTES = 12
        const val SNAPSHOT_SIZE = 1 + COUNT * PAD_BYTES
        private const val LEASE_MS = 500L

        internal data class WirePad(
            val buttons: Int, val lt: Int, val rt: Int,
            val lx: Int, val ly: Int, val rx: Int, val ry: Int
        )

        internal fun packSnapshot(pads: Array<WirePad?>): ByteArray {
            require(pads.size == COUNT)
            val buffer = ByteBuffer.allocate(SNAPSHOT_SIZE).order(ByteOrder.LITTLE_ENDIAN)
            var mask = 0
            buffer.put(0)
            pads.forEachIndexed { index, pad ->
                if (pad != null) {
                    mask = mask or (1 shl index)
                    buffer.putShort((pad.buttons and 0xf3ff).toShort())
                    buffer.put(pad.lt.coerceIn(0, 255).toByte())
                    buffer.put(pad.rt.coerceIn(0, 255).toByte())
                    for (axis in listOf(pad.lx, pad.ly, pad.rx, pad.ry)) {
                        buffer.putShort(axis.coerceIn(-32768, 32767).toShort())
                    }
                } else {
                    repeat(PAD_BYTES) { buffer.put(0) }
                }
            }
            buffer.put(0, mask.toByte())
            return buffer.array()
        }

        // Android controllers may emit a duplicate button event for an analog
        // trigger; do not turn a half-pressed analog trigger into full pressure.
        internal fun triggerValue(analog: Int, button: Boolean, analogSupported: Boolean): Int =
            if (analogSupported) analog.coerceIn(0, 255) else if (button) 255 else 0

        internal fun source(actual: Int, wanted: Int): Boolean = (actual and wanted) == wanted

        private fun gamepadDevice(device: InputDevice?): Boolean = device != null &&
            !device.isVirtual && (source(device.sources, InputDevice.SOURCE_GAMEPAD) ||
                source(device.sources, InputDevice.SOURCE_JOYSTICK))

        internal fun buttonBit(code: Int): Int = when (code) {
            KeyEvent.KEYCODE_DPAD_UP -> 0x0001
            KeyEvent.KEYCODE_DPAD_DOWN -> 0x0002
            KeyEvent.KEYCODE_DPAD_LEFT -> 0x0004
            KeyEvent.KEYCODE_DPAD_RIGHT -> 0x0008
            KeyEvent.KEYCODE_BUTTON_START -> 0x0010
            KeyEvent.KEYCODE_BUTTON_SELECT -> 0x0020
            KeyEvent.KEYCODE_BUTTON_THUMBL -> 0x0040
            KeyEvent.KEYCODE_BUTTON_THUMBR -> 0x0080
            KeyEvent.KEYCODE_BUTTON_L1 -> 0x0100
            KeyEvent.KEYCODE_BUTTON_R1 -> 0x0200
            // Android maps these by physical positions, not Nintendo button labels.
            KeyEvent.KEYCODE_BUTTON_A -> 0x1000 // south
            KeyEvent.KEYCODE_BUTTON_B -> 0x2000 // east
            KeyEvent.KEYCODE_BUTTON_X -> 0x4000 // west
            KeyEvent.KEYCODE_BUTTON_Y -> 0x8000 // north
            else -> 0
        }

        internal fun hatBits(x: Float, y: Float): Int {
            var bits = 0
            if (x.isFinite()) {
                if (x <= -0.5f) bits = bits or 0x0004
                if (x >= 0.5f) bits = bits or 0x0008
            }
            if (y.isFinite()) {
                if (y <= -0.5f) bits = bits or 0x0001
                if (y >= 0.5f) bits = bits or 0x0002
            }
            return bits
        }

        internal fun normalizeStick(value: Float, min: Float, max: Float, flat: Float, invert: Boolean): Int {
            if (!value.isFinite() || !min.isFinite() || !max.isFinite() || !flat.isFinite() || min >= max) return 0
            val center = if (min < 0f && max > 0f) 0f else min / 2f + max / 2f
            val delta = value.coerceIn(min, max) - center
            if (abs(delta) <= maxOf(flat, 0f)) return 0
            val denom = if (delta < 0f) center - min else max - center
            if (denom <= 0f || !denom.isFinite()) return 0
            val normalized = (delta / denom).coerceIn(-1f, 1f) * if (invert) -1f else 1f
            return (normalized * if (normalized < 0f) 32768f else 32767f).roundToInt().coerceIn(-32768, 32767)
        }

        internal fun normalizeTrigger(value: Float, min: Float, max: Float, flat: Float): Int {
            if (!value.isFinite() || !min.isFinite() || !max.isFinite() || !flat.isFinite() || max <= min) return 0
            val span = max - min
            if (!span.isFinite() || span <= 0f) return 0
            val delta = value.coerceIn(min, max) - min
            if (delta <= maxOf(flat, 0f)) return 0
            return (delta / span * 255f).roundToInt().coerceIn(0, 255)
        }
    }
}
