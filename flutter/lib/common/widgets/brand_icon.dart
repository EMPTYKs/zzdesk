import 'package:flutter/material.dart';
import 'package:flutter_svg/flutter_svg.dart';

/// Original ZZDesk glyphs from approved UI review. They are standard
/// local SVG assets in the existing assets/ bundle. Product/OS identity
/// assets and the existing peer colour hash are deliberately separate.
enum ZZDeskGlyph {
  settings,
  security,
  network,
  display,
  connection,
  share,
  printer,
  info,
  more,
  search,
  grid,
  tiles,
  list,
  star,
  copy,
  refresh,
  chevronLeft,
  chevronDown,
  scan,
  language,
  sun,
  keyboard,
  clock,
  user,
  folder,
  terminal,
  edit,
  delete,
  check,
  warning,
  close,
  chevronRight,
  moon,
  fingerprint,
  cloud,
  lock,
  visibility,
  visibilityOff,
  plus,
  minus,
  camera,
  microphone,
  volume,
  download,
  upload,
  power,
  sort,
  selectAll,
  arrowLeft,
  arrowRight,
  file,
  paste,
  swap,
  arrowUp,
  gallery,
  flash,
  flashOff,
  switchCamera,
  checkCircle,
  starFilled,
  trash,
  titleSettings,
  home,
  folderPlus,
  folderTransfer,
  checkbox,
  checkboxChecked,
  phoneOff,
  connectionActive,
  shareActive,
  settingsActive,
}

class ZZDeskIcon extends StatelessWidget {
  const ZZDeskIcon(this.glyph,
      {super.key, this.size, this.color, this.semanticLabel, this.outlineColor})
      : assert(outlineColor == null || glyph == ZZDeskGlyph.starFilled);

  final ZZDeskGlyph glyph;
  final double? size;
  final Color? color;
  final String? semanticLabel;

  /// Optional high-contrast outline for the filled star, preserving its
  /// original geometry, colors and single semantic target.
  final Color? outlineColor;

  @override
  Widget build(BuildContext context) {
    final theme = IconTheme.of(context);
    final extent = size ?? theme.size ?? 24;
    final base =
        color ?? theme.color ?? Theme.of(context).colorScheme.onSurface;
    final effective = base.withOpacity(base.opacity * (theme.opacity ?? 1));
    final picture = SvgPicture.asset(
      'assets/zzdesk-glyph-${glyph.name}.svg',
      width: extent,
      height: extent,
      fit: BoxFit.contain,
      semanticsLabel: semanticLabel,
      excludeFromSemantics: semanticLabel == null,
      colorFilter: ColorFilter.mode(effective, BlendMode.srcIn),
    );
    final outline = outlineColor;
    return SizedBox.square(
      dimension: extent,
      child: outline == null
          ? picture
          : Stack(fit: StackFit.expand, children: [
              picture,
              SvgPicture.asset(
                'assets/zzdesk-glyph-starFilledOutline.svg',
                width: extent,
                height: extent,
                fit: BoxFit.contain,
                excludeFromSemantics: true,
                colorFilter: ColorFilter.mode(
                    outline.withOpacity(outline.opacity * (theme.opacity ?? 1)),
                    BlendMode.srcIn),
              ),
            ]),
    );
  }
}
