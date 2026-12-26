import 'package:flutter/services.dart';

const relayFallbackDelayDefault = '2.5';
final _relayFallbackDelayPattern = RegExp(r'^([0-9]|[1-9][0-9])(\.[0-9]?)?$');

final relayFallbackDelayFormatter = TextInputFormatter.withFunction(
  (oldValue, newValue) => newValue.text.isEmpty ||
          _relayFallbackDelayPattern.hasMatch(newValue.text)
      ? newValue
      : oldValue,
);

bool isValidRelayFallbackDelay(String value) =>
    value.isEmpty ||
    (_relayFallbackDelayPattern.hasMatch(value) &&
        !value.endsWith('.') &&
        (double.tryParse(value) ?? 0) > 0);
