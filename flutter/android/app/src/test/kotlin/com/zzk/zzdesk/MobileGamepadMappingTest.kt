package com.zzk.zzdesk

import android.view.InputDevice
import android.view.KeyEvent
import org.junit.Test

/**
 * Plain JVM checks of the production mapper/serializer. No controller is opened
 * and Android system calls are not exercised. Test hardware and haptics separately.
 */
class MobileGamepadMappingTest {
    @Test fun sticksPreserveAxesDeadzoneAndRejectInvalidValues() {
        check(MobileGamepad.normalizeStick(-1f, -1f, 1f, 0f, false) == -32768)
        check(MobileGamepad.normalizeStick(1f, -1f, 1f, 0f, false) == 32767)
        check(MobileGamepad.normalizeStick(-1f, -1f, 1f, 0f, true) == 32767)
        check(MobileGamepad.normalizeStick(1f, -1f, 1f, 0f, true) == -32768)
        check(MobileGamepad.normalizeStick(.04f, -1f, 1f, .05f, false) == 0)
        check(MobileGamepad.normalizeStick(.5f, 0f, 1f, 0f, false) == 0)
        check(MobileGamepad.normalizeStick(Float.NaN, -1f, 1f, 0f, false) == 0)
        check(MobileGamepad.normalizeStick(Float.POSITIVE_INFINITY, -1f, 1f, 0f, false) == 0)
        check(MobileGamepad.normalizeStick(0f, 1f, 1f, 0f, false) == 0)
    }

    @Test fun analogTriggerIgnoresDuplicateDigitalThreshold() {
        check(MobileGamepad.normalizeTrigger(-1f, -1f, 1f, .05f) == 0)
        check(MobileGamepad.normalizeTrigger(0f, -1f, 1f, 0f) == 128)
        check(MobileGamepad.normalizeTrigger(1f, 0f, 1f, 0f) == 255)
        check(MobileGamepad.normalizeTrigger(Float.NaN, 0f, 1f, 0f) == 0)
        check(MobileGamepad.triggerValue(120, true, true) == 120)
        check(MobileGamepad.triggerValue(0, true, false) == 255)
        check(MobileGamepad.triggerValue(255, false, false) == 0)
    }

    @Test fun hatMapsDiagonalAndIgnoresInvalidValues() {
        check(MobileGamepad.hatBits(-1f, 1f) == 0x6)
        check(MobileGamepad.hatBits(1f, -1f) == 0x9)
        check(MobileGamepad.hatBits(Float.NaN, Float.POSITIVE_INFINITY) == 0)
    }

    @Test fun gamepadButtonsArePositionalAndSystemKeysStayLocal() {
        listOf(
            KeyEvent.KEYCODE_BUTTON_A to 0x1000, KeyEvent.KEYCODE_BUTTON_B to 0x2000,
            KeyEvent.KEYCODE_BUTTON_X to 0x4000, KeyEvent.KEYCODE_BUTTON_Y to 0x8000,
            KeyEvent.KEYCODE_DPAD_UP to 1, KeyEvent.KEYCODE_DPAD_DOWN to 2,
            KeyEvent.KEYCODE_DPAD_LEFT to 4, KeyEvent.KEYCODE_DPAD_RIGHT to 8,
            KeyEvent.KEYCODE_BUTTON_START to 0x10, KeyEvent.KEYCODE_BUTTON_SELECT to 0x20,
            KeyEvent.KEYCODE_BUTTON_THUMBL to 0x40, KeyEvent.KEYCODE_BUTTON_THUMBR to 0x80,
            KeyEvent.KEYCODE_BUTTON_L1 to 0x100, KeyEvent.KEYCODE_BUTTON_R1 to 0x200
        ).forEach { (key, bit) -> check(MobileGamepad.buttonBit(key) == bit) }
        listOf(KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_A,
            KeyEvent.KEYCODE_BUTTON_MODE).forEach {
            check(MobileGamepad.buttonBit(it) == 0)
        }
        check(MobileGamepad.source(InputDevice.SOURCE_GAMEPAD or InputDevice.SOURCE_KEYBOARD, InputDevice.SOURCE_GAMEPAD))
        check(!MobileGamepad.source(InputDevice.SOURCE_KEYBOARD, InputDevice.SOURCE_GAMEPAD))
    }

    @Test fun wirePreservesSignedAxesMasksReservedButtonsAndZerosAbsentSlots() {
        check(MobileGamepad.SNAPSHOT_SIZE == 49)
        val a = MobileGamepad.Companion.WirePad(0xffff, 7, 255, -32768, 32767, -1, 42)
        val b = MobileGamepad.Companion.WirePad(0x1000, 0, 0, 0, 0, 0, 0)
        val packet = MobileGamepad.packSnapshot(arrayOf(a, null, b, null))
        check(packet.size == 49)
        check(packet[0].toInt() == 0x05)
        check(packet.sliceArray(1..12).map { it.toUByte().toInt() } ==
            listOf(0xff, 0xf3, 7, 255, 0, 128, 255, 127, 255, 255, 42, 0))
        check(packet.sliceArray(13..24).all { it == 0.toByte() })
        check(packet.sliceArray(25..36).map { it.toUByte().toInt() } ==
            listOf(0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0))
        check(packet.sliceArray(37..48).all { it == 0.toByte() })
        check(MobileGamepad.packSnapshot(arrayOf(null, null, null, null)).all { it == 0.toByte() })
    }
}
