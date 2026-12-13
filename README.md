# LumenRAW — Pure-Rust GPUI Photo Browser & Editor Prototype

Cross-platform prototype exploring a pure-Rust photo browser and non-destructive RAW editor built on **GPUI 0.3** and **`rawler` 0.8**, inspired by [Greycard](https://github.com/jessolmstead/greycard).

## Architecture

- **Pure-Rust RAW decoding (`rawler`)** behind a `PhotoDecoder` trait (`src/decoder.rs`), matching Greycard's choice of `rawler` over C++ `LibRaw` and making it easy to benchmark an optional `LibRaw` backend later.
- **Two-stage Browser & Edit speed strategy**:
  - **Browser mode**: extracts embedded JPEG thumbnails/previews from RAW containers (`CR2`, `CR3`, `NEF`, `ARW`, `RAF`, `DNG`, `ORF`, `RW2`, etc.) asynchronously in parallel batches (~1–5 ms per RAW instead of decoding full sensor data).
  - **Edit mode**: immediately displays the embedded JPEG preview on open while `rawler::imgop::develop::RawDevelop` runs full scene-referred linear `f32` development (omitting `ProcessingStep::SRgb`) on a background thread.
  - **Interactive editing (`src/edits.rs`)**: runs Exposure, Contrast, Highlights, Shadows, Temperature, Tint, Vibrance, and Saturation in linear light across a cached working proxy (`≤ 2048px` longest edge) using `rayon` + sRGB LUTs, writing BGRA directly for GPUI's `RenderImage` (~9.8 ms for a 2.8 MP proxy with all sliders active).
- **Greycard-style JSON sidecars**: edits persist automatically alongside photos as `<filename>.edits.json`.

## Running

```bash
# Launch with the folder picker
cargo run --release

# Launch directly on a folder of RAW/JPEG photos
cargo run --release -- /path/to/your/raw/photos

# Launch with built-in synthetic demo photos
cargo run --release -- --demo
```

## Keyboard Shortcuts

| Key | Action |
|---|---|
| `O` | Open photo folder |
| `G` / `Esc` | Switch to Browser (Grid) mode |
| `D` / `Enter` | Open selected photo in Edit mode |
| `←` / `→` | Previous / Next photo |
| `\` | Toggle Before / After (Original) |
| `R` | Reset edits |
| `E` | Export full-resolution JPEG |
| Double-click slider | Reset single adjustment to `0` |
