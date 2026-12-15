# Aagedal Photo Agent (Rust)

Cross-platform (macOS & Linux) pure-Rust photojournalism browser, IPTC/XMP metadata manager, face recognition tagger, and non-destructive RAW/JXL editor built with **GPUI 0.3**, **`rawler` 0.8**, and **`jxl-oxide`**.

## Key Features

- **Unified macOS-Style Toolbar, Native Menu Bar & Workspace Chrome (`src/ui/icons.rs`, `src/main.rs`)**:
  - Transparent titlebar with integrated traffic lights and draggable unified 52px toolbar featuring a crisp **View Mode Segmented Controller** (distinct icons for Browser Grid, Loupe Preview, Side-by-Side Compare, and Edit / Develop), Aspect/Framing & Display Options dropdown, **Multi-Select Color Label + Vector Star Filter pill** (including Unlabeled `○`), Metadata/Quick Filter dropdown, Sort Direction + Sort Field dropdown (`Name`, `Date Added`, `Date Captured`, `Rating`, `File Size`, `Similarity`), and Search capsule.
  - Full native application menu bar (`Aagedal Photo Agent | File | Edit | View | Rating & Label | Metadata | Upload | Window | Help`) and persistent workspace preferences (`settings.json`).
  - Left sidebar with **Favorites** (expanding active folder's subfolders inline), **Locations** (Home + mounted volumes/SD cards), a dedicated **Activity** monitor & background task log footer, and a dedicated **Scopes & EXIF** toggle with square 1:1 Waveform/Parade/Vectorscope/Histogram display.
  - Continuous draggable **Thumbnail Size Slider** in the bottom bar + circular Uploaded (blue ✓), Metadata (orange ≡), and Edited (purple ✳) status badges on grid thumbnails.
- **Photo Ingest & Upload Delivery (`src/ingest.rs`, `src/upload.rs`)**:
  - **Ingest / Import (`Cmd/Ctrl+Shift+I`)**: One-click mounted SD card / volume discovery (`DCIM/...`), SHA-256 checksum verification, optional **Secondary Backup (Dual-Copy)** root, variable-based dated subfolders (`{date:YYYY-MM-DD}_{event}`), rename-on-ingest with live filename preview, duplicate skipping, `.xmp` sidecar sync, and automatic Metadata Template stamping.
  - **Upload & Delivery Queue (`U` / `Cmd/Ctrl+U`)**: Manage reusable **Local/NAS Hotfolder**, **FTP**, **FTPS (TLS)**, and **SFTP** delivery destinations; **Test Connection** before delivering; toggleable password masking / `$ENV_VAR` credentials; optionally render through your active Export Preset before uploading; check missing editorial IPTC fields; and inspect/manage `.apa_uploaded.json` delivery history per folder.
- **Pure-Rust Metadata Engine (`src/metadata/`)** — inspired by `SwiftMediaMetadata`, zero C/ExifTool dependencies:
  - **JPEG**: Lossless atomic segment rewriting embedding synchronized **XMP (APP1)** + **IPTC-IIM UTF-8 (APP13 `8BIM 0x0404`)** with explicit `1:90` UTF-8 `CodedCharacterSet` (`ESC % G`) for Nordic & international characters, while leaving EXIF, ICC profiles, and compressed scan data untouched.
  - **PNG**: Lossless embedded XMP via `iTXt` (`XML:com.adobe.xmp`).
  - **RAW & JXL** (`CR2`, `CR3`, `NEF`, `ARW`, `RAF`, `DNG`, `ORF`, `RW2`, `JXL`, etc.): Standards-compliant `<stem>.xmp` sidecar files (never modifying proprietary RAW sensor data).
  - Full **IPTC Core + IPTC Extension + XMP** coverage: Headline, Description, Keywords (`dc:subject`), Person Shown (`Iptc4xmpExt:PersonInImage`), Creators (`dc:creator`), Copyright, Rights Usage Terms, Credit, Source, Creator Contact Info, Location Created, Location Shown, IPTC NewsCodes `DigitalSourceType`, Star Ratings (`xmp:Rating`), Color Labels (`xmp:Label`), GPS, and non-destructive edit state (`apa:` namespace).
- **Metadata Variables, Structured Keywords & Batch Templates (`src/templates.rs`)**:
  - Multi-select batch metadata editing (`Click`, `Cmd/Ctrl+Click`, `Shift+Click`, `Cmd/Ctrl+A`).
  - Dynamic variable interpolation: `{dateCaptured:YYYY-MM-DD}`, `{dateCreated:YYYYMMDD}`, `{date:DD.MM.YYYY}`, `{persons}`, `{personsLeftToRight}`, `{city}`, `{country}`, `{sublocation}`, `{camera}`, `{lens}`, `{focalLength}`, `{aperture}`, `{shutter}`, `{iso}`, `{filename}`, `{folder}`, `{seq:3}`, plus persistent custom user variables (`{event}`, `{agency}`, `{venue}`, ...).
  - Reusable Metadata Templates with `Cmd/Ctrl + 1–9` rapid-apply hotkeys, plus a customizable **Structured Keyword Tree** (`Shift+K`) stored in your OS config directory (`~/.config/aagedal-photo-agent/` on Linux, `~/Library/Application Support/aagedal-photo-agent/` on macOS).
  - **Batch Metadata Tools (`Cmd/Ctrl+Shift+H`, `src/metadata_tools.rs`)**: Batch **Find & Replace** (case-sensitive, whole-word, regex, per-field scope, live Before → After diff preview) and **Date / Time Shift** (camera clock & timezone sync across ISO 8601 / EXIF timestamps) persisted directly to IPTC + XMP.
- **Batch Rename with Linked Sidecar & RAW+JPEG Pair Sync (`src/rename.rs`)**:
  - Reusable rename recipes using `{variable}` patterns, find-and-replace, case transforms (`Keep`/`lower`/`UPPER`/`Title`), starting sequence numbers, and live Before → After preview (`F2` / `Cmd/Ctrl+Shift+R`).
  - Two-phase atomic renaming with automatic rollback prevents cyclic collisions and automatically keeps `.xmp` sidecars, `.edits.json`, and linked RAW+JPEG pairs in sync.
- **Cross-Platform Face Recognition, Full Face Groups View & Left-to-Right Tagging (`src/faces.rs`)**:
  - Native **Apple Vision** (`VNDetectFaceRectanglesRequest`) face detection on macOS (Neural Engine accelerated, near-zero false positives) with a hardened pure-Rust structural fallback on Linux, plus clustering, avatar cropping, inline person naming (with automatic merge on matching names), cluster filtering, `.face_data/faces.json` persistence, and 1-click **Apply L→R** to write recognized people into `Person Shown` in left-to-right order.
  - **Face Groups View (`Shift+F` / toolbar Face mode / double-click any face group)**: Dedicated full-workspace view mode showing all face groups (`All`, `Named`, `Unnamed`, `Hidden`) plus a per-group detail workspace with every individual cropped face detection, multi-select **Split Out**, **Move To…**, **Merge Group Into…**, **★ Set as Key Face**, **Open in Loupe**, **Delete Detection / Delete Group**, and 1-click Team Roster naming.
- **Team Manager & Assignment Rosters (`src/teams.rs`)**:
  - Manage reusable sports/editorial teams and rosters (`Shift+T` / `Metadata → Team Manager & Rosters...`), persisted in `teams.json`, with **Active Assignment Team** starring, quick member entry, **Bulk Roster Import** (TSV / CSV / space-separated / Photo Mechanic format), **Copy TSV** export, and 1-click **Apply Organisation & Keywords**.
  - Integrated across the app: type jersey numbers or short codes (`9`, `#9`, `nor9`) directly in **Person Shown** or **Face Rename**, pick from live roster autocomplete chips, or expand Photo Mechanic-style `\nor9\` inline codes in captions/headlines with `Cmd/Ctrl+Shift+S`.
- **Fast Photojournalism Culling & Visual Similarity Sorting (`Browser`, `Loupe`, `Compare`, `src/similarity.rs`)**:
  - **Browser Grid**: Quick filters (`All`, `RAW`, `Edited`, `No Caption`), star/color/face/text filtering, local pixel-based **Visual Similarity Sorting (`Shift+V` / `≈ Similar`)** with live similarity percentage badges (`REF` / `94%`), grid-aware arrow navigation, and `S`/`M`/`L` thumbnail sizing.
  - **Loupe Full-Screen Preview (`Space`)**: Adjacent-photo background prefetching, zoom (`Fit` ↔ `100%`–`400%`) with drag-to-pan, toggleable Info HUD (`I`), face bounding box overlay (`F`), and Photo Mechanic-style **Auto-Advance** (`Shift+A`).
  - **Side-by-Side Compare (`C`)**: Pin a Select photo on the left while flipping Candidates on the right (`←`/`→`), swap (`Tab`), and inspect with synced zoom.
  - **Safe Reversible Trash & Folder Trash Manager (`src/trash.rs`)**: Press `X` / `Backspace` to move rejected photo(s) + sidecars into `<folder>/.apa_trash/`, restore immediately with `Cmd/Ctrl+Z`, or open the persistent **Folder Trash** drawer from the sidebar / `File` menu to inspect, selectively restore, restore all, or safely empty `.apa_trash/` across sessions.
- **Non-Destructive RAW / JXL Editing, Redact Anonymizer & Export Studio (`src/edits.rs`, `src/export.rs`, `src/decoder.rs`)** (no gen-AI):
  - Fast embedded RAW preview culling + scene-referred linear `f32` development via `rawler`.
  - Color (Temperature, Tint, Saturation, Vibrance, Density), Exposure (Exposure, Contrast, Highlights, Shadows, Whites, Blacks), Detail (Sharpness, Clarity, Dehaze), 5-point RGB Tone Curve, **Auto Tone (`A`)**, **Non-Destructive Crop** (`Full`, `3:2`, `4:3`, `16:9`, `1:1`, `4:5`, `2:3`), 90° rotation (`[`/`]`), per-photo **Undo/Redo**, and **Copy/Paste Edits** — all persisted right in the photo's XMP.
  - **Non-Destructive Redact / Anonymizer**: Draw custom **Mosaic**, **Blur**, or **Blackout** regions directly on the Edit canvas or 1-click **Redact Unnamed Faces / All Faces** from face detections — stored non-destructively in `apa:Redactions` XMP and baked cleanly into exports.
  - Live **RGB Waveform**, **RGB Parade**, and **Histogram** scopes + full technical EXIF readout in the left sidebar.
  - **Export Studio (`E` / `Cmd/Ctrl+E`)**: Reusable export presets (`Wire Agency JPEG`, `Web / Social`, `Client Proof (Watermark)`, `Full-Res Archive (PNG)`), configurable **JPEG quality (75–100%) / PNG / TIFF**, max long-edge resize, `{variable}` filename templates, metadata embedding policy (`Full IPTC+XMP`, `Copyright Only`, `Strip All`), pre-delivery **Required-Fields Check** warning, optional pure-Rust **Text Watermark**, parallel Rayon batch export, plus **Metadata CSV** reports and self-contained **HTML Contact Sheets**.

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
| `Cmd/Ctrl + Alt + C` | Copy selected image file path(s) to clipboard (also in Right-Click menu) |
| `M` / `K` / `P` | Focus Headline / Add Keyword / Add Person input |
| `Tab` / `Shift + Tab` | Move to next / previous field in Metadata Inspector |
| `/` or `Cmd/Ctrl + F` | Focus metadata search bar |
| `T` / `V` / `Shift + K` / `Shift + T` | Toggle Templates / `{ }` Variables / Structured Keywords / Team Manager drawer |
| `Cmd/Ctrl + Shift + H` | Open Batch Find & Replace / Shift Date & Time drawer |
| `Cmd/Ctrl + T` | Open Quick-Apply Metadata Template palette (filter & Enter to apply) |
| `Control + 1`–`9` | Apply metadata template explicitly assigned to shortcut slot `⌃1`–`⌃9` |
| `F2` / `Cmd/Ctrl + Shift + R` | Open Batch Rename drawer (syncs XMP sidecars & RAW+JPEG pairs) |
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
| `E` / `Cmd/Ctrl + E` | Open Export Studio drawer (presets, resize, quality, watermark) |
| `Cmd/Ctrl + Shift + E` | Quick Export selected photo(s) with active preset |
| `Cmd/Ctrl + Shift + I` | Open Photo Ingest / Import drawer (SD cards & folders) |
| `U` / `Cmd/Ctrl + U` | Open Upload & Delivery Queue (Local / FTP / FTPS / SFTP) |

### Workspace & Panels
| Key | Action |
|---|---|
| `B` / `Cmd/Ctrl + \` | Toggle Left Sidebar |
| `I` / `Cmd/Ctrl + I` | Toggle Info HUD (Loupe/Compare) or Right Inspector |
| `F` / `Shift + F` | Toggle Face Bar (Browser) or Face Bounding Boxes (Loupe) / Open Expanded Face Group View |
| `W` | Cycle Scopes (Waveform → Parade → Histogram) |
| `S` / `Shift + S` / `Shift + V` | Cycle Sort field / Reverse sort order / Sort by Visual Similarity |
| `O` / `Cmd/Ctrl + R` | Open photo folder / Refresh current folder |
| `?` or `H` | Toggle in-app Keyboard Shortcuts Cheatsheet |
