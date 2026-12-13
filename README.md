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
- **Fast Photojournalism Culling Views (`Browser`, `Loupe`, `Compare`)**:
  - **Browser Grid**: Quick filters (`All`, `RAW`, `Edited`, `No Caption`), star/color/face/text filtering, grid-aware arrow navigation, and `S`/`M`/`L` thumbnail sizing.
  - **Loupe Full-Screen Preview (`Space`)**: Adjacent-photo background prefetching, zoom (`Fit` ↔ `100%`–`400%`) with drag-to-pan, toggleable Info HUD (`I`), face bounding box overlay (`F`), and Photo Mechanic-style **Auto-Advance** (`Shift+A`).
  - **Side-by-Side Compare (`C`)**: Pin a Select photo on the left while flipping Candidates on the right (`←`/`→`), swap (`Tab`), and inspect with synced zoom.
  - **Safe Reversible Trash (`src/trash.rs`)**: Press `X` / `Backspace` to move rejected photo(s) + sidecars into `<folder>/.apa_trash/`, and `Cmd/Ctrl+Z` to restore immediately.
- **Non-Destructive RAW / JXL / JPEG Editing & Live Scopes (`src/edits.rs`, `src/decoder.rs`)** (no gen-AI):
  - Fast embedded RAW preview culling + scene-referred linear `f32` development via `rawler`.
  - Color (Temperature, Tint, Saturation, Vibrance, Density), Exposure (Exposure, Contrast, Highlights, Shadows, Whites, Blacks), Detail (Sharpness, Clarity, Dehaze), 5-point RGB Tone Curve, **Auto Tone (`A`)**, **Non-Destructive Crop** (`Full`, `3:2`, `4:3`, `16:9`, `1:1`, `4:5`, `2:3`), 90° rotation (`[`/`]`), per-photo **Undo/Redo**, and **Copy/Paste Edits** — all persisted right in the photo's XMP.
  - Live **RGB Waveform**, **RGB Parade**, and **Histogram** scopes + full technical EXIF readout in the left sidebar.
  - Single-photo and **parallel Batch Export** (Rayon) to full-resolution JPEG/PNG with resolved IPTC + XMP embedded.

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

Press `?` or `H` inside the app at any time to open the interactive Keyboard Shortcuts Cheatsheet.

### Views & Navigation
| Key | Action |
|---|---|
| `Space` | Toggle Loupe full-screen preview |
| `D` / `Enter` | Open selected photo in Edit mode |
| `C` | Toggle Side-by-Side Compare mode |
| `G` / `Esc` | Return to Browser grid (or close modal / drawer / zoom) |
| `←` `→` `↑` `↓` | Navigate photos (grid-aware rows in Browser) |
| `Shift + Arrows` | Extend multi-selection in Browser |
| `Home` / `End` | Jump to first / last photo |
| `Tab` (Compare) | Swap pinned Select and Candidate |

### Culling, Ratings, Labels & Trash
| Key | Action |
|---|---|
| `0`–`5` | Set star rating (`0` clears; saves to XMP) |
| `6`–`9` | Set color label (Red / Yellow / Green / Blue) |
| `Shift + 6`–`9` / `0` | Extended labels (Orange / Cyan / Purple / Pink) / Clear label |
| `Shift + A` | Toggle Auto-Advance after rating or labeling |
| `X` / `Backspace` | Move selected photo(s) to reversible `.apa_trash/` |
| `Cmd/Ctrl + Z` | Undo Trash restore (Browser/Loupe) or Undo Edit (Edit mode) |
| `Alt + 0`–`5` / `6`–`9` | Quick-filter by minimum stars or color label |
| `Alt + X` | Clear all active filters |

### Metadata, Variables & Templates
| Key | Action |
|---|---|
| `Cmd/Ctrl + S` | Save IPTC/XMP metadata (or edits in Edit mode) |
| `Cmd/Ctrl + Shift + S` | Save & Expand `{variables}` across selected photos |
| `Cmd/Ctrl + C` / `V` | Copy / Paste IPTC metadata |
| `M` / `K` / `P` | Focus Headline / Add Keyword / Add Person input |
| `Tab` / `Shift + Tab` | Move to next / previous field in Metadata Inspector |
| `/` or `Cmd/Ctrl + F` | Focus metadata search bar |
| `T` / `V` | Toggle Templates / `{ }` Variables drawer |
| `Cmd/Ctrl + A` / `D` | Select all visible / Deselect extra photos |

### Editing, Zoom & Export
| Key | Action |
|---|---|
| `[` / `]` | Rotate 90° CCW / CW (saves to XMP) |
| `\` | Toggle Before / After (Original) in Edit & Loupe modes |
| `A` (Edit) | Auto Tone (exposure, contrast, highlights, shadows, whites, blacks) |
| `R` (Edit) | Reset edits to default |
| `Cmd/Ctrl + Shift + C` / `V` | Copy / Paste Edit adjustments across selected photos |
| `Cmd/Ctrl + Shift + Z` | Redo Edit adjustment |
| `Z` / `+` / `-` | Toggle 100% Zoom / Zoom in-out (or Grid thumbnail size in Browser) |
| `E` / `Cmd/Ctrl + E` | Export full-resolution JPEG (or Batch Export when 2+ selected) |

### Workspace & Panels
| Key | Action |
|---|---|
| `B` / `Cmd/Ctrl + \` | Toggle Left Sidebar |
| `I` / `Cmd/Ctrl + I` | Toggle Info HUD (Loupe/Compare) or Right Inspector |
| `F` | Toggle Face Bar (Browser) or Face Bounding Boxes (Loupe) |
| `W` | Cycle Scopes (Waveform → Parade → Histogram) |
| `S` / `Shift + S` | Cycle Sort field / Reverse sort direction |
| `O` / `Cmd/Ctrl + R` | Open photo folder / Refresh current folder |
| `?` or `H` | Toggle in-app Keyboard Shortcuts Cheatsheet |
