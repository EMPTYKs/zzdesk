import 'dart:async';

import 'package:flutter/material.dart';
import 'package:get/get.dart';
import 'package:window_manager/window_manager.dart';
import 'package:zzdesk/desktop/widgets/windows_cm_window_position.dart';
import 'package:zzdesk/models/platform_model.dart';

import '../consts.dart';
import '../common.dart';
import 'model.dart';

class ChatModel with ChangeNotifier {
  // True when this ChatModel instance backs the connection-manager window.
  bool isConnManager = false;

  late bool _isShowCMSidePage = false;
  bool get isShowCMSidePage => _isShowCMSidePage;

  final Rx<VoiceCallStatus> _voiceCallStatus = Rx(VoiceCallStatus.notStarted);
  Rx<VoiceCallStatus> get voiceCallStatus => _voiceCallStatus;

  final WeakReference<FFI> parent;

  late final SessionID sessionId;

  ChatModel(this.parent) {
    sessionId = parent.target!.sessionId;
  }

  Future<void> toggleCMFilePage() async {
    await toggleCMSidePage();
  }

  var _togglingCMSidePage = false; // protect order for await
  Future<void> toggleCMSidePage() async {
    if (_togglingCMSidePage) return;
    if (isConnManager && gFFI.serverModel.hideCm) return;
    _togglingCMSidePage = true;
    if (_isShowCMSidePage) {
      _isShowCMSidePage = !_isShowCMSidePage;
      notifyListeners();
      await windowManager.show();
      if (isWindows) {
        await setWindowsCmWindowBounds(kConnectionManagerWindowSizeClosedChat);
      } else {
        await windowManager.setSizeAlignment(
            kConnectionManagerWindowSizeClosedChat, Alignment.topRight);
      }
    } else {
      await windowManager.show();
      if (isWindows) {
        await setWindowsCmWindowBounds(kConnectionManagerWindowSizeOpenChat);
      } else {
        await windowManager.setSizeAlignment(
            kConnectionManagerWindowSizeOpenChat, Alignment.topRight);
      }
      _isShowCMSidePage = !_isShowCMSidePage;
      notifyListeners();
    }
    _togglingCMSidePage = false;
  }

  void onVoiceCallWaiting() {
    _voiceCallStatus.value = VoiceCallStatus.waitingForResponse;
  }

  void onVoiceCallStarted() {
    _voiceCallStatus.value = VoiceCallStatus.connected;
    if (isAndroid) {
      parent.target?.invokeMethod("on_voice_call_started");
    }
  }

  void onVoiceCallClosed(String reason) {
    _voiceCallStatus.value = VoiceCallStatus.notStarted;
    if (isAndroid) {
      // We can always invoke "on_voice_call_closed"
      // no matter if the `_voiceCallStatus` was `VoiceCallStatus.notStarted` or not.
      parent.target?.invokeMethod("on_voice_call_closed");
    }
  }

  void onVoiceCallIncoming() {
    if (isConnManager) {
      _voiceCallStatus.value = VoiceCallStatus.incoming;
    }
  }

  void closeVoiceCall() {
    bind.sessionCloseVoiceCall(sessionId: sessionId);
  }
}

enum VoiceCallStatus {
  notStarted,
  waitingForResponse,
  connected,
  // Connection manager only.
  incoming
}
