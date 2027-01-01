<p align="center">
  <img src="assets/logo.png" alt="OxideScan Logo" width="128" />
</p>

<h1 align="center">OxideScan</h1>

<p align="center">
  Ultra-lightweight, blazing fast, <strong>zero-ads / zero-tracker / offline-first</strong> document scanner written in pure Rust + thin native Kotlin (Jetpack Compose + CameraX).
</p>

## Why OxideScan?
- **Tiny footprint:** ~`1.6 MB` stripped CLI binary (fat LTO) — no OpenCV, no Flutter runtime, no ad/telemetry SDKs.
- **Zero `INTERNET` permission** on Android — guaranteed offline-first privacy.
- **Fast:** ~`30 ms` for a 2-page PDF on Linux (`471×1023`), ~`77 ms` on a `1600×2200` tilted shadowed document.
- **Clean-room & free:** All core and pro scanning tools unlocked offline with zero watermarks and zero subscriptions.

## Workspace
- `crates/scanner-core` — Auto document quad detection (with flat-screenshot protection), 8×8 homography solver + bilinear perspective warp, full JPEG EXIF orientation, filters (`Original`, `Grayscale`, `BlackWhite`, `MagicColor`, `Lighten`), HD sharpen, rotate, permanent blackout redaction, mosaic blur, ID card A4 layout, collage grid, and alpha-blended signature stamp.
- `crates/pdf-core` — PDF 1.4 generator with `High` / `Balanced` / `Compact` compression presets plus `merge_pdfs` (via `lopdf`).
- `crates/scanner-ffi` — Direct JNI bridge (`libscanner_ffi.so`) for Android.
- `crates/scanner-cli` — Standalone CLI binary (`oxidescan`).
- `android/` — Minimal Kotlin + Jetpack Compose + CameraX app with `Docs` (search, folders, grid/list toggle, rename, share, delete, merge PDFs), `Tools` grid, `Settings`, interactive 4-corner `CropScreen`, `PrivacyToolScreen` (redact/mosaic), and `SignatureScreen`.

## CLI Quick Start
```bash
cargo test --workspace
cargo build --release

# Scan images to PDF
./target/release/oxidescan output.pdf page1.jpg page2.jpg --filter bw --quality 82

# Merge multiple PDFs
./target/release/oxidescan --merge combined.pdf part1.pdf part2.pdf
```

## Android APK
GitHub Actions (`.github/workflows/android.yml`) automatically compiles `libscanner_ffi.so` (`arm64-v8a`) and builds `app-debug.apk`. Download `oxidescan-android-arm64-apk` from the **Actions** tab (or **Releases** on `v*` tags).

## Roadmap (Not Yet Implemented)
- [ ] PDF split / AES-256 password encryption
- [ ] Optional offline ONNX OCR module (`ort`) → text extraction & searchable PDF
- [ ] Export to `.docx` / `.xlsx`

## License
[MIT](LICENSE)
