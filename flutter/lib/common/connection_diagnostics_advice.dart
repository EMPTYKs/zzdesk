import 'dart:convert';

/// An intentionally small adapter for the versioned diagnostics report.
/// Every field, enum and numeric range is revalidated before use or export.
/// It never serializes caller-provided free text, endpoints or identifiers.
class ConnectionDiagnosticsAdvice {
  ConnectionDiagnosticsAdvice.fromReport(Map<String, dynamic> input)
      : report = Map.unmodifiable(_sanitize(input));

  final Map<String, dynamic> report;

  static const _states = {'connecting', 'connected', 'disconnected'};
  static const _transports = {
    'TCP',
    'UDP',
    'UDP/KCP',
    'IPv6',
    'QUIC',
    'WebRTC',
    'WebRTC/IPv6',
    'WebSocket',
    'Relay',
    'TCP Relay',
    'WSS',
    'unknown',
  };
  static const _failureReasons = {
    'not_reported',
    'direct_selected',
    'connection_not_established',
    'direct_attempt_failed',
    'direct_transport_interrupted',
  };
  static const _connectionErrors = {
    'offline',
    'timeout',
    'identity_not_found',
    'key_mismatch',
    'direct_attempt_failed',
    'direct_transport_interrupted',
    'not_reported',
  };
  static const _maxSampleAgeMs = 10000;

  static String? _enum(Object? value, Set<String> allowed) =>
      value is String && allowed.contains(value) ? value : null;
  static bool? _bool(Object? value) => value is bool ? value : null;
  static int? _int(Object? value, int max) =>
      value is int && value >= 0 && value <= max ? value : null;
  static int? _positiveInt(Object? value, int max) =>
      value is int && value > 0 && value <= max ? value : null;
  static double? _decimal(Object? value, double max) {
    if (value is! num || !value.isFinite || value < 0 || value > max) {
      return null;
    }
    // Avoid copying arbitrary precision; the report is for diagnosis, not
    // a lossless mirror of source data.
    return (value * 100).roundToDouble() / 100;
  }

  static Map<String, dynamic> _sanitize(Map<String, dynamic> input) {
    // Do not interpret unknown schema versions under version-1 semantics.
    final version = input['schema_version'];
    final source =
        version is int && version == 1 ? input : const <String, dynamic>{};
    final state = _enum(source['connection_state'], _states) ?? 'unknown';
    // A stale or inconsistent caller report must not turn previous session
    // measurements into active-route evidence.
    final active = state == 'connected';
    return {
      'schema_version': 1,
      'connection_state': state,
      'transport': active
          ? (_enum(source['transport'], _transports) ?? 'unknown')
          : 'unknown',
      'direct': active ? _bool(source['direct']) : null,
      'encrypted': active ? _bool(source['encrypted']) : null,
      'application_rtt_ms':
          active ? _positiveInt(source['application_rtt_ms'], 120000) : null,
      'rtt_sample_age_ms':
          active ? _int(source['rtt_sample_age_ms'], 86400000) : null,
      'receive_kib_per_second':
          active ? _decimal(source['receive_kib_per_second'], 10000000) : null,
      'receive_sample_age_ms':
          active ? _int(source['receive_sample_age_ms'], 86400000) : null,
      'packet_loss_percent':
          active ? _decimal(source['packet_loss_percent'], 100) : null,
      'target_bitrate_kbps':
          active ? _positiveInt(source['target_bitrate_kbps'], 10000000) : null,
      'connection_error':
          _enum(source['connection_error'], _connectionErrors) ??
              'not_reported',
      'direct_failure_reason':
          _enum(source['direct_failure_reason'], _failureReasons) ??
              'not_reported',
    };
  }

  /// Findings are local rules, not a model prediction or a network test.
  /// No recommendation changes configuration or retries a connection.
  List<DiagnosticsFinding> findings() {
    final result = <DiagnosticsFinding>[];
    final state = report['connection_state'];
    final direct = report['direct'];
    if (state == 'connected') {
      if (direct == true) {
        result.add(const DiagnosticsFinding(
          'direct_selected',
          'Direct path selected',
          '已选择直连路径',
          'The current session is direct. This does not guarantee the next '
              'connection will be direct.',
          '当前会话为直连。这不代表下次连接一定能直连。',
        ));
      } else if (direct == false) {
        result.add(const DiagnosticsFinding(
          'relay_selected',
          'Relay path selected',
          '已选择中继路径',
          'Relay preserves reachability when a direct route is unavailable '
              'or not selected. The actual cause of a missing direct path is '
              'not established by this snapshot. Compare the same devices '
              'on the same LAN and on separate networks before changing settings.',
          '中继可在直连不可用或未被选中时保持连接。仅凭此快照无法确认'
              '未走直连的原因。先对比同一组设备在同一局域网和不同网络的表现。',
        ));
      } else {
        result.add(const DiagnosticsFinding(
          'path_unknown',
          'Path not reported',
          '连接路径未上报',
          'There is no verified direct/relay result in this snapshot.',
          '该快照没有已验证的直连或中继结果。',
        ));
      }
      if (report['encrypted'] == false) {
        result.add(const DiagnosticsFinding(
          'session_encryption_unconfirmed',
          'Session not reported encrypted',
          '会话未显示已加密',
          'Avoid sensitive operations. Check the peer identity and the existing '
              'secure connection configuration. Do not disable verification.',
          '先暂停敏感操作，检查对端身份及现有安全连接配置，不要关闭安全校验。',
        ));
      } else if (report['encrypted'] == null) {
        result.add(const DiagnosticsFinding(
          'encryption_unknown',
          'Encryption not measured',
          '加密状态未知',
          'The report does not establish encryption status.',
          '该报告无法确认加密状态。',
        ));
      }
      final rtt = report['application_rtt_ms'] as int?;
      final age = report['rtt_sample_age_ms'] as int?;
      if (rtt == null || age == null || age > _maxSampleAgeMs) {
        result.add(const DiagnosticsFinding(
          'rtt_unavailable_or_stale',
          'Current latency not available',
          '当前延迟数据不足',
          'Wait for a fresh latency sample before comparing routes.',
          '等待新的延迟采样后再比较路径。',
        ));
      } else if (rtt >= 200) {
        result.add(const DiagnosticsFinding(
          'rtt_elevated',
          'Elevated application round-trip time',
          '应用往返延迟偏高',
          'This sample is at least 200 ms. Try wired or less congested Wi-Fi '
              'where possible, and compare with the same remote endpoint. This '
              'metric is not a one-way or screen-to-input latency measurement.',
          '这次样本达到 200 ms 或以上。可尝试有线或较空闲的 Wi-Fi，'
              '并用同一被控端对比；该指标不是单向延迟，也不是画面输入总延迟。',
        ));
      } else {
        result.add(const DiagnosticsFinding(
          'rtt_recent',
          'Recent round-trip sample',
          '已取得近期往返延迟样本',
          'Compare several fresh samples under the same workload. '
              'Application round-trip time is not end-to-end display latency.',
          '请在相同负载下对比多次近期样本，应用往返延迟不是显示端到端延迟。',
        ));
      }
    } else if (state == 'connecting') {
      result.add(const DiagnosticsFinding(
        'connecting',
        'Connection still in progress',
        '连接仍在进行',
        'Wait for the real connection result. Candidate attempts alone cannot '
            'establish which path works.',
        '请等待实际连接结果；尝试某条候选路径不代表该路径可用。',
      ));
    } else if (state == 'disconnected') {
      result.add(const DiagnosticsFinding(
        'disconnected',
        'No active connection',
        '当前没有活动连接',
        'Check that the remote device is online and that both clients use the '
            'intended server. A disconnected snapshot alone cannot identify the cause.',
        '检查被控端是否在线、两端是否使用预期服务端。断开状态本身无法确定原因。',
      ));
    } else {
      result.add(const DiagnosticsFinding(
        'state_unknown',
        'Connection status not available',
        '连接状态数据不足',
        'Collect a fresh supported report for diagnosis.',
        '请采集一份新的受支持报告进行判断。',
      ));
    }
    final reason = report['direct_failure_reason'];
    if (reason == 'direct_attempt_failed' ||
        reason == 'direct_transport_interrupted') {
      result.add(const DiagnosticsFinding(
        'native_direct_issue_reported',
        'Native direct-path issue reported',
        '原生连接已上报直连异常',
        'The native connection result reports an unsuccessful or interrupted '
            'direct attempt. Keep the relay fallback available. The specific '
            'network cause is still unknown.',
        '原生连接结果已上报直连尝试未成功或中断。保留中继兜底，'
            '具体网络原因仍需进一步核实。',
      ));
    }
    switch (report['connection_error']) {
      case 'offline':
        result.add(const DiagnosticsFinding(
          'peer_offline_reported',
          'Remote availability error reported',
          '已上报被控端离线错误',
          'Check that the target client is running, registered with the '
              'intended server, and allowed to accept your connection.',
          '检查被控端程序是否正在运行、是否注册到预期服务端，且允许本次连接。',
        ));
        break;
      case 'identity_not_found':
      case 'key_mismatch':
        result.add(const DiagnosticsFinding(
          'identity_error_reported',
          'Identity or key error reported',
          '已上报身份或密钥错误',
          'Verify the intended server and peer identity without sharing private '
              'keys or disabling certificate or identity checks.',
          '核对预期服务端和对端身份，不要分享私钥或关闭身份与证书校验。',
        ));
        break;
      case 'timeout':
        result.add(const DiagnosticsFinding(
          'timeout_reported',
          'Connection timeout reported',
          '已上报连接超时',
          'Compare reachability from another authorized network. The timeout '
              'itself does not identify NAT, firewall or congestion as the cause.',
          '可通过另一受授权网络对比可达性，超时本身不能证明是 NAT、防火墙或拥塞导致。',
        ));
        break;
    }
    if (report['packet_loss_percent'] == null) {
      result.add(const DiagnosticsFinding(
        'loss_unmeasured',
        'Packet loss not measured',
        '未测得丢包率',
        'Do not infer zero packet loss or the cause of a relay from this report.',
        '不能根据该报告推断丢包率为零，也无法据此判断中继原因。',
      ));
    } else {
      result.add(const DiagnosticsFinding(
        'loss_value_present',
        'Packet loss value available',
        '报告包含丢包率样本',
        'Compare the reported value with fresh samples on the same transport. '
            'Confirm sampling method and interval before attributing a problem.',
        '请对比同一传输方式下的近期样本，确认采样方式和区间后再归因。',
      ));
    }
    if (report['receive_kib_per_second'] != null ||
        report['target_bitrate_kbps'] != null) {
      result.add(const DiagnosticsFinding(
        'rate_not_capacity',
        'Traffic rate is not network capacity',
        '实时流量不等于网络容量',
        'Receive rate depends on activity and the encoder. A low receive rate '
            'during an idle desktop does not establish a slow link.',
        '接收速率受画面变化和编码器影响，桌面静止时流量较低并不意味着链路慢。',
      ));
    }
    return List.unmodifiable(result);
  }

  /// Explicit, user-reviewed copy to their chosen AI tool. This method neither
  /// uses a model nor performs network I/O. The fixed instructions and the
  /// independently allowlisted snapshot are the only content included.
  String buildAiPrompt(
      {bool chinese = false, String Function(String)? localize}) {
    final data = const JsonEncoder.withIndent('  ').convert({
      'diagnostics': report,
      'local_finding_codes': findings().map((f) => f.code).toList(),
    });
    const englishInstruction =
        'Analyze this redacted ZZDesk connection report. Separate measured '
        'facts from unknowns and propose verifiable, non-disruptive checks. '
        'Null means unmeasured. Relay selection is not proof of direct '
        'failure, NAT type or a firewall cause. Application RTT is not '
        'end-to-end display latency; traffic rate is not network capacity. '
        'Do not request passwords, keys, device IDs, screens, files, raw '
        'logs or IP addresses. Do not suggest disabling identity or certificate verification.';
    final instruction = localize?.call(englishInstruction) ??
        (chinese
            ? '请分析以下 ZZDesk 脱敏连接报告，区分观察值与未知信息，给出可验证且'
                '不破坏当前连接的排查步骤。数据为空代表未测得；中继不等于直连失败，'
                '无法单凭快照判断 NAT 类型、防火墙原因或链路性能。应用往返延迟不等于'
                '端到端显示延迟，流量不等于网络容量。不要要求密码、密钥、设备号、'
                '屏幕、文件、原始日志或 IP，不要建议关闭身份或证书验证。'
            : englishInstruction);
    return '$instruction\n\n$data';
  }
}

class DiagnosticsFinding {
  const DiagnosticsFinding(
    this.code,
    this.titleEn,
    this.titleZh,
    this.textEn,
    this.textZh,
  );

  final String code, titleEn, titleZh, textEn, textZh;
  String title(bool chinese) => chinese ? titleZh : titleEn;
  String description(bool chinese) => chinese ? textZh : textEn;
}
