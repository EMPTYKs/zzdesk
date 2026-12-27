// https://github.com/rodrigobastosv/fancy_password_field
import 'package:flutter/material.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:get/get.dart';
import 'package:password_strength/password_strength.dart';

abstract class ValidationRule {
  String get name;
  bool validate(String value);
}

class UppercaseValidationRule extends ValidationRule {
  @override
  String get name => translate('uppercase');
  @override
  bool validate(String value) {
    return value.runes.any((int rune) {
      var character = String.fromCharCode(rune);
      return character.toUpperCase() == character &&
          character.toLowerCase() != character;
    });
  }
}

class LowercaseValidationRule extends ValidationRule {
  @override
  String get name => translate('lowercase');

  @override
  bool validate(String value) {
    return value.runes.any((int rune) {
      var character = String.fromCharCode(rune);
      return character.toLowerCase() == character &&
          character.toUpperCase() != character;
    });
  }
}

class DigitValidationRule extends ValidationRule {
  @override
  String get name => translate('digit');

  @override
  bool validate(String value) {
    return value.contains(RegExp(r'[0-9]'));
  }
}

class SpecialCharacterValidationRule extends ValidationRule {
  @override
  String get name => translate('special character');

  @override
  bool validate(String value) {
    return value.contains(RegExp(r'[!@#$%^&*(),.?":{}|<>]'));
  }
}

class MinCharactersValidationRule extends ValidationRule {
  final int _numberOfCharacters;
  MinCharactersValidationRule(this._numberOfCharacters);

  @override
  String get name => translate('length>=$_numberOfCharacters');

  @override
  bool validate(String value) {
    return value.length >= _numberOfCharacters;
  }
}

class PasswordStrengthIndicator extends StatelessWidget {
  final RxString password;
  final double weakMedium = 0.33;
  final double mediumStrong = 0.67;
  const PasswordStrengthIndicator({Key? key, required this.password})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    return Obx(() {
      final value = password.value;
      final strength = estimatePasswordStrength(value);
      final color = _getColor(strength, context);
      final idle = AppColors.mutedIndicator(context);
      final label = value.isEmpty ? '' : translate(_getLabel(strength));
      final bars = Row(
        children: [
          for (var segment = 0; segment < 3; segment++) ...[
            if (segment != 0) const SizedBox(width: AppSpacing.xs),
            Expanded(
                child: _indicator(value.isNotEmpty &&
                        (segment == 0 ||
                            (segment == 1 && strength >= weakMedium) ||
                            (segment == 2 && strength >= mediumStrong))
                    ? color
                    : idle)),
          ],
        ],
      );
      if (label.isEmpty) return bars;
      final text = Text(label,
          style: Theme.of(context)
              .textTheme
              .bodySmall
              ?.copyWith(color: color, fontWeight: AppTypography.medium));
      if (MediaQuery.textScalerOf(context).scale(12) > 12 * 1.25) {
        return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [bars, const SizedBox(height: AppSpacing.xs), text]);
      }
      return Row(
        children: [
          Expanded(flex: 3, child: bars),
          const SizedBox(width: AppSpacing.sm),
          Flexible(flex: 2, child: text),
        ],
      );
    });
  }

  Widget _indicator(Color color) {
    return Container(
      height: 6,
      decoration: BoxDecoration(
        color: color,
        borderRadius: BorderRadius.circular(AppRadius.indicator),
      ),
    );
  }

  String _getLabel(double strength) {
    if (strength < weakMedium) {
      return 'Weak';
    } else if (strength < mediumStrong) {
      return 'Medium';
    } else {
      return 'Strong';
    }
  }

  Color _getColor(double strength, BuildContext context) {
    if (strength < weakMedium) {
      return AppColors.warning(context);
    } else if (strength < mediumStrong) {
      return AppColors.accentText(context);
    } else {
      return AppColors.success(context);
    }
  }
}
