# fastscan

Ultra-lightweight, blazing fast, **zero-ads / zero-tracker / offline-first** document scanner engine, CLI, and Android app written in pure Rust + thin native Kotlin (Jetpack Compose + CameraX).

Built as a clean-room alternative to heavy, ad-supported mobile scanning apps.

## Why fastscan?
- **Tiny footprint:** ~`1.6 MB` stripped CLI binary (fat LTO) — no OpenCV, no Flutter runtime, no ad/telemetry SDKs.
- **Zero `INTERNET` permission** on Android — guaranteed offline-first privacy.
- **Fast:** ~`77 ms` end-to-end on a `1600×2200` tilted shadowed document (detect + warp + filter + PDF export).
- **Zero-dependency PDF writer:** embeds JPEG XObject streams directly into PDF 1.4 with A4 auto-fit and compression presets (`Compact`, `Balanced`, `High`).
- **Multi-threaded:** uses `rayon` for parallel perspective warping and pixel filters.

## Workspace Crates
- `crates/scanner-core` — Auto document quad detection (Sobel + diagonal projection), 8×8 homography solver + bilinear perspective warp, filters (`Original`, `Grayscale`, `BlackWhite` integral-image adaptive threshold, `MagicColor` shadow removal, `Lighten`), HD unsharp-mask sharpen, rotation, permanent blackout redaction, mosaic blur, ID card 2-sided A4 layout, collage grid, and alpha-blended signature stamp.
- `crates/pdf-core` — Pure Rust PDF 1.4 generator with `High` / `Balanced` / `Compact` compression presets.
- `crates/scanner-ffi` — Direct JNI bridge (`libscanner_ffi.so`) exposing scanning, manual crop, redaction/mosaic, signature stamping, ID card A4, collage, and PDF export to Android.
- `crates/scanner-cli` — Standalone CLI binary (`fastscan`).
- `android/` — Minimal Kotlin + Jetpack Compose + CameraX app with `Docs` (search, rename, share, delete), `Tools` grid (all free), `Settings`, interactive 4-corner `CropScreen`, `PrivacyToolScreen` (redact/mosaic), and `SignatureScreen`.

## CLI Quick Start
```bash
cargo test --workspace
cargo build --release
./target/release/fastscan output.pdf page1.jpg page2.jpg --filter bw --quality 82
```

### CLI Options
| Flag | Values | Description |
| :--- | :--- | :--- |
| `--filter` | `bw`, `magic`, `gray`, `lighten`, `orig` | Document enhancement filter (default: `bw`) |
| `--quality` | `1`–`100` | Embedded JPEG quality inside PDF (default: `82`) |
| `--rotate` | `0`, `90`, `180`, `270` | Rotate clockwise |
| `--hd` | — | Enable HD unsharp-mask sharpening |
| `--id-card` | — | Combine first 2 scans onto 1 A4 page |
| `--collage` | `<cols>` | Combine all scans into a grid page |
| `--no-crop` | — | Skip automatic edge detection & perspective warp |
| `--save-images` | `<dir>` | Also save processed PNG pages |

## Android APK
GitHub Actions (`.github/workflows/android.yml`) automatically compiles `libscanner_ffi.so` (`arm64-v8a`) and builds `app-debug.apk`. Download it from the **Actions** tab (or **Releases** on `v*` tags).

## Roadmap (Not Yet Implemented)
- [ ] PDF merge/split/password encryption (AES-256)
- [ ] Optional offline ONNX OCR module (`ort`) → text extraction & searchable PDF
- [ ] Export to `.docx` / `.xlsx`
- [ ] Folders on Home screen

## License
[MIT](LICENSE)
