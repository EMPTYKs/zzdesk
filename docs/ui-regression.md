# Client UI regression

Run the Flutter widget test suite from the client checkout:

```sh
cd flutter
flutter pub get
flutter test --no-pub
```

Tests use synthetic peers, mock bindings and widget fixtures. They cover the
responsive desktop home, native window controls, mobile navigation, keyboard
focus, ordinary system font scaling, device actions and local aliases,
settings/dialog inputs, file-manager layouts, scan overlay geometry and the
source-owned SVG glyphs. The remote canvas and session toolbar retain their
own text-scale and layout policy.

Optional visual-review exports use a local output directory and an optional
installed font, not a repository-specific absolute path. Set `REVIEW_DIR`
and `FONT_FILE` before running:

```sh
flutter test --no-pub \
  --dart-define=ZZDESK_EXPORT_REVIEW=true \
  --dart-define="ZZDESK_DESKTOP_FULL_REVIEW=$REVIEW_DIR" \
  --dart-define="ZZDESK_UI_REVIEW_FONT=$FONT_FILE"
```

For additional mobile fixture PNGs, set `ZZDESK_VISUAL_QA_DIR` and
`ZZDESK_VISUAL_QA_FONT` to a local output directory and installed font.
Screenshots use mock data and are not committed. Real-device system gestures,
camera decoding and presentation on each OS still require device testing.

The native local-alias persistence changes are covered by the Rust
`stored_peer_alias_tests` module in `libs/hbb_common/src/config.rs`.
Use the release build procedure in [packaging.md](packaging.md) to recompile
the native libraries as well as Flutter when changing native source.
