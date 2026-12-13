# Aagedal Photo Agent (Rust)

Cross-platform (macOS & Linux) pure-Rust photojournalism browser, IPTC/XMP metadata manager, face recognition tagger, and non-destructive RAW/JXL editor built with **GPUI 0.3**, **`rawler` 0.8**, and **`jxl-oxide`**.

## Key Features

- **Pure-Rust Metadata Engine (`src/metadata/`)** — inspired by `SwiftMediaMetadata`, zero C/ExifTool dependencies:
  - **JPEG**: Lossless atomic segment rewriting embedding synchronized **XMP (APP1)** + **IPTC-IIM UTF-8 (APP13 `8BIM 0x0404`)** with explicit `1:90` UTF-8 `CodedCharacterSet` (`ESC % G`) for Nordic & international characters, while leaving EXIF, ICC profiles, and compressed scan data untouched.
  - **PNG**: Lossless embedded XMP via `iTXt` (`XML:com.adobe.xmp`).
  - **RAW & JXL** (`CR2`, `CR3`, `NEF`, `ARW`, `RAF`, `DNG`, `ORF`, `RW2`, `JXL`, etc.): Standards-compliant `<stem>.xmp` sidecar files (never modifying proprietary RAW sensor data).
  - Full **IPTC Core + IPTC Extension + XMP** coverage: Headline, Description, Keywords (`dc:subject`), Person Shown (`Iptc4xmpExt:PersonInImage`), Creators (`dc:creator`), Copyright, Rights Usage Terms, Credit, Source, Creator Contact Info, Location Created, Location Shown, IPTC NewsCodes `DigitalSourceType`, Star Ratings (`xmp:Rating`), Color Labels (`xmp:Label`), GPS, and non-destructive edit state (`apa:` namespace).
- **Metadata Variables & Batch Templates (`src/templates.rs`)**:
  - Multi-select batch metadata editing (`Click`, `Cmd/Ctrl+Click`, `Shift+Click`, `Cmd/Ctrl+A`).
  - Dynamic variable interpolation: `{dateCaptured:YYYY-MM-DD}`, `{dateCreated:YYYYMMDD}`, `{date:DD.MM.YYYY}`, `{persons}`, `{personsLeftToRight}`, `{city}`, `{country}`, `{sublocation}`, `{camera}`, `{lens}`, `{focalLength}`, `{aperture}`, `{shutter}`, `{iso}`, `{filename}`, `{folder}`, `{seq:3}`, plus persistent custom user variables (`{event}`, `{agency}`, `{venue}`, ...).
  - Reusable Metadata Templates stored in your OS config directory (`~/.config/aagedal-photo-agent/` on Linux, `~/Library/Application Support/aagedal-photo-agent/` on macOS).
- **Cross-Platform Face Recognition & Left-to-Right Tagging (`src/faces.rs`)**:
  - Pure-Rust face detection, clustering, avatar cropping, inline person naming (with automatic merge on matching names), cluster filtering, `.face_data/faces.json` persistence, and 1-click **Apply L→R** to write recognized people into `Person Shown` in left-to-right order.
- **Non-Destructive RAW / JXL / JPEG Editing & Live Scopes (`src/edits.rs`, `src/decoder.rs`)** (no gen-AI):
  - Fast embedded RAW preview culling + scene-referred linear `f32` development via `rawler`.
  - Color (Temperature, Tint, Saturation, Vibrance, Density), Exposure (Exposure, Contrast, Highlights, Shadows, Whites, Blacks), Detail (Sharpness, Clarity, Dehaze), 5-point RGB Tone Curve, and 90° rotation — persisted right in the photo's XMP.
  - Live **RGB Waveform**, **RGB Parade**, and **Histogram** scopes + full technical EXIF readout in the left sidebar.
  - Full-resolution JPEG/PNG export with resolved IPTC + XMP embedded.

## Running

```bash
# Launch with the folder picker
cargo run --release

# Launch directly on a folder of RAW/JPEG/JXL photos
cargo run --release -- /path/to/your/photos

# Launch with built-in demo assignment photos (with seeded IPTC/XMP)
cargo run --release -- --demo
```

## Keyboard Shortcuts

| Key | Action |
|---|---|
| `0`–`5` | Set star rating on selected photo(s) (saves to XMP) |
| `6`–`9` | Set color label (Red / Yellow / Green / Blue) on selected photo(s) |
| `Cmd/Ctrl + A` | Select all visible photos |
| `Cmd/Ctrl + S` | Save IPTC/XMP metadata (or edits in Edit mode) |
| `O` | Open photo folder |
| `D` / `Enter` | Open selected photo in Edit mode |
| `G` / `Esc` | Return to Browser grid (or close drawer/input) |
| `←` / `→` | Previous / Next photo |
| `\` | Toggle Before / After (Original) in Edit mode |
| `R` | Reset edits in Edit mode |
| `E` | Export full-resolution JPEG with embedded IPTC + XMP |
