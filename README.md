# fastscan

Ultra-lightweight, blazing fast, **zero-ads / zero-tracker / offline-first** document scanner engine & CLI written in pure Rust.

Built as a clean-room alternative to heavy, ad-supported mobile scanning apps.

## Why fastscan?
- **Tiny footprint:** ~`1.6 MB` stripped release binary (fat LTO) — no OpenCV, no Flutter runtime, no telemetry SDKs.
- **Fast:** ~`77 ms` end-to-end on a `1600×2200` tilted shadowed document (detect + warp + filter + PDF export).
- **Zero-dependency PDF writer:** embeds JPEG XObject streams directly into PDF 1.4 with A4 auto-fit and configurable compression.
- **Multi-threaded:** uses `rayon` for parallel perspective warping and pixel filters.

## Workspace Crates
- `crates/scanner-core` — Auto document quad detection (Sobel + diagonal projection), 8×8 homography solver + bilinear perspective warp, and filters (`Original`, `Grayscale`, `BlackWhite` integral-image adaptive threshold, `MagicColor` shadow removal, `Lighten`).
- `crates/pdf-core` — Pure Rust PDF 1.4 generator with JPEG compression quality control.
- `crates/scanner-cli` — Standalone CLI binary (`fastscan`).

## Quick Start

```bash
# Build & test
cargo test
cargo build --release

# Scan one or more photos into a single PDF
./target/release/fastscan output.pdf page1.jpg page2.jpg --filter bw --quality 82
```

### Options
| Flag | Values | Description |
| :--- | :--- | :--- |
| `--filter` | `bw`, `magic`, `gray`, `lighten`, `orig` | Document enhancement filter (default: `bw`) |
| `--quality` | `1`–`100` | Embedded JPEG quality inside PDF (default: `82`) |
| `--no-crop` | — | Skip automatic edge detection & perspective warp |
| `--save-images` | `<dir>` | Also save processed PNG pages |

## Benchmark (Release, Linux)
On a `1600×2200` tilted document with a diagonal shadow:
```text
[1/1] doc.png -> 1226x1878 | detect=17.4ms warp=9.1ms filter=11.4ms
Done: out.pdf (174.5 KB, 1 page(s)) | pdf=32.7ms total=77.1ms
```

## Roadmap
- [ ] PDF merge, split, password encryption, and compression presets
- [ ] Manual 4-corner adjustment API
- [ ] Redaction / mosaic burn-in & signature stamp
- [ ] Android app (`Kotlin` + `Jetpack Compose` + `CameraX`) via `uniffi`
- [ ] Optional offline ONNX OCR module (`ort`)

## License
[MIT](LICENSE)
