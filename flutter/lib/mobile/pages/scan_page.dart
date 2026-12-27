import 'dart:async';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'home_page.dart';
import '../mobile_chrome.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:image/image.dart' as img;
import 'package:image_picker/image_picker.dart';
import 'package:qr_code_scanner/qr_code_scanner.dart';
import 'package:zxing2/qrcode.dart';

import '../../common.dart';
import '../../models/platform_model.dart';
import '../widgets/dialog.dart';

/// Sizes the scan region to 75% of the preview's shorter side so that even
/// compact phones have ample space, while tablets keep a practical footprint.
@visibleForTesting
QrScannerOverlayShape scanQrOverlay(Size preview) {
  final scanArea = math.min(320.0, preview.shortestSide * 0.75);
  return QrScannerOverlayShape(
    borderColor: Colors.white,
    borderRadius: math.min(8.0, scanArea / 8),
    borderLength: math.min(30.0, scanArea / 4),
    borderWidth: math.min(4.0, scanArea / 8),
    cutOutSize: scanArea,
  );
}

class ScanPage extends StatefulWidget {
  @override
  State<ScanPage> createState() => _ScanPageState();
}

class _ScanPageState extends State<ScanPage> {
  QRViewController? controller;
  final GlobalKey qrKey = GlobalKey(debugLabel: 'QR');
  StreamSubscription? scanSubscription;

  @override
  void reassemble() {
    super.reassemble();
    if (isAndroid && controller != null) {
      controller!.pauseCamera();
    } else if (controller != null) {
      controller!.resumeCamera();
    }
  }

  @override
  Widget build(BuildContext context) {
    return Theme(
        data: mobileBrandInteractionTheme(context),
        child: Scaffold(
          appBar: AppBar(
            backgroundColor: mobileBrandSurface(context),
            foregroundColor: Theme.of(context).colorScheme.onSurface,
            elevation: AppElevation.surface,
            shape: Border(bottom: BorderSide(color: mobileBrandLine(context))),
            toolbarHeight: mobileToolbarHeight(context),
            title: mobileToolbarTitle(context, translate('Scan QR')),
            actions: [
              _buildImagePickerButton(),
              _buildFlashToggleButton(),
              _buildCameraSwitchButton(),
            ],
          ),
          body: _buildQrView(context),
        ));
  }

  Widget _buildQrView(BuildContext context) {
    return LayoutBuilder(builder: (context, constraints) {
      final screen = MediaQuery.of(context).size;
      final preview = Size(
        constraints.hasBoundedWidth ? constraints.maxWidth : screen.width,
        constraints.hasBoundedHeight ? constraints.maxHeight : screen.height,
      );
      if (preview.isEmpty) return const SizedBox.shrink();
      return QRView(
        key: qrKey,
        onQRViewCreated: _onQRViewCreated,
        // The QR SDK uses these exact cutOut dimensions both to paint the
        // guide and to configure its native detection region.
        overlay: scanQrOverlay(preview),
        onPermissionSet: (ctrl, p) => _onPermissionSet(context, ctrl, p),
      );
    });
  }

  void _onQRViewCreated(QRViewController controller) {
    setState(() {
      this.controller = controller;
    });
    scanSubscription = controller.scannedDataStream.listen((scanData) {
      if (scanData.code != null) {
        showServerSettingFromQr(scanData.code!);
      }
    });
  }

  void _onPermissionSet(BuildContext context, QRViewController ctrl, bool p) {
    if (!p) {
      showToast('No permission');
    }
  }

  Future<void> _pickImage() async {
    final ImagePicker picker = ImagePicker();
    final XFile? file = await picker.pickImage(source: ImageSource.gallery);
    if (file != null) {
      try {
        var image = img.decodeImage(await File(file.path).readAsBytes())!;
        LuminanceSource source = RGBLuminanceSource(
          image.width,
          image.height,
          image.getBytes(order: img.ChannelOrder.abgr).buffer.asInt32List(),
        );
        var bitmap = BinaryBitmap(HybridBinarizer(source));

        var reader = QRCodeReader();
        var result = reader.decode(bitmap);
        if (result.text.startsWith(bind.mainUriPrefixSync())) {
          handleUriLink(uriString: result.text);
        } else {
          showServerSettingFromQr(result.text);
        }
      } catch (e) {
        showToast('No QR code found');
      }
    }
  }

  Widget _buildImagePickerButton() {
    return IconButton(
      visualDensity: VisualDensity.standard,
      constraints: const BoxConstraints(
          minWidth: AppSpacing.touchAndroid,
          minHeight: AppSpacing.touchAndroid),
      color: Theme.of(context).colorScheme.onSurface,
      icon: const ZZDeskIcon(ZZDeskGlyph.gallery, size: 22),
      iconSize: 22.0,
      onPressed: _pickImage,
    );
  }

  Widget _buildFlashToggleButton() {
    return IconButton(
      visualDensity: VisualDensity.standard,
      constraints: const BoxConstraints(
          minWidth: AppSpacing.touchAndroid,
          minHeight: AppSpacing.touchAndroid),
      color: Theme.of(context).colorScheme.onSurface,
      icon: const ZZDeskIcon(ZZDeskGlyph.flash, size: 22),
      iconSize: 22.0,
      onPressed: () async {
        await controller?.toggleFlash();
      },
    );
  }

  Widget _buildCameraSwitchButton() {
    return IconButton(
      visualDensity: VisualDensity.standard,
      constraints: const BoxConstraints(
          minWidth: AppSpacing.touchAndroid,
          minHeight: AppSpacing.touchAndroid),
      color: Theme.of(context).colorScheme.onSurface,
      icon: const ZZDeskIcon(ZZDeskGlyph.switchCamera, size: 22),
      iconSize: 22.0,
      onPressed: () async {
        await controller?.flipCamera();
      },
    );
  }

  @override
  void dispose() {
    scanSubscription?.cancel();
    controller?.dispose();
    super.dispose();
  }

  void showServerSettingFromQr(String data) async {
    closeConnection();
    await controller?.pauseCamera();
    if (!data.startsWith('config=')) {
      showToast('Invalid QR code');
      return;
    }
    try {
      final sc = ServerConfig.decode(data.substring(7));
      Timer(Duration(milliseconds: 60), () {
        showServerSettingsWithValue(sc, gFFI.dialogManager, null);
      });
    } catch (e) {
      showToast('Invalid QR code');
    }
  }
}
