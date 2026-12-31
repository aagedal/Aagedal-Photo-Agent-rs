# Gap analysis: UI structure, menus and keyboard shortcuts (SwiftUI 8fce56c6 → Rust)

**Goal.** A transparent upgrade: someone coming from the Mac app should find the same kinds of buttons in the same places, press the same shortcuts and get the same result. UI polish and faster backends are fine as long as the overall structure stays and nothing feels slower or thinner.

**Repositories**
- Reference: the SwiftUI repo (`Aagedal-Photo-Agent`) at `main` 8fce56c6.
- Rust: this repo at `c5d481c` (adds `src/swift_defaults.rs`, which reads and writes the SwiftUI UserDefaults domain).

**Path conventions.** SwiftUI paths are relative to `Aagedal Photo Agent/`. Rust paths are relative to the worktree root. Line numbers are as of the commits above.

**Abbreviations**

| Abbreviation | File |
|---|---|
| APP | `Aagedal_Photo_AgentApp.swift` (scenes and `.commands`) |
| KSP | `Models/KeyboardShortcutProfile.swift` (profile, presets, reserved chords, caption-advance registry) |
| KUP | `Models/KeyboardShortcutUserPreset.swift` |
| CV | `ContentView.swift` |
| TCV | `Views/Browser/ThumbnailCollectionView.swift` |
| FSV | `Views/FullScreen/FullScreenImageView.swift` (`FullScreenWindow: NSPanel`) |
| CWS | `Views/Comparison/ComparisonWorkspaceView.swift` |
| EWV | `Views/Edit/EditWorkspaceView.swift` |
| CWV | `Views/Metadata/CaptionWorkspaceView.swift` |
| SV | `Views/Settings/SettingsView.swift` |
| r:sc | `src/shortcuts.rs` |
| r:in | `src/app/input.rs` |
| r:ti | `src/ui/text_input.rs` |
| r:main | `src/main.rs` |
| r:ch | `src/app/ui_chrome.rs` |
| r:sw | `src/settings_window/mod.rs` |

**Related reports.** Three items already have full specs elsewhere and are only cross-referenced here: ⌃⇧P People-Only Copy Previous is [gap-metadata.md](gap-metadata.md) **M9**; caption face insert with ⌃⌥1–9 / ⌥1–9 is **M10**; face-review and jersey-review keys are in [gap-faces.md](gap-faces.md) and [gap-sports.md](gap-sports.md).

**Status tags used in the tables**

| Tag | Meaning |
|---|---|
| `OK` | Same chord, same behaviour (small visual differences allowed) |
| `MISSING` | Rust has no equivalent command, or the command exists but has no key |
| `BINDING` | Rust has the command on a different chord |
| `BEHAVIOUR` | Same chord, similar intent, but the result differs in a way a user will notice |
| `CONFLICT` | Same chord does something unrelated in Rust; a Mac user's muscle memory triggers the wrong action |
| `CTRL-FOLD` | Broken because Rust treats Control as Command (§2) |
| `RUST-ONLY` | Rust addition with no SwiftUI counterpart; fine unless it collides |

---

## 0. Summary

1. **The modifier model is wrong on every platform** (§2). Rust sets `primary = platform || control` (r:in:1016, plus five other sites). On macOS this breaks all 25+ SwiftUI ⌃ and ⌃⌥ shortcuts. It also makes ⌃Q quit, ⌃S save, ⌃E open Develop *while typing*, and ⌃⌘S save metadata instead of toggling the sidebar. Profile chords recorded with ⌃ never match on macOS. On Linux and Windows, every profile-managed Ctrl chord fails to match, so Ctrl+W, Ctrl+Shift+A and Ctrl+Alt+T do nothing there today.
2. **Destructive keys differ.**
   - Bare **X** is the *Trash colour label* in SwiftUI. In Rust it **moves the file to `.apa_trash`**.
   - Bare **⌫** does nothing in the SwiftUI grid but trashes in Rust.
   - Bare **R** in Develop resets all edits in Rust; it does nothing in SwiftUI.
   - Analysis, Planning and Deliver in SwiftUI suppress culling commands on the hidden selection. Rust trashes there too, except for Planning's ⌫ confirmation.
3. **About 20 Command-chord conflicts.** These are where the same ⌘ chord does something unrelated:
   - ⌘S export vs save metadata; ⇧⌘S; ⌘D Duplicate vs Deselect Others.
   - ⌘R Rotate vs Refresh; ⇧⌘R Rotate Left vs Rename.
   - ⇧⌘P Process All vs Copy Previous; ⌘I Raw Metadata vs Inspector; ⌥⌘C Copy IPTC vs Copy Path.
   - ⇧⌘F Clean Feed vs Expanded Faces; ⌘1–8 labels vs templates; ⌘F Full Screen vs search.
   - Develop ⌘C/⌘V/⌥V.
   - On top of those, more than 20 SwiftUI chords have no Rust binding at all (⌘B/⌘N, tab cycling, scopes, HDR, ⌘J, ⇧⌘W, ⌥⌘S, ⌥⌘V, ⇧⌘U, ⌥⌘K and others).
4. **The shortcut profile is a different model.**
   - SwiftUI has 70 commands, two slots each, three built-in presets plus user presets, stored in UserDefaults `keyboardShortcutProfile.v1`, shared through `.apkeys`.
   - Rust has 27 overridable ids in `shortcuts.json` with a different `.apkeys` schema.
   - Importing a SwiftUI `.apkeys` file in Rust silently loads the default bindings under the file's name.
   - None of the Rust menus show key equivalents except Quit and Settings.
5. **The menu bar is a different tree.** SwiftUI has File, Edit, View, Rating & Label, Metadata, Upload and Help, and is command-oriented. Rust's menu is closer to a feature index: Delivery instead of Upload, many drawer openers, no Open Recent, no About or Check for Updates, and no Help content.
6. **The main window mostly matches.** The six text workspace tabs, the filter and sort toolbar, the sidebar sections, the right metadata column and the Develop right pane all line up. Structural gaps:
   - Metadata Review mode is missing.
   - Full Screen is an in-window loupe rather than a separate panel, and opening it collapses a multi-selection.
   - Clean Feed is a regular window opened from Develop, not a display picker in the View menu.
   - Keyboard Shortcuts, Structured Keywords and What's New are modals or drawers instead of windows.
   - Settings has 11 flat tabs instead of five groups with 24 sections and search.
   - Activity is an inline log instead of a popover.
   - Most right-click menus are missing: folder tree, Planning missions and clips, Develop filmstrip, mask layers, face bar.

The work items are U1–U30 (§9). The recommended order (§10): first the modifier model and the destructive keys (P0, all binding fixes), then the profile model, then menus, then structural items.

---

## 1. Shortcut systems side by side

| Aspect | SwiftUI (KSP, KUP) | Rust (r:sc) |
|---|---|---|
| Modifier model | `KeyboardShortcutModifiers` OptionSet: command=1, option=2, control=4, shift=8. Exact match. | `ShortcutModifiers{primary, control, shift, alt}` (r:sc:24). At runtime `primary = platform \|\| control` (r:in:1016). |
| Chord | `{key, modifiers}`. Named keys: left right up down home end pageup pagedown f1–f12 delete forwarddelete return escape space tab. | `KeyChord{key, primary, control, shift, alt}`. `matches` (r:sc:169) requires `primary` and `control` to be exactly equal. |
| Commands | 70 `KeyboardShortcutCommand`s, each with up to 2 chords (primary and alternate). | `resolve_shortcut` (r:sc:951) is hard-coded. `ShortcutProfile` overrides 27 ids (`command_id_to_action`, r:sc:423); the editor lists 24 (`CUSTOMIZABLE_COMMANDS`, r:sc:675). |
| Presets | Photo Agent, Photo Mechanic-like, Bridge-like (built in), plus named user presets. | PhotoAgent, PhotoMechanic, AdobeBridge, Custom. |
| Storage | UserDefaults `keyboardShortcutProfile.v1`, schema 3: `{activePresetName, current:{cmd:[chords]}, presets}`. | `app_config_dir()/shortcuts.json`, version 1. |
| Exchange file | `.apkeys` = `{format:"com.aagedal.photoagent.keyboard-preset", version:1, name, shortcuts:{commandRawValue:[{key, modifiers:Int}]}}`. | `.apkeys` = serde `ShortcutProfile` `{version, preset, name, bindings:{id:{primary, alternate}}}`. Struct-level `#[serde(default)]` (r:sc:237) means a SwiftUI file deserializes to the defaults under the SwiftUI `name`, **with no error shown**. |
| Reserved chords | Explicit list, enforced by the recorder (see §1.1). | None; the recorder accepts anything. |
| Caption advance | Separate registry `captionAdvanceShortcuts.v1`: Save & Next ⌃↩, Write & Next ⌃⌥↩. Allowed: ⌃↩, ⌃⌥↩, ⌘⌥↩, ⇧⌘↩. | Hard-coded in r:ti: ⌘↩ (or ⌃↩ via folding) gives `SubmitAndNext{expand_vars: shift}`. No Write & Next. |
| Editor | Separate window "Keyboard Shortcuts" (⌥⌘K, 1060×840): command list by category, two slots, conflict display, preset management, import and export. | Settings › Shortcuts tab: interactive ANSI/ISO keyboard map, 24 custom bindings, preset and `.apkeys` section, ⌃1–9 template list. The app menu "Keyboard Shortcuts..." opens a read-only cheatsheet (`SHORTCUT_GROUPS`, r:sc:1232). |
| Menu key equivalents | Every menu item shows its profile chord when the chord is representable (⌘-based for culling). | Only `cmd-q` and `cmd-,` are bound (r:main:290–297), so no other menu item shows a key. |

### 1.1 SwiftUI reserved chords (KSP)

The recorder refuses these, so no SwiftUI user can have them bound. Rust should refuse them too, and should not use them for defaults.

- **Bare keys:** Return, Space (Full Screen and pan), Tab, Escape.
- **Navigation keys:** bare, with ⌃ (Spaces), or with any single modifier other than ⌃ (text navigation).
- **Delete keys:** delete and forwarddelete, bare or with ⌥.
- **Function keys:** ⌃F1–F8; ⌘F5 and ⌘⌥F5 (VoiceOver); bare F11.
- **⌘ chords:** ⌘Q; ⌘A C X V Z W H M F , `.
- **Other system chords:**
  - ⇧⌘Z; ⇧⌘V (Develop paste with crop); ⇧⌘3/4/5 (screenshots); ⌘? (Help).
  - ⌘⌥W H M D K; ⌃⌘F; ⌃⌘Q.
  - **⌃ + any letter** (Cocoa text editing).
- **Workspace gestures:** bare c j b z m d h f e.
- **Specific option chords:** ⌥S (Full Screen scaling) and ⌥M (embedded/XMP reference toggle).

---

## 2. Control is folded into Command

### 2.1 Where

| Site | Code |
|---|---|
| r:in:1016 | `primary: modifiers.platform \|\| modifiers.control` (main key handler) |
| r:ti:332 | `let cmd = platform \|\| control` (every text field) |
| `src/app/clean_feed.rs:36` | same |
| `src/app/detached_scope.rs:170` | same |
| `src/app/known_people_window.rs:69` | same |
| r:sw:1167 and r:sw:1188 | Settings window keys, and the shortcut recorder (`primary_mod = control \|\| platform`) |

### 2.2 What breaks on macOS

Every SwiftUI chord that contains ⌃, and every system or Cocoa ⌃ binding:

| SwiftUI chord | SwiftUI action | What Rust does on macOS | Tag |
|---|---|---|---|
| ⌃1–⌃9 | Apply Template 1–9 | Template slot. Works, because r:sc:985 checks `mods.control` before the folded `primary` branch. | `OK` |
| ⌃⌥1 / 2 / 3 / 4 | Waveform / Parade / Vectorscope / Gamut scope | Becomes ⌘⌥digit, which has no handler | `CTRL-FOLD` `MISSING` |
| ⌃⌥G | Toggle Gamut Clipping | ⌘⌥G, no handler | `CTRL-FOLD` `MISSING` |
| ⌃⌥H | Toggle HDR | ⌘⌥H, no handler | `CTRL-FOLD` `MISSING` |
| ⌃⌥⌫ | Remove or Reset Selected Edit Layer | ⌘⌥⌫, no handler | `CTRL-FOLD` `MISSING` |
| ⌃↩ | Caption Save & Next | `SubmitAndNext` (works by accident: ⌘↩ does the same) | `OK` |
| ⌃⌥↩ | Caption Write & Next (save to disk, then advance) | Same as ⌃↩: the ⌥ is ignored and nothing is written | `CTRL-FOLD` `BEHAVIOUR` |
| ⌃⇧P | People-Only Copy Previous (M9) | ⇧⌘P → full Copy Previous, **even while typing** (global block r:in:~1030) | `CTRL-FOLD` `CONFLICT` |
| ⌃⌥1–9 | Insert face N into caption (M10) | ⌘⌥digit, no handler | `CTRL-FOLD` `MISSING` |
| ⌃⌘F | Enter Full Screen (system) | ⌘F → focus search | `CTRL-FOLD` `CONFLICT` |
| ⌃⌘S | Show/Hide Sidebar (system) | ⌘S → **save metadata** | `CTRL-FOLD` `CONFLICT` |
| ⌃Q | (nothing) | **Quit**, through the global block | `CTRL-FOLD` |
| ⌃, | (nothing) | Opens Settings | `CTRL-FOLD` |
| ⌃A / ⌃E (in text) | Start / end of line | ⌃A selects all. **⌃E opens Develop, even while typing** (global block). | `CTRL-FOLD` `CONFLICT` |
| ⌃T / ⇧⌃T (in text) | Transpose characters | Opens the quick template palette or the template editor (global block) | `CTRL-FOLD` `CONFLICT` |
| ⌃S | (nothing) | Saves metadata (global block) | `CTRL-FOLD` |
| ⌃K / ⌃Y (in text) | Kill to end of line / yank | ⌃Y redoes; ⌃K does nothing | `CTRL-FOLD` |
| ⌃D / ⌃H (in text) | Forward delete / backspace | Outside text, ⌃D deselects others | `CTRL-FOLD` |
| ⌃F / ⌃B / ⌃N / ⌃P (in text) | Move by character or line | ⌃F focuses search; the others do nothing | `CTRL-FOLD` |
| ⌃O / ⌃V (in text) | Open line / page down | ⌃O opens the Open Folder dialog; ⌃V pastes | `CTRL-FOLD` |
| ⌃C / ⌃X / ⌃Z (in text) | (nothing in Cocoa) | Copy / cut / undo | `CTRL-FOLD` |
| ⌃G, ⌃I, ⌃R, ⌃U, ⌃W (outside text) | (nothing) | Organize, inspector, refresh, upload drawer, close tab | `CTRL-FOLD` |
| ⌃⌥C / ⌃⌥T / ⌃⌥E | (nothing) | Copy paths, new tab, quick export | `CTRL-FOLD` |

**The recorder bug (macOS).** The Settings recorder stores `primary = platform`, `control = control`, but at runtime `primary` is `platform || control`. A chord recorded as ⌃X is stored as `{primary:false, control:true}` and checked against `{primary:true, control:true}`. `KeyChord::matches` needs exact equality, so **a recorded ⌃ chord never fires**.

### 2.3 What breaks on Linux and Windows

Pressing Ctrl sets *both* `primary` (folded) and `control` at runtime. Default and recorded chords have `control:false`, so **no profile chord with Ctrl ever matches**. Because `resolve_shortcut_with_profile` (r:sc:922–949) skips the built-in fallback when an action is `managed_by_profile`, these do nothing at all: Ctrl+W (Close Tab), Ctrl+Shift+A (Auto Draft), Ctrl+Alt+T (New Tab), and every other profile-managed Ctrl default.

### 2.4 Proposed rule

1. **Store chords in SwiftUI's canonical form** `{command, option, control, shift}`, with SwiftUI's key names. Then `keyboardShortcutProfile.v1` and `.apkeys` are the same data on every platform (U4).
2. **Map physical keys to canonical modifiers per platform.** In one function, `canonical_modifiers(&Modifiers) -> KeyboardShortcutModifiers`, used by all six sites in §2.1 and by the recorder:

   | Physical key | macOS | Linux / Windows |
   |---|---|---|
   | ⌘ / Ctrl | command | command (Ctrl) |
   | ⌥ / Alt | option | option (Alt) |
   | ⌃ / Super (Win) | control | control (Super) |
   | ⇧ | shift | shift |

   **Never fold Control into Command on macOS.**
3. **Text fields on macOS** get Cocoa's ⌃ text bindings: ⌃A/E/B/F/N/P/D/H/K/Y/T/O. ⌘ chords keep clipboard and undo. While a text field owns input, ⌃+letter must not reach app commands, matching SwiftUI's reservation of ⌃+letter.
4. **Ship non-mac alternate defaults for SwiftUI's ⌃ defaults.** Super chords are OS-reserved on GNOME, KDE and Windows, so a straight mapping is unusable. A proposal follows; it is an open decision (§11), and each line is chosen to avoid the Ctrl (=command) chords already in use:

   | SwiftUI default | Proposed Linux / Windows alternate | Note |
   |---|---|---|
   | ⌃1–9 Apply Template | Ctrl+Shift+1–9 | ⇧⌘digits are unused in SwiftUI. Screenshot chords ⇧⌘3/4/5 are reserved on macOS only. |
   | ⌃⌥1–4 scopes | Ctrl+Alt+Shift+1–4 | Avoid Ctrl+Alt+digit: AltGr = Ctrl+Alt on Windows types characters on many layouts |
   | ⌃⌥G / ⌃⌥H | Ctrl+Alt+Shift+G / H | Same reason |
   | ⌃⌥⌫ remove layer | Ctrl+Shift+Backspace | Ctrl+Alt+Backspace kills X11 on some setups |
   | ⌃↩ Save & Next | Ctrl+Enter | Canonical ⌘↩ is free in SwiftUI |
   | ⌃⌥↩ Write & Next | Ctrl+Alt+Enter | Canonical ⌘⌥↩ is an allowed advance choice, so no collision with defaults |
   | ⌃⇧P People-Only Copy Previous | Ctrl+Alt+Shift+P | Ctrl+Shift+P is ⇧⌘P (Process Variables All) |
   | ⌃⌥1–9 face insert | Ctrl+Alt+Shift+1–9 (caption workspace only) | Overlaps scopes 1–4 only in name; they apply in different workspaces |

5. **Drive GPUI menus and `KeyBinding`s from the profile.** On profile change, call `cx.clear_key_bindings()`, then `cx.bind_keys(...)`, then `cx.set_menus(...)`, so menu items show the user's chords as SwiftUI's do (U5). Put a key context such as `"TextInput"` on the PhotoApp root when `active_input.is_some()`, and bind command chords with a context predicate that excludes it. This lets text fields keep their keys.

---

## 3. Shortcut tables by context

### 3.1 Menu-level and global commands (SwiftUI Photo Agent preset)

| SwiftUI command | SwiftUI default | Rust today | Tag |
|---|---|---|---|
| Open Folder | ⌘O | ⌘O open folder (also bare O) | `OK` |
| Import Photos | ⇧⌘I | ⇧⌘I ingest drawer | `OK` (a drawer, not a sheet; see §5) |
| Import from Web URL | — | Menu only | `OK` |
| Back Up Edited Files | — | Export drawer section | `OK` (structure differs) |
| Render Selected | ⌘S | ⌘S = save metadata; ⌥⌘E = quick export | `CONFLICT` |
| Advanced Export Selected | — | Export Studio (menu) | `OK` |
| Render All | ⇧⌘S | ⇧⌘S = save & expand variables | `CONFLICT` |
| Save as JPEG / Save as PNG | — | not found | `MISSING` |
| Rename | — | ⇧⌘R / F2 rename drawer | `RUST-ONLY` chords (⇧⌘R conflicts, below) |
| Duplicate | ⌘D | ⌘D = deselect others; Duplicate not found | `CONFLICT` `MISSING` |
| Open in Editor | ⌘E | ⌘E Develop (internal only; no external-editor setting) | `OK` / `BEHAVIOUR` when the user picked an external editor |
| Close Tab / Close Window | ⌘W | ⌘W closes a tab; does nothing on the last tab | `BEHAVIOUR` (SwiftUI closes the window, confirming if work is running) |
| Undo / Redo | ⌘Z / ⇧⌘Z (with Develop history titles) | ⌘Z / ⇧⌘Z / ⌘Y; no dynamic titles | `OK` |
| Move to Trash | ⌘⌫ | ⌘⌫ trash (moves to `.apa_trash`, not the macOS Trash) | `BEHAVIOUR` |
| Move Rejected to Folder | — | not found | `MISSING` |
| Rotate Right | ⌘R | ⌘R = refresh folder; rotate is bare ] | `CONFLICT` |
| Rotate Left | ⇧⌘R | ⇧⌘R = rename drawer; rotate is bare [ | `CONFLICT` |
| Add New Mask | ⌘J | — | `MISSING` |
| Remove or Reset Selected Edit Layer | ⌃⌥⌫ | — | `MISSING` `CTRL-FOLD` |
| Auto Draft | ⇧⌘A | ⇧⌘A (broken on Linux/Windows, §2.3) | `OK` (mac) |
| Reset All Edits | — | Menu; also **bare R in Develop** | `CONFLICT` (destructive bare key) |
| Remove All IPTC Metadata | — | not found | `MISSING` |
| Process Variables | ⌘P | Nearest is ⇧⌘S Save & Expand | `BINDING` |
| Process Variables in All Images | ⇧⌘P | ⇧⌘P = Copy Previous Photo Metadata | `CONFLICT` |
| Write All Pending Metadata | ⇧⌘W | — (⌘S saves the selection) | `MISSING` |
| Apply Template... (palette) | ⌘T | ⌘T quick template palette | `OK` |
| Apply Template 1–9 | ⌃1–9 | ⌃1–9; also ⌘1–9 positional | `OK` (⌘1–9 conflicts, see the culling table) |
| Variable Reference | ⌥V | Bare V variables drawer; ⌥V in Develop = Speed Edit | `BINDING` `CONFLICT` (Develop) |
| Show Raw Metadata | ⌘I | ⌘I = toggle inspector; raw metadata modal has no key | `CONFLICT` |
| Structured Keywords (window) | ⇧⌘K | ⇧K keywords drawer | `BINDING` |
| Render and Sign Selected | ⌥⌘S | — (C2PA exists in export) | `MISSING` |
| Copy IPTC Metadata | ⌥⌘C | ⌘C copy metadata; ⌥⌘C = copy image paths | `CONFLICT` |
| Paste IPTC Metadata | ⌥⌘V | ⌘V paste metadata | `BINDING` |
| Caption Workspace | ⇧⌘M | ⇧⌘M (also ⇧C) | `OK` |
| Previous / Next Image | ⌘B / ⌘N | — (arrows only) | `MISSING` |
| New Tab | ⌥⌘T | ⌥⌘T (broken on Linux/Windows) | `OK` (mac) |
| Show Next / Previous Tab | ⌥⌘N / ⌥⌘B | — | `MISSING` |
| Toggle HDR | ⌃⌥H | — (bare H in Develop = HDR headroom map, a different feature) | `MISSING` `CTRL-FOLD` |
| Nearest-Neighbor Scaling | — (menu toggle) | View ▸ Nearest-Neighbor Scaling (`imageScalingNearestNeighbor`, `src/app/image_scaling.rs`) | `OK` |
| Waveform / Parade / Vectorscope / Gamut | ⌃⌥1–4 | Bare W cycles scopes | `MISSING` `CTRL-FOLD` |
| Toggle Gamut Clipping | ⌃⌥G | — | `MISSING` `CTRL-FOLD` |
| Turn On/Off Clean Feed | ⇧⌘F | ⇧⌘F = expanded face groups | `CONFLICT` |
| Show/Hide Sidebar | ⌃⌘S (system) | ⌘\ and bare B | `BINDING` (⌃⌘S hits Save, §2.2) |
| Enter Full Screen (window) | ⌃⌘F (system) | ⌘F focus search | `CTRL-FOLD` `CONFLICT` |
| Upload Selected | ⌘U | ⌘U upload drawer | `OK` (drawer vs sheet) |
| Upload All | ⇧⌘U | — | `MISSING` |
| Keyboard Shortcuts… | ⌥⌘K | — (menu item opens a cheatsheet) | `MISSING` |
| Settings… | ⌘, | ⌘, | `OK` |
| Quit (with background-work warning and flush) | ⌘Q | ⌘Q (no background-work warning found; verify) | `OK` / `BEHAVIOUR` |
| Hide / Hide Others / Show All | ⌘H / ⌥⌘H / — | Not in the Rust app menu | `MISSING` (add `MenuItem::os_action` / system items) |
| Help: Feature Guide, Known Limitations, What's New | — | Help › Keyboard Shortcuts only | `MISSING` |

### 3.2 Culling: ratings and labels

| Preset | SwiftUI ratings | SwiftUI labels | Rust |
|---|---|---|---|
| Photo Agent | Bare 0–5 | Red 6, Yellow 7, Green 8, Blue 9, **Trash X**. Every label is also on ⌘0–⌘8 (None, Red, Yellow, Green, Blue, Purple, Cyan, Brown, Trash). | Bare 0–5 `OK`. Bare 6–9 `OK`. **X trashes the file** `CONFLICT`. ⌘0 = zoom toggle, ⌘1–9 = template slot `CONFLICT`. ⇧0/6–9 = extended labels (None, Orange, Cyan, Purple, Pink) `RUST-ONLY`. |
| Photo Mechanic-like | Bare 0–5 | ⌘0–8 | Rust PhotoMechanic preset: verify against KSP during U4 |
| Bridge-like | ⌘0–5 | ⌘⌥0–8 | Rust AdobeBridge preset: verify during U4 |

- **Label sets differ.** SwiftUI: None, Red, Yellow, Green, Blue, Purple, Cyan, Brown, Trash. Rust: None, Red, Orange, Yellow, Green, Cyan, Blue, Purple, Pink, Gray. This is a data-model question with read/write consequences (XMP `Label` strings), so U14 must coordinate with the metadata stream.
- **When culling keys apply in SwiftUI:** only when no text editor or IME owns input, and key repeats are ignored (TCV `keyDown`).
- **Menu display:** the Rating & Label menu shows only ⌘ chords, so in the Photo Agent preset the rating items show no key equivalent.
- **Rust-only modifiers:** ⌥0–5 minimum-rating filter, ⌥6–9 colour filter, ⌥X clear filters, ⌥⌫ toggle reject, ⇧X reject. None collide with SwiftUI defaults except ⌥digits in the caption workspace (M10).

### 3.3 Browser grid (TCV `keyDown`)

| Key | SwiftUI | Rust | Tag |
|---|---|---|---|
| ← → ↑ ↓ | Move; ⇧ extends; in justified layout, up/down use visual neighbours | Same; ⇧ extends | `OK` |
| Home / End | — | First / last | `RUST-ONLY` |
| Return / Enter | Open selected photos in the default app (double-click does the same) | — (double-click opens the loupe) | `MISSING` `BEHAVIOUR` |
| Space | Open Full Screen | Loupe | `OK` (see §3.4 for differences) |
| ⌘A | Select all | Select all visible | `OK` |
| ⌘F | Toggle Full Screen | Focus search | `CONFLICT` |
| ⌥M | Toggle embedded vs XMP reference | — | `MISSING` |
| Esc (in search field) | Return focus to the grid | Leave the field | `OK` |
| Return (in search field) | Return focus to the grid | — | `BEHAVIOUR` (minor) |
| Bare ⌫ | — | **Trash** | `CONFLICT` (destructive) |
| Bare X | Trash *label* | **Trash file** | `CONFLICT` (destructive) |
| Bare letters T V E U S O M K P F / B I W Z H [ ] \ | — | Drawers, focus jumps, sort, rotate, sidebar, inspector, scope, zoom, help | `RUST-ONLY` (see §3.12) |

### 3.4 Full Screen (FSV) vs Rust Loupe

| Key | SwiftUI Full Screen (separate `NSPanel`) | Rust Loupe (in-window, black) | Tag |
|---|---|---|---|
| Esc / Space | Close | Close / toggle | `OK` |
| ← ↑ / → ↓ | Previous / next. **On a multi-selection it steps only through the selected photos and keeps the set.** | Previous / next through the whole folder. `open_in_loupe` collapses the selection to one photo. | `BEHAVIOUR` |
| 0–5 / 6–9 | Rating / label (`FullScreenNumberShortcut`) | Same | `OK` |
| ⌘0–5 / ⌘⌥0–8 | Rating / label | ⌘0 zoom, ⌘1–5 template | `CONFLICT` |
| H | Hide UI | Info HUD | `OK` (close enough) |
| C | Open Compare | — | `MISSING` |
| Z | Zoom toward the cursor | Zoom | `OK` |
| ⌥S | Cycle scaling filter | Same, with the HUD readout | `OK` |
| F | Face rectangles | Face UI | `OK` |
| E | Toggle edit rendering | Export drawer | `CONFLICT` |
| hold D / hold M | Mute adjustments / show original | Same | `OK` |
| Video: K / M / J / L / , / . | Play-pause / mute / −5 s / +5 s / frame step | Not in the loupe (the video player is a separate overlay) | `MISSING` |
| I | — | Info HUD | `RUST-ONLY` |

### 3.5 Compare (CWS)

| Key | SwiftUI | Rust (`ViewMode::Compare`) | Tag |
|---|---|---|---|
| Esc | Close Compare | Back | `OK` |
| Tab | Switch the focused pane | Swap candidate (SelectCandidate sub-mode) | `BEHAVIOUR` |
| ← / → | Replace the focused pane's source with the previous/next photo | Navigate | `BEHAVIOUR` |
| Bare ⌫ | Trash the **focused** photo | Trash the selection; in MultiFrame, eliminate the burst frame | `BEHAVIOUR` |
| Culling keys | Apply to the focused photo | Apply to the selection | `BEHAVIOUR` |
| Layout | Side by Side / Stacked / Wipe picker; "Close Compare" button | `CompareLayout` SideBySide / Stacked / Wipe | `OK` |
| Entry | View › Compare Two Images; Full Screen C; Develop Compare menu | ⇧⌘D; context menu "Compare Side-by-Side" | `RUST-ONLY` chord (fine) |

### 3.6 Develop (EWV `handleKeyEvent`)

| Key | SwiftUI | Rust (`ViewMode::Edit`) | Tag |
|---|---|---|---|
| Esc | Chain: AI selection → crop → WB picker → brush → comparison → exit | Chain, ending in Browser | `OK` (verify order in U9) |
| ← / → | Previous / next image | Same | `OK` |
| C | Crop | C or K crop | `OK` |
| J / ⌘J | Radial mask | J = clipping overlay | `CONFLICT` |
| G | Linear gradient mask | — | `MISSING` |
| B | Brush | Toggle sidebar | `CONFLICT` |
| O / ⇧O | Mask overlay toggle / cycle | Same | `OK` |
| X | Brush Add/Erase in a brush or AI context; otherwise Trash label | Brush erase in Edit (any context) | `BEHAVIOUR` |
| [ / ] | Brush size (brush context) | Brush size when the brush cursor is active; **otherwise rotate** (r:in:~1963) | `BEHAVIOUR` |
| ⇧[ / ⇧] | Brush hardness | — | `MISSING` |
| hold Space | Hand tool (pan) | Nothing (`resolve_shortcut("space", Edit) == None`, test at r:sc:1622) | `MISSING` |
| hold M / hold D | Before / mute develop | Same | `OK` |
| hold ⌘D | Mute the current layer | Same (`src/app/develop_layer_mute.rs`); ⌘D stays Duplicate elsewhere | `OK` |
| ⌘C / ⌘V | Copy / paste develop settings | ⌘C/⌘V copy/paste **metadata**; edits are on ⇧⌘C/⇧⌘V | `CONFLICT` |
| ⇧⌘V / ⌥V | Paste develop settings **with crop** | ⇧⌘V paste edits; ⌥V = Speed Edit key | `BEHAVIOUR` `CONFLICT` |
| ⌘Z / ⇧⌘Z | Develop undo / redo (menu titles name the step) | Undo / redo | `OK` |
| Z | Zoom fit / 100% | Zoom | `OK` |
| ⌦ | Fallback for remove layer | Trash | `CONFLICT` |
| ⌃⌥⌫ | Remove or reset the selected layer | — | `MISSING` `CTRL-FOLD` |
| Slider ↑ / ↓ (⇧ = 10×) | Step the focused slider | — | `MISSING` |
| Curve: Delete | Remove the point | — | `MISSING` (verify) |
| R | — | **Reset all edits** | `CONFLICT` (destructive bare key) |
| A | — | Auto tone | `RUST-ONLY` |
| H | — | HDR headroom map | `RUST-ONLY` |
| ⇧W | — | WB eyedropper | `RUST-ONLY` |
| \ / ⇧\ | — | Before/after / split | `RUST-ONLY` |
| Speed Edit: hold Q/Y/L/N; ⌥E/C/H/S/W/B/T/Y/V/U/L/R | — | Rust-only adjustment HUD (r:in, step 8; types.rs:1331–1383) | `RUST-ONLY`; ⌥V conflicts with paste-with-crop |

### 3.7 Analysis

SwiftUI tool keys work only while the pointer is over the canvas:

| Key | SwiftUI | Rust |
|---|---|---|
| V C H L A D R E P T | Select, Counter, Hand, Line, Arrow, Distance, Rectangle, Ellipse, Shape, Label | No key handling found in `src/app/ui_analysis.rs` — `MISSING` |
| Z | Loupe toggle | Global zoom |
| hold Space | Pan | Nothing |
| ⌘0 | Fit | Zoom toggle |
| ⌘Z / ⇧⌘Z | Annotation undo / redo | Global undo |
| 1–N | Palette colour | **Star rating on the hidden selection** — `CONFLICT` |
| Esc | Chain: polygon draft → map draft → select tool → clear selection | **Leaves Analysis** — `BEHAVIOUR` |
| Delete | Delete in the inspector list | **Trash the photo** — `CONFLICT` |

Rule: Analysis, Planning and Deliver suppress rating, label, trash, rotate and similar commands on the hidden selection (`suppressesHiddenSelectionCommand`). Rust has no such guard. → U3.

### 3.8 Planning

| Key | SwiftUI | Rust | Tag |
|---|---|---|---|
| ⌫ / ⌦ / ⌘⌫ | Delete the selected mission **immediately, with Undo**, no confirmation | Confirmation dialog for ⌫ (r:in:1801); ⌦ and ⌘⌫ trash photos | `BEHAVIOUR` `CONFLICT` |
| Space during drag-create | Reposition the clip | Same (r:in:1148) | `OK` |
| Esc | Nothing | Leaves Planning for Browser | `BEHAVIOUR` |

### 3.9 Caption workspace and metadata panel (brief)

| Key | SwiftUI | Rust | Tag / owner |
|---|---|---|---|
| Tab / ⇧Tab | Move through priority fields and actions | Field focus order | `OK` (verify order) |
| Esc (no text editor) | Flush and close | Leave the field, then the workspace | `OK` |
| ⌃↩ / ⌃⌥↩ | Save & Next / Write & Next (re-bindable registry) | One hard-coded SubmitAndNext | `CTRL-FOLD` → U13 |
| ⌃⇧P | People-only Copy Previous | Full Copy Previous | **M9** |
| ⌃⌥1–9; ⌥1–9 outside text | Insert face N | ⌥digits = filters | **M10** |
| ⌥M | Embedded vs XMP reference toggle | — | U8 |
| ⌥Space | Caption autocomplete | — | U8 |
| Esc in the metadata panel | End editing, focus the grid | Same | `OK` |
| Dictation, @ / # mentions | see gap-metadata M1–M14 | — | M-series |

### 3.10 Palettes, pickers and sheets

| Surface | SwiftUI keys | Rust |
|---|---|---|
| Template palette (and the Develop template palette) | ↑↓ move; ↩ replace; **⌥↩ fill empty fields; ⇧↩ append**; **M or ⌘, manage templates**; Esc | Quick template modal: ↑↓, ↩ apply, Esc. Missing ⌥↩, ⇧↩, M. No Develop template palette found. |
| Variable Reference | ↑↓ ↩ Esc | Variables drawer (no list keys) |
| Structured Keywords picker / Quick List picker | ⌘F search, Esc, arrows, ↩ or Space activate | Keywords drawer: search field only |
| Structured Keyword editor | ⌘N add, ⇧⌘T Move To…, ⌘S save, Tab / ⇧Tab indent, Delete | Settings › Keywords (no keys) |
| Settings | ⌘F focuses search; Esc clears | ⌘W closes; there is a search buffer (`settings_search_buf`) but no ⌘F binding |
| Video still extraction | Space play, ←/→ frame, M marker | Video player overlay (verify) |
| Sheets | ↩ default action, Esc cancel | Modal-dependent |

### 3.11 Faces, Teams and Person Names (brief: shortcuts and menu entries only)

| Surface | SwiftUI keys | Owner |
|---|---|---|
| Face review sidebar | ↑↓ or k / j move; ↩ / y / 1 accept; ⌫ / n decline; u reject; 2 / 3 alternatives; e name; o / Space full screen; x expand | gap-faces F-series |
| Jersey / expanded review | k j, y, n / ⌫, h / a home or away, t switch team, e / c edit number, o / Space, x, digits | gap-sports S-series |
| Face group grid | Arrows; Space; ↩ rename; ⌫ delete; ⌘G group; ⇧⌘G group and name; 1–9 priority slot | gap-faces (note: Rust ⌘G = Organize, so ⌘G needs a Faces-context override) |
| Menus | No Faces menu in SwiftUI. Known People is reached from Settings › Known People or the face view. | Rust puts Scan Faces, Expanded Face Group View, Known People Library and Apply Named Faces in the Metadata menu (allowed extra) |
| Match Setup / Teams / Person Names | No global shortcuts; Settings sections only | Rust: ⇧T teams drawer `RUST-ONLY` |

### 3.12 Rust-only keys that collide with SwiftUI expectations

| Rust key | Rust action | Collision |
|---|---|---|
| X, ⌫, ⌦ (bare) | Trash file | SwiftUI X = Trash label; bare ⌫ = nothing in the grid, focused photo in Compare, mission in Planning, list item in Analysis |
| R (Develop) | Reset edits | Destructive; SwiftUI R = Rectangle in Analysis |
| [ / ] | Rotate | SwiftUI brush size in Develop; ⌘R / ⇧⌘R are the rotate chords |
| B | Toggle sidebar | SwiftUI B = brush in Develop (reserved gesture) |
| J (Develop) | Clipping overlay | SwiftUI J = radial mask |
| E | Export drawer | SwiftUI E = edit rendering toggle in Full Screen (reserved gesture) |
| H | Help overlay (outside Edit and Loupe) | SwiftUI H = hide UI in Full Screen, hand tool in Analysis |
| ⌘G | Organize | SwiftUI ⌘G = group faces in the face grid |
| ⌘1–9 | Template slot | SwiftUI ⌘0–8 labels; ⌘0–5 rating in Full Screen |
| ⌘0 / ⌘= / ⌘- | Zoom | ⌘0 = No Label |
| ⌥0–9 | Rating / colour filters | ⌥1–9 face insert in the caption workspace |
| ⌥V (Develop) | Speed Edit | Variable Reference globally; paste with crop in Develop |
| ⇧⌘F | Expanded face groups | Clean Feed |
| ⌘F | Focus search | Full Screen from the grid |

Rust-only keys with **no** collision can stay as allowed additions: Home/End, ⌥X, ⌥N, ⇧A, ⇧S, ⇧K, ⇧T, ⇧V, ⇧I, ⇧C, ⌥⌘E, ⇧⌘E, ⇧⌘H, ⇧⌘D, bare T, V, U, S, O, M, K, P, /, W, F2, I.

---

## 4. Menu bar

### 4.1 SwiftUI (APP)

1. **Aagedal Photo Agent:** About; Check for Updates… (disabled unless `canCheckForUpdates`); —; Settings… ⌘,; Keyboard Shortcuts… ⌥⌘K; —; Services; —; Hide ⌘H / Hide Others ⌥⌘H / Show All; —; Quit ⌘Q (background-work warning and flush coordinator).
2. **File:**
   - Open Folder... ⌘O; Open Recent ▸ (up to 10 folders, —, Clear Menu); Import from Web URL…; Import Photos... ⇧⌘I; Back Up Edited Files...
   - — Render Selected ⌘S; Advanced Export Selected...; Render All ⇧⌘S
   - — Save as JPEG; Save as PNG
   - — Rename...; Duplicate ⌘D
   - Open in Editor ⌘E (internal or external per `defaultEditDestination`)
   - System Close ⌘W. The print items are removed.
3. **Edit:**
   - Undo / Redo with dynamic titles ("Undo Exposure").
   - System Cut / Copy / Paste / Select All.
   - — Move to Trash ⌘⌫; Move Rejected to Folder
   - — Rotate Right ⌘R; Rotate Left ⇧⌘R; Add New Mask ⌘J; Remove or Reset Selected Edit Layer ⌃⌥⌫
   - — Auto Draft ⇧⌘A; Reset All Edits; Remove All IPTC Metadata
   - System Find / Spelling / Substitutions / Transformations / Speech / AutoFill / Dictation / Emoji.
4. **View:**
   - Show/Hide Sidebar ⌃⌘S
   - — Caption Workspace ⇧⌘M
   - Planning; Deliver; Image Analysis; —; Compare Two Images; Metadata Review
   - — Previous Image ⌘B; Next Image ⌘N
   - New Tab ⌥⌘T; Close Tab; Show Next Tab ⌥⌘N; Show Previous Tab ⌥⌘B
   - — Toggle HDR ⌃⌥H
   - Nearest-Neighbor Scaling (toggle)
   - Waveform ⌃⌥1; Parade ⌃⌥2; Vectorscope ⌃⌥3; Gamut ⌃⌥4; —; Toggle Gamut Clipping ⌃⌥G
   - Clean Feed Output picker (Off plus each display; disabled without an external display)
   - Clean Feed Comparison Layout picker (Side by Side / Stacked / Wipe)
   - — Turn On/Off Clean Feed ⇧⌘F
   - System toolbar items; Enter Full Screen ⌃⌘F.
5. **Rating & Label:** No Rating; 1–5 Stars; —; No Label ⌘0; Red ⌘1; Yellow ⌘2; Green ⌘3; Blue ⌘4; Purple ⌘5; Cyan ⌘6; Brown ⌘7; Trash ⌘8.
6. **Metadata:** Process Variables ⌘P; Process Variables in All Images ⇧⌘P; —; Write All Pending Metadata ⇧⌘W; —; Apply Template... ⌘T; —; Apply Template 1–9 ⌃1–9; —; Variable Reference ⌥V; Show Raw Metadata ⌘I; Structured Keywords ⇧⌘K; —; Render and Sign Selected ⌥⌘S; —; Copy IPTC Metadata ⌥⌘C; Paste IPTC Metadata ⌥⌘V.
7. **Upload:** Upload Selected ⌘U; Upload All ⇧⌘U.
8. **Window:** system items.
9. **Help:** Photo Agent Feature Guide; Known Limitations; —; What's New in Photo Agent 3.0.

### 4.2 Rust (r:main:147 `build_app_menus`; 82 `menu_actions`)

1. **Aagedal Photo Agent:** Settings...; Keyboard Shortcuts... (cheatsheet modal); —; Services; —; Quit.
2. **File:**
   - Open Folder...; Ingest / Import Photos...; Web Import / Downloads...; Video Player & Still Extraction...; Batch Transcribe Voice Memos (Whisper)...; Import Lightroom Catalog (.lrcat)...; Load Demo Assignment; Refresh Folder
   - — Batch Rename...; Export Studio...; Quick Export Selection; Export Metadata CSV...; Export HTML Contact Sheet...
   - — Move to Trash; Manage Folder Trash...
3. **Edit:**
   - Undo; Redo
   - — Select All Visible; Deselect Others
   - — Copy Metadata; Paste Metadata; Copy Edit Adjustments; Paste Edit Adjustments; Copy Image Path(s)
   - — Auto Tone; Before / After Original; Clipping Overlay (J); Reset Edits
4. **View:**
   - Planning Workspace; Organize (Browser Grid); Develop (Edit); Review (Caption Workspace); Deliver Workspace; Analysis Workspace
   - — Loupe Preview; Side-by-Side Compare; Face Groups View
   - — Toggle Left Sidebar; Toggle Right Inspector; Toggle Face Strip; Pair RAW + JPEG
   - — Sort by Visual Similarity; Clear All Filters
5. **Rating & Label:** Clear Rating (0); 1–5 Stars; Toggle Reject Flag; —; Label: None / Red / Orange / Yellow / Green / Cyan / Blue / Purple / Pink / Gray; —; Toggle Auto-Advance.
6. **Metadata:**
   - Save Metadata; Save & Expand {Variables}; Copy Previous Photo Metadata; Jump to Next Missing Field
   - — Variables { }...; Quick-Apply Metadata Template (⌘T)...; Template Editor (⇧⌘T)...; Structured Metadata Import (CSV/TSV/JSON)...; Import Lightroom Catalog (.lrcat)...; Structured Keywords & IPTC Topics...; Team Manager & Rosters...; Batch Find & Replace / Shift Time...
   - — Scan Faces in Folder; Expanded Face Group View...; Known People Library...; Apply Named Faces (L→R)
7. **Delivery:** Upload / Delivery Queue...; Batch Rename....
8. **Window:** Minimize; Zoom.
9. **Help:** Keyboard Shortcuts.

Only Quit and Settings show key equivalents. Some labels put the chord in the title text instead ("(⌘T)", "(J)").

### 4.3 Menu diff

| SwiftUI item | Rust | Action |
|---|---|---|
| About; Check for Updates… | missing | **Done**: About (standard panel) and Check for Updates… (appcast check + browser download, `updater.rs`, `docs/releasing.md`); Help also has both off macOS. |
| Keyboard Shortcuts… ⌥⌘K | Present, opens a read-only cheatsheet | Open the editor window (U17) |
| Hide / Hide Others / Show All | missing | Add the system items |
| Open Recent ▸ | missing | Add (U22), sharing SwiftUI's recent-folders key through swift_defaults |
| Render Selected / Render All / Advanced Export | Quick Export / Export Studio | Rename and re-key to SwiftUI titles; keep the Rust-only CSV and contact-sheet entries further down |
| Save as JPEG / PNG; Duplicate; Move Rejected to Folder; Remove All IPTC Metadata | missing | U10 |
| Rename... (File) | Batch Rename (File, and duplicated in Delivery) | Move to File › Rename...; drop the Delivery duplicate |
| Open in Editor ⌘E | Develop (Edit) in View | Add under File |
| Rotate Right / Left; Add New Mask; Remove Layer | missing | U8 / U9 |
| Process Variables / All; Write All Pending | Save Metadata / Save & Expand | Rename and re-key (U6); decide whether Rust's Save Metadata stays (it is Rust's explicit-save model) |
| Variable Reference; Show Raw Metadata; Render and Sign; Copy / Paste IPTC | Partly (Variables drawer, Copy / Paste Metadata) | U6 |
| Apply Template 1–9 (listed) | Not listed | Add, with chords from the profile |
| View: Caption Workspace, Planning, Deliver, Image Analysis, Compare Two Images, Metadata Review | Six workspace items plus Loupe, Compare, Face Groups | Keep Rust's list but use SwiftUI titles; add Metadata Review (U18) |
| Previous / Next Image; Tab items | missing | U8 |
| HDR, Nearest-Neighbor, Scopes, Gamut Clipping | missing | U8 |
| Clean Feed pickers and toggle | missing | U19 |
| Rating & Label (SwiftUI label set, ⌘0–8) | Rust label set, no keys | U14 |
| Upload menu (Selected / All) | "Delivery" menu (queue, Batch Rename) | Rename to Upload; add Upload Selected / Upload All |
| Help: Feature Guide, Known Limitations, What's New | Keyboard Shortcuts only | U20 |
| — | Rust-only: Load Demo Assignment, Video Player, Batch Transcribe, Import .lrcat (×2), Manage Folder Trash, Export CSV / contact sheet, Pair RAW + JPEG, Similarity sort, Face entries | Allowed extras; remove the duplicate .lrcat entry; move dev-only Load Demo Assignment behind a debug flag |

---

## 5. Main window structure

| Area | SwiftUI (CV) | Rust | Gap |
|---|---|---|---|
| Workspace switcher | Toolbar navigation placement: text capsules Planning, Organize, Develop, Review, Deliver, Analysis. Develop and Review disabled without a visible photo. The last tab is persisted. | `render_top_bar` (r:ch:177): same six labels and order. Tooltips mention ⌘G / ⌘E / ⇧⌘M. | `OK`. Verify the disabled state and persistence. |
| Hidden modes | `MainViewMode` also has `metadataReview` ("Back to Browser" in the toolbar), `comparison`, `faceManagement`, `deadline` (disabled: `isDeadlineAvailable = false`) | `ViewMode` also has Loupe, Compare, Faces, KnownPeople. Back button for Loupe / Compare / Face Groups / Known People. | **Metadata Review missing** (U18). `ViewMode::KnownPeople` duplicates the Known People window (U27). Rust's What's New mentions Deadline, which SwiftUI defers (U20). |
| Focused workspaces | caption, imageAnalysis, comparison and deliver collapse the sidebar (`usesFocusedWorkspace`) | Same (scopes_workspace.rs:200) | `OK` |
| Toolbar secondary actions | Review Develop Conflicts, Retry Develop Writes, Variable Processing Details, Review Variable Conflicts, Retry Variable Writes, Write All Details, folder-processing progress | Conflict review and retry pills | `OK` (verify that all six exist) |
| Detail toolbar (Browser, Metadata Review) | Spacer, colour-label filter bar, star filter bar, Filters popover (`BrowserFilterMenu`: quick filters, missing fields, file visibility), sort direction, sort order menu (with similarity progress), search field | 10-slot colour strip, star mode (≥ / = / 0★) and star strip, meta filter dropdown, sort direction (⇧S), sort field dropdown, search (Organize), Framing popover, Settings gear, inspector toggle | `OK`. Gear and inspector toggle are allowed extras. Verify the filter popover's contents. |
| Toolbar in other workspaces | Faces: filters and filter menu. Develop / Caption / Deliver: filters, filter menu, sort. | Colour and star strips in Organize, Develop, Review, Deliver; **none in Faces** | Faces filters missing (U26) |
| Thumbnail display options | Bottom-right `BrowserThumbnailScaleSlider`: Uniform grid / Proportional rows buttons; options menu (Show Filenames; Color Labels: Swatch Below / Border Around; Star Ratings: Separate / Compact); size slider 0.5–2.0 | Framing popover in the top bar (Fit / Fill, Proportional Rows, Show Filenames, Label Borders, Compact Stars, plus 9 Rust-only toggles); size slider in the bottom footer | `BEHAVIOUR`: same options, different place. Move layout buttons and the options menu next to the footer slider (U25). |
| Left sidebar (default) | Favorites; Locations (folder trees); Aura face-download status; FTP upload progress; import progress (Cancel); completion banner; export progress; `ActivityHistoryButton` (popover); `SidebarTechnicalInspectorSection` (scopes, technical, C2PA) | Favorites (pin, ×); Subfolders; Locations; Folder Trash entry; Scopes plus TECHNICAL; Activity footer (expandable inline log, ui_sidebars.rs:3060) | Activity is a popover with operations → per-file drill-down in SwiftUI (U21). Verify the progress rows. |
| Sidebar (Develop / Planning) | `DevelopScopesSidebarSection`; `PlanningSidebarView` | Same idea | `OK` |
| Browser detail | Face bar on top; `BrowserPaneContainer` (Bridge-style tab groups in nested splits, drag to split); `MetadataPanelDivider`; right column with `BrowserImageFacesSection` and `MetadataPanel` (resizable, 320 default, no hide toggle) | Face bar; tab bar with new-tab and split buttons (`BrowserSplitMode` Single / SideBySide / Stacked); inspector (toggle ⌘I) | Split model simplified (U28). An inspector toggle is an allowed extra, but it must not take ⌘I (Raw Metadata). |
| Browser bottom overlays | Bottom-left: sort feedback, iCloud notice, rename progress with Cancel, `ImageCountOverlayView` | Footer: count, (i) help, clear filters, size slider | `OK` (verify rename-progress Cancel) |
| Sub-folders bar | Context menu Open / Reveal in Finder | Subfolders sidebar section and "Always Show Sub-folders" | Context menu missing (U16) |
| Develop layout | Preview; right 330 pt `controlsPane`; bottom filmstrip. Header: Exit Edit View (Esc); Auto Draft split button (Auto Draft / Auto Tone / Auto White Balance / Auto Color); Export; Crop; Compare menu; Undo; Redo; Reset | Edit inspector on the right; filmstrip | Verify the header buttons (U9) |
| Full Screen | Separate `NSPanel`, keeps a multi-selection | In-window black loupe plus simple fullscreen | Allowed if the keys and multi-selection stepping match (U11) |
| Status bar | none | `render_status_bar`: message plus a static hint ("Space: Loupe ⌘E: Develop … X: Trash …") | Allowed extra; **the hint must be updated** once X / ⌫ change (U3) |
| Overlays | Template Palette and Develop Template Palette | Quick template modal; description assistant, voice transcription, video player, web import and jersey scan overlays | Develop Template Palette missing (U15) |
| Sheets | Deadline profiles, list backups, voice-memo preview / batch, develop and variable recovery, save template name, save develop template, FTP upload, FTP server form, staging activity, Advanced Export, Import, Web Import, Batch Rename, Back Up Edited Files, C2PA detail, rename subfolder, What's New | Drawers (Variables, Templates, Keywords, Teams, MetadataTools, Rename, Export, Ingest, Upload, Trash) and modals | Drawers in place of sheets are an accepted Rust layout. What's New should be a window (U20). |

---

## 6. Settings window

| | SwiftUI (SV) | Rust (r:sw) |
|---|---|---|
| Window | Settings scene, 760×620 | Separate window, 1200×700 (app/mod.rs:~1785) |
| Navigation | `NavigationSplitView`: search field (⌘F, Esc clears) above five groups, 24 sections | 11 flat tabs; search buffer present but no ⌘F |
| Close | ⌘W | ⌘W (r:sw:1167) |

| SwiftUI group › section | Rust location | Gap |
|---|---|---|
| **General** › General | General: Browser Grid & Thumbnails; Culling & Metadata Workflow; Panels & Storage | `OK` (regroup) |
| General › RAW Decoding | General: Develop RAW & Voice Memos | `OK` (split out) |
| General › Transcription | Transcription & AI: Voice Memo Transcription | `OK` |
| General › Description Assistant | Transcription & AI: VLM Assistants | `OK` |
| General › Description Models | Transcription & AI: Recommended Local Description Models | `OK` |
| General › Develop | Develop: Develop Controls; Masking Models | `OK` |
| **Library & Metadata** › Metadata | Metadata (subtabs Fields / General / Variables) | `OK` |
| › Keywords | Keywords | `OK` |
| › Person Names | Person Names (StructuredPersonShown) | `OK` (P-series owns the content) |
| › Quick Lists | Quick Lists (`summary_panes/quick_lists.rs`) | **Done** (zip bundle import/export not ported) |
| › Templates | Templates | `OK` |
| › Watermarks | Watermarks (`summary_panes/watermarks.rs`): the shared library | **Done** (Create Text… not ported) |
| **People and Groups** › Face Recognition | Faces & People: ONNX models; Detection & Clustering | `OK` |
| › Known People | Faces & People: Global Known People Library | `OK` |
| › Teams | — (Teams drawer) | **MISSING** as a section (S-series) |
| **Export & Publishing** › Locations | Locations (`summary_panes/locations.rs`) | **Done** (bookmark folders shown, chosen in SwiftUI) |
| › Format | Format (`summary_panes/format.rs`) plus export codecs | **Done** |
| › FTP | FTP (`summary_panes/ftp.rs`); server form in the Upload drawer | **Done** |
| › Web Downloads | Web Downloads (`summary_panes/web_downloads.rs`) | **Done** as a summary (no gallery-dl / yt-dlp runtime) |
| › Signing | Codecs, C2PA & Sync: C2PA signing | `OK` |
| **Application** › iCloud Sync | Codecs, C2PA & Sync: Cross-Device Sync | `OK` |
| › Updates | Updates (`summary_panes/updates.rs`) | **Done**: Sparkle's keys, Check Now |
| › Automation | General: Local MCP Automation | `OK` (move) |
| › Licenses | — | **MISSING** |
| (no SwiftUI section; editor is a window) | Shortcuts tab | Move to the Keyboard Shortcuts window (U17) |
| (no SwiftUI section) | Import & Backup: Lightroom, Structured Import, PM Code Replacements, Complete Library Backup & Sync Archive | Allowed Rust extra; place under Library & Metadata |
| (no SwiftUI section) | Codecs: Export Codecs & DNG Converter | Place under Export & Publishing › Format |

**Recommendation (U23).** Rebuild the left column as SwiftUI's five groups and 24 section names, in SwiftUI order, and host the existing Rust group cards inside them. Wire ⌘F to the existing search buffer. Add the missing sections as thin forms over existing Rust config (FTP and Format from the drawers, Teams from the drawer, Quick Lists and Licenses new).

---

## 7. Context menus

| Surface | SwiftUI | Rust | Gap |
|---|---|---|---|
| **Thumbnail** (TCV NSMenu) | Open in Default App; Reveal in Finder; [video: Extract still(s) from video…]; [editor configured: Open in External Editor]; Transcribe Voice Memos…; Improve Descriptions with AI…; Auto Draft (5 title variants by queue state); Copy File Path(s) / — Add to Subfolder...; Move to Folder... / — Rating ▸; Label ▸; [Write Pending Rotation] / — Save as JPEG; Save as PNG; [Archive RAW as… ▸ with DNG options, How to Enable DNG Archiving…] / — Rename...; Duplicate / — Reset All Edits; Remove All IPTC Metadata / — Move to Trash | `render_context_menu` (r:ch:2240): Copy Filename / Image Path; Reveal in Finder; Open in Default App; Open in Loupe (Space); Edit Photo (⌘E); Compare Side-by-Side; Sort by Visual Similarity (⇧V) / — rating ✕ ★1–5 and colour-dot quick bar / — Copy IPTC; Paste IPTC; Copy Edits; Paste Edits; Rotate CW (]); Rotate CCW ([); Rename...; Export... (E); Upload / Deliver... (U); Move to Trash (X) | Missing: Extract stills, External Editor, Transcribe, Improve Descriptions, Auto Draft, Add to Subfolder, Move to Folder, Write Pending Rotation, Save as JPEG / PNG, Archive RAW, Duplicate, Reset All Edits, Remove All IPTC. Order differs. Shortcut hints are hard-coded and some are wrong after U3 (X). → U16 |
| **Folder tree row** | Open; Reveal in Finder; New Subfolder...; Refresh / — [favourite: Back Up Edited Files..., —, Remove from Favorites] or [location: Back Up Edited Files..., —, Eject X] / — Rename...; Move to Trash | None. Right-clicking a subfolder adds it to Favorites immediately (ui_sidebars.rs:794 / 1695) | **MISSING**; the right-click behaviour is surprising → U16 |
| **Sub-folders bar** | Open; Reveal in Finder | — | U16 |
| **Browser pane tab** | [Show in Sidebar]; Reveal in Finder; —; Close Tab | `render_tab_context_menu`: Show in Sidebar; Reveal in Finder; Close Tab | `OK` |
| **Develop mask layer** | Rename…; Mute / Enable; Invert / Normal; —; Duplicate; Duplicate & Invert; Link to New Layer; Link & Invert to New Layer; Link to Existing Mask ▸; Unlink Mask; —; Reset Adjustments; —; Delete | AI-mask right-click only (ui_editor.rs:959) | U9 |
| **Watermark layer** | Rename…; Mute / Enable; —; Delete | — | U9 |
| **Curve point** | Remove Point | — | U9 |
| **Develop filmstrip item** | Copy Settings; Paste Settings; —; Compare with Current Image; Copy Settings to Current Selection | — | U16 |
| **Detached scope window** | Bring Window to Front; Close Window; Open in Separate Window | — | U19 (S) |
| **Planning mission and timeline clip** | Ingest This Shoot…; —; Duplicate; Copy to Next Day; Copy to Previous Day; —; Move to Previous Day; Move to Next Day; Color ▸; Link to Open Folder; Delete | None in ui_planning.rs | U16 |
| **Planning preset** | Schedule on First Visible Day; Edit Preset…; Duplicate Preset; —; Delete Preset | — | U16 |
| **Planning calendar day** | Jump to D; Add Mission on D; [Copy "X" to D; Move …] | Calendar-day popover (`ToolbarPopover::PlanningCalendarDay`) | Verify the items |
| **Analysis annotations** | Rename / Add Note…; Hide / Show Annotation; Delete Note; Delete Photo Annotation; Delete Folder Map Layer; Compare with This Photo; Delete Map Annotation | — (ui_viewports.rs:199 only) | U12 |
| **Face bar** (brief) | Reset to Unnamed; rescan menu (Review Authorized Face Scan…, —, Rescan Faces (Force Full), Scan Jerseys Only, Delete Face Data) | Right-click **ignores the cluster immediately** (ui_browser.rs:838) | Surprising, destructive right-click → U16; content owned by gap-faces |
| **Face group card / detail** (brief) | Preview Photo; Confirm; Not This Person; Set as Key Art; Move to New Group (and Name); Add N to Separate Groups; Ungroup; —; Delete Face Data; number submenu (Correct Number…, Move to ▸, Name from Team Sheet…, Change Number…, Clear Manual Number); detail: Move to New Group, Add to Separate Groups, Remove from Group | ui_browser.rs:1055 / 1689 / 2303 (partial) | gap-faces / gap-sports |
| **Structured Keywords** | Picker: Add All N in X; Add Keyword + Ancestors + Synonyms; Expand / Collapse. Editor row: Rename; Set / Edit Title… | — | U17 (with the window) |

---

## 8. Separate windows and panels

| Window | SwiftUI | Rust | Gap |
|---|---|---|---|
| Main | `Window` | GPUI main window | `OK` |
| Settings | Settings scene 760×620 | Separate window 1200×700 | `OK` (layout: U23) |
| Keyboard Shortcuts | Window, ⌥⌘K, 1060×840 | Settings tab plus a cheatsheet modal | `MISSING` window (U17) |
| Structured Keywords | Window, ⇧⌘K, 420×560 | Keywords drawer and Settings tab | `MISSING` window (U17) |
| Known People | Window 980×680 (from Settings and the face view) | `ExpandedKnownPeopleWindow` (known_people_window.rs) **and** in-window `ViewMode::KnownPeople` | Two surfaces for one feature (U27) |
| What's New | Window (id `whatsNew`), Help menu | In-window modal | U20 |
| Full Screen | `NSPanel` | In-window loupe | U11 (keys and behaviour), panel optional |
| Clean Feed | Borderless `CleanFeedNSWindow` on the chosen secondary display; never becomes key; follows display hot-plug; controlled from the View menu (output picker, layout picker, ⇧⌘F) | Regular titled window centred on the main display; opened only from a Develop inspector button (ui_edit_inspector.rs:614); F fullscreen, I HUD, Esc / ⌘W | Structural gap (U19) |
| Detached scope | Window, from scope views, with a context menu | `detached_scope.rs`, toggled by a button | `OK` (add the context menu) |
| Activity history | Sidebar-footer popover (operations, then per-file list) | Inline expandable footer | U21 |

---

## 9. Work items

**Type:** *Binding* = changes only which chord maps to which existing action, or adds a chord to an existing action. *Structural* = new UI surface, new mode, new window, or a data-model change. Sizes: **S** < 1 day, **M** 1–3 days, **L** > 3 days.

### P0: correctness and safety

#### U1. Platform-correct modifier model (P0, M, Binding)
- Add `canonical_modifiers()` (§2.4) in r:sc. On macOS, platform→command, control→control, alt→option. On Linux and Windows, ctrl→command, alt→option, super→control.
- Replace the six folding sites: r:in:1016, r:ti:332, clean_feed.rs:36, detached_scope.rs:170, known_people_window.rs:69, r:sw:1167 / 1188.
- `KeyChord::matches` compares canonical modifiers. The recorder (r:sw:1166–1230) records canonical modifiers and refuses SwiftUI's reserved chords (§1.1).
- In the global block (r:in:~1020–1060), require `command` (not "primary or control") for ⌘Q, ⌘,, ⌘T, ⇧⌘T, ⌘E, ⌘S, ⇧⌘S and ⇧⌘P.
- In r:ti, add the Cocoa ⌃ text bindings on macOS (⌃A/E/B/F/N/P/D/H/K/Y/T/O), and stop ⌃-letters from reaching app commands while a field owns input.
- Tests: on macOS ⌃E does not open Develop; ⌃⌘S does not save; a recorded ⌃X fires; on Linux Ctrl+W closes a tab.

#### U2. Stop destructive bare keys (P0, S, Binding)
- r:sc:1156: bare X sets the SwiftUI Trash *label* (after U14; until then, X does nothing outside Develop, where it stays brush erase per SwiftUI's context rule).
- Bare ⌫ / ⌦ outside Compare and Planning: no action. Trash stays on ⌘⌫ (already at r:sc:1037).
- r:sc:1181: remove bare R → ResetEdits in Develop (Reset stays in the menu and the Develop header).
- r:sc:1155: limit X → brush erase to a brush or AI context (`is_brush_cursor_active()`).
- Update the context-menu hint "Move to Trash (X)" (r:ch) and the status-bar hint string.

#### U3. Suppress culling on hidden selections (P0, S, Binding)
- In r:in, before the action match (~1630), drop SetRating, SetColor, TrashSelection, Rotate*, ToggleRejectFlag and ApplyTemplate* when the mode is Analysis, Planning or Deliver. This mirrors SwiftUI's `suppressesHiddenSelectionCommand`.
- Planning ⌫ / ⌦ / ⌘⌫ delete the selected mission with undo and no confirmation (r:in:1801; remove the confirm dialog).
- Esc in Planning and Deliver does nothing; in Analysis it runs the SwiftUI chain (U12). Change the Esc chain in r:in so these modes no longer jump to Browser.

#### U4. Resolve ⌘-chord conflicts with SwiftUI defaults (P0, M, Binding)
Re-map, in `resolve_shortcut` (r:sc:993–1043) and the PhotoAgent preset defaults (r:sc:~330):

| Chord | Change to SwiftUI meaning | Rust action that moves |
|---|---|---|
| ⌘S / ⇧⌘S | Render Selected / Render All | Save → menu only; Save & Expand → ⌘P (Process Variables, same intent) |
| ⇧⌘P | Process Variables in All Images | Copy Previous → no default (SwiftUI has none); ⌃⇧P people-only (M9) |
| ⇧⌘W | Write All Pending Metadata | (new) |
| ⌘D | Duplicate | Deselect Others → no default |
| ⌘R / ⇧⌘R | Rotate Right / Left | Refresh → no default (the menu keeps it); Rename → no default (F2 stays) |
| ⌘I | Show Raw Metadata | Inspector toggle → bare I / ⇧I (already present) |
| ⌥⌘C / ⌥⌘V | Copy / Paste IPTC | Copy Image Paths → no default |
| ⌘C / ⌘V outside text | System copy and paste; in Develop, copy / paste develop settings | Copy / Paste Metadata → ⌥⌘C / ⌥⌘V |
| ⇧⌘F | Clean Feed | Expanded faces → no default |
| ⌘F (grid) | Toggle Full Screen | Focus search → bare / (already present) |
| ⌘0–8 | Labels (Photo Agent preset) | Template positional ⌘1–9 → removed (⌃1–9 remain); zoom ⌘0 → Z |
| ⌘B / ⌘N | Previous / Next Image | (new) |

Size note: mostly table edits, but every moved action needs its tests in r:sc updated.

### P1: profile, menus and missing commands

#### U5. Adopt the SwiftUI profile model and storage (P1, L, Structural)
- Port `KeyboardShortcutCommand` (70 raw values), the three presets, user presets, the reserved list and the caption-advance registry from KSP and KUP into r:sc, as canonical chords (U1).
- Read and write UserDefaults `keyboardShortcutProfile.v1` (schema 3) and `captionAdvanceShortcuts.v1` through `src/swift_defaults.rs` on macOS. Use the same JSON in `app_config_dir()` elsewhere. Migrate the old `shortcuts.json` once.
- `.apkeys`: read and write SwiftUI's format (`format`, `version`, `name`, `shortcuts`). Reject unknown or malformed files with a visible error instead of silently using the defaults (today's `#[serde(default)]` at r:sc:237). Read old Rust `.apkeys` as legacy.
- Keep Rust-only commands as extra command ids, unknown to SwiftUI. SwiftUI must ignore them; verify KSP drops unknown keys.

#### U6. Profile-driven GPUI menus and key bindings (P1, M, Structural)
- In r:main:290–299, build `KeyBinding`s from the active profile, then `cx.set_menus(build_app_menus(&profile))`. Rebuild on profile change (`clear_key_bindings`, `bind_keys`, `set_menus`).
- Add a `"TextInput"` key context on the PhotoApp root while `active_input.is_some()`. Bind command chords with a predicate such as `!TextInput` for those that text fields own (⌘A/C/V/X/Z, ⌃-letters).
- Route menu actions to the same handlers as `handle_key_down`, so a chord and its menu item cannot diverge.

#### U7. Rebuild the menu bar to the SwiftUI tree (P1, M, Structural)
Use §4.1 order and titles, then append Rust-only items in the closest menu (§4.3 last row). Items:
- Add About.
- Rename Delivery to Upload.
- Move Rename and Open in Editor into File.
- Add Apply Template 1–9, Window items and the Hide items.

Insertion point: r:main:147 and the `menu_actions` list.

#### U8. Missing global commands (P1, M, Binding + small UI)
⌘B / ⌘N, ⌥⌘N / ⌥⌘B (tab cycling), ⌃⌥1–4 and ⌃⌥G (scopes and gamut clipping; Rust has the scopes, so only toggles are needed), ⌃⌥H (HDR display toggle), Nearest-Neighbor Scaling, ⌥V (Variable Reference popover; the drawer is acceptable), ⌥M, ⌥Space, ⇧⌘K (window: U17), ⌥⌘S (Render and Sign), ⇧⌘U (Upload All), ⌥⌘K, and Return in the grid (open in the default app). Insertion points: r:sc (new `ShortcutAction`s), the r:in action match, and r:main menus.

#### U9. Develop key and menu parity (P1, M, Binding + menus)
- **Keys:** B brush; J and ⌘J radial (move clipping to a menu or ⇧J); G gradient; [ / ] brush size only, and in brush context only (no rotate in Develop); ⇧[ / ⇧] hardness; hold Space pan; hold ⌘D mute the current layer; ⌘C / ⌘V / ⇧⌘V / ⌥V develop copy and paste (with crop on ⇧⌘V / ⌥V; move Speed Edit's ⌥V); ⌃⌥⌫ and ⌦ remove or reset the layer; slider ↑ / ↓ steps; Delete removes a curve point.
- **Menus:** mask layer, watermark layer and curve point context menus (§7).
- **Header check:** the Develop header has Exit (Esc), the Auto Draft split button, Export, Crop, the Compare menu, Undo, Redo and Reset.
- **Insertion points:** r:sc:1150–1190 (Edit branch), r:in hold-key section, ui_editor.rs / ui_edit_inspector.rs.

#### U10. Missing file commands (P1, M, Structural, backend work)
Save as JPEG / PNG, Duplicate, Move Rejected to Folder, Remove All IPTC Metadata, Add to Subfolder, Move to Folder, Open in External Editor (with the `defaultEditDestination` setting, read through swift_defaults), Archive RAW as DNG. Each needs a backend op plus a menu and context-menu entry.

#### U11. Full Screen behaviour (P1, M, Binding + behaviour)
- Keep the selection when entering the loupe. Step only through the selected photos when more than one is selected (`open_in_loupe` in app/mod.rs).
- Keys: C opens Compare; E toggles edit rendering (move the export drawer off bare E in the loupe); ⌥S scaling filter; ⌘0–5 rating and ⌘⌥0–8 label inside the loupe; video K / M / J / L / , / . when the photo is a video.

#### U12. Analysis keys (P1, M, Binding)
- Tool keys V C H L A D R E P T while the pointer is over the canvas (needs a hover flag in ui_analysis.rs).
- Z loupe; hold Space pan; ⌘0 fit; annotation undo stack on ⌘Z / ⇧⌘Z; bare 1–N palette colour instead of rating.
- Esc chain; Delete in the inspector list; annotation context menus.

#### U13. Compare semantics (P1, S, Binding)
Tab moves focus between panes. ← / → replace the focused pane's source. Bare ⌫ and culling keys act on the focused photo. Insertion points: r:sc:1150 (`"tab" if ctx == Compare`), r:in Compare branches.

#### U14. Label set alignment (P1, M, Structural, data model)
- Align the colour-label enum and its XMP strings with SwiftUI: None, Red, Yellow, Green, Blue, Purple, Cyan, Brown, Trash. Decide what happens to Rust's Orange, Pink and Gray (map them on read; never write them).
- Then wire ⌘0–8 and bare X (U2).
- Coordinate with the metadata stream, because this changes what is written to files.

#### U15. Caption advance and template palette modes (P1, S, Binding)
- r:ti:~340: replace the hard-coded ⌘↩ with the registry (U5). Save & Next on ⌃↩, Write & Next on ⌃⌥↩ (Write & Next writes to disk, then advances).
- Template palette: ⌥↩ fill empty fields, ⇧↩ append, M (or ⌘,) manage templates.
- Add a Develop template palette (S/M).
- Leave ⌃⇧P to M9 and ⌃⌥1–9 to M10.

### P2: structural parity

#### U16. Context menus (P2, M, Structural)
- Thumbnail menu in SwiftUI order with the missing entries (depends on U10 for some).
- Folder-tree and sub-folder bar menus. Replace the instant add-favourite on right-click.
- Develop filmstrip menu; Planning mission, clip and preset menus.
- Face bar: replace the instant ignore with SwiftUI's menu.
- Generate shortcut hints from the profile, not from string literals.
- Insertion points: r:ch:2240, ui_sidebars.rs:794 / 1695, ui_planning.rs, ui_browser.rs:838.

#### U17. Keyboard Shortcuts and Structured Keywords windows (P2, M, Structural)
- Move the Settings › Shortcuts content into a "Keyboard Shortcuts" window (⌥⌘K, 1060×840), modelled on known_people_window.rs: command list by category, two slots, conflicts, presets, import and export. Keep the ANSI/ISO map as a Rust extra.
- Add a "Structured Keywords" window (⇧⌘K, 420×560) with the picker keys (⌘F, arrows, ↩ / Space) and the context menus.

#### U18. Metadata Review mode (P2, M, Structural)
Add `ViewMode::MetadataReview`: View menu item, toolbar "Back to Browser", the Browser filter toolbar. Content to be specced from CV `metadataReview` before implementation.

#### U19. Clean Feed controller (P2, M, Structural)
- View menu: Output picker (Off plus each display, disabled without an external display), Comparison Layout picker, Turn On/Off ⇧⌘F.
- The window goes borderless on the chosen display, is non-activating and follows display hot-plug (`clean_feed.rs`).
- Keep the Develop button as a shortcut.
- Add the detached-scope context menu (S).

#### U20. Help menu and What's New window (P2, S, Structural)
- Help: Feature Guide, Known Limitations, What's New (as a window).
- Remove the Deadline mention from Rust's What's New content (SwiftUI defers that workspace).

#### U21. Activity popover (P2, S/M, Structural)
Convert the inline footer (ui_sidebars.rs:3060) to SwiftUI's sidebar-footer button with a popover: operations list, drill-down to per-file results.

#### U22. Open Recent, About, Quit warning (P2, S, Structural)
- File › Open Recent (10 folders, Clear Menu), sharing SwiftUI's recent list through swift_defaults.
- About panel.
- Quit confirms when background work is running and flushes pending writes.

#### U23. Settings regroup and search (P2, M, Structural)
See §6: five groups and 24 sections in SwiftUI order, ⌘F search, plus the missing sections (Quick Lists, Watermarks, Teams, Locations, Format, FTP, Web Downloads, Licenses).

#### U24. ⌘W and window close (P2, S, Binding)
⌘W closes a tab when the Browser has more than one pane. Otherwise it closes the window, confirming if background work is running (SwiftUI `handleMainWindowCommandW`).

#### U25. Thumbnail display controls placement (P2, S, Structural)
Move the Uniform / Proportional buttons and the options menu (Show Filenames; Color Labels: Swatch Below / Border Around; Star Ratings: Separate / Compact) next to the size slider at bottom right. Keep the Rust-only toggles in the Framing popover.

#### U26. Faces toolbar filters (P2, S, Structural)
Show the filter controls and filter menu in the Faces toolbar.

#### U27. Known People: one surface (P2, S, Structural)
Pick the window (SwiftUI) and remove or redirect `ViewMode::KnownPeople` (ui_browser.rs:667, ui_faces.rs:1630).

#### U28. Browser split panes (P2, L, Structural)
Bridge-style tab groups in nested splits with drag-to-split, to replace the fixed Single / SideBySide / Stacked modes.

#### U29. Trash semantics (P2, S/M, Structural)
- SwiftUI moves files to the macOS Trash.
- Rust uses `<folder>/.apa_trash/` with ⌘Z undo. A Mac user expects the files in Finder's Trash.
- Recommendation: on macOS, use the system Trash (`NSFileManager trashItem`, keeping the undo record). Keep `.apa_trash` on Linux and Windows, or use the freedesktop trash.

#### U30. Text-field edge cases (P2, S, Binding)
⌘X and ⌘C with no selection currently cut or copy the whole field (r:ti). Cocoa does nothing; match it.

---

## 10. Recommended order

1. **U1 → U2 → U3 → U4** (P0, all binding fixes, about a week together). These remove the "wrong thing happens" class first: Control folding, destructive bare keys, hidden-selection culling, ⌘ conflicts. Land U1 alone first with tests, because every later binding change depends on canonical modifiers.
2. **U14** (label set), together with the metadata stream, because U2's bare X and U4's ⌘0–8 depend on it.
3. **U5 → U6 → U7** (profile model, then profile-driven bindings and menus, then the menu tree). After U6, menu items show the right chords and share code with key handling, so U8–U13 can add commands in one place.
4. **U8, U9, U11, U13, U15** (missing commands, Develop, Full Screen, Compare, caption advance and palette). These are independent and can run in parallel. Do M9 and M10 from gap-metadata alongside U15.
5. **U12** (Analysis keys) and **U16** (context menus; part of it depends on U10).
6. **U10** (file commands; backend work), **U17** (two windows), **U19** (Clean Feed), **U18** (Metadata Review).
7. **U20–U27, U29, U30** (small structural polish), then **U28** (split panes, the largest and least visible).

**Merge hot spots.** r:sc (resolver tables and tests), r:in (action match and Esc chain), r:main (menus) and r:ch (context menu). Serialize U1, U4 and U5, which all rewrite r:sc. Do U7 after U6.

---

## 11. Open decisions

1. **Non-mac alternates for ⌃ defaults** (§2.4 table). Should Rust ship them as built-in second slots, or leave the second slot empty and let users bind their own?
2. **Explicit save.** Rust's ⌘S "Save Metadata" model vs SwiftUI's ⌘S "Render Selected" and ⇧⌘W "Write All Pending". U4 proposes that Save loses its chord. If Rust's write model needs an explicit save, consider mapping it to ⇧⌘W (Write All Pending) for the selection.
3. **Label set** (U14). How should existing Rust files with Orange, Pink or Gray labels be read and displayed?
4. **Full Screen as a separate panel or the in-window loupe.** Keys and multi-selection matter more than the window type. The recommendation is to keep the in-window loupe.
5. **Rust-only bare keys** (§3.12). This report keeps the non-colliding ones. Should they be user-removable through the profile (U5 command ids)?
