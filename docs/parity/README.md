# SwiftUI → Rust parity (SwiftUI main @ 8fce56c6)

The Rust port previously tracked SwiftUI up to PR #170 (merge `d5e409c9`). These gap
analyses cover everything the SwiftUI app does at `8fce56c6` (PRs #171–#182, plus older
sports/face features earlier ports skipped) in four areas:

| Report | Area | Work items |
|---|---|---|
| [gap-faces.md](gap-faces.md) | Face management, face review queue, Known People matcher/gallery/negatives, doubt markers | F1–F20 |
| [gap-sports.md](gap-sports.md) | Jersey OCR engine, jersey review queue, Match Setup, Teams, Planning/MCP team tools | S1–S25 |
| [gap-person-names.md](gap-person-names.md) | Person Names ↔ Known People / Teams links, team import, Move to Category, Lists watcher | P0-1 … P3-3 |
| [gap-metadata.md](gap-metadata.md) | Inline @/# mentions, left-to-right names, provenance, dictation, white balance | M1–M16 |
| [gap-ui-shortcuts.md](gap-ui-shortcuts.md) | Keyboard model and shortcuts, menu bar, window structure, Settings, context menus | U1–U30 |

Each report has a SwiftUI spec with file:line references, an inventory of what Rust already
has, prioritized work items and a suggested implementation order.

## Transparent upgrade

The Rust app must be a transparent upgrade from the SwiftUI app: it reads and writes SwiftUI's
data in SwiftUI's formats and locations (see `src/app_paths.rs`, `src/swift_defaults.rs`), and
keeps SwiftUI's buttons, menus and keyboard shortcuts. Legacy Rust files in
`~/Library/Application Support/aagedal-photo-agent/` are one-time migration sources only.
Set `AAGEDAL_PHOTO_AGENT_DATA_DIR` to a scratch directory in tests and dev runs so they never
write a real user's SwiftUI data.

## Sync to SwiftUI 3.0.0 (`bb5d247a`, PRs #192–#193)

Ported on branch `t3/swiftui-3-0-feature-parity`:

- `ee052e15`: Photo Mechanic's older colour class names (Winner, Winner Alt, Superior,
  Superior Alt, Typical, Typical Alt, Extras) read as label colours (`ColorLabel::parse`).
  Rust's read-back check already compared labels as enums.
- `3272fab7`: a face review step that changes nothing forgets the "not this person" faces it
  queued for Known People (`FaceReview::recording`). Rust's Force Full jersey rescan was
  already full.
- `5faf6efe`: names Known People gives on its own keep the face queue's latest ⌘Z step
  (`apply_match_results_prioritizing`). Rust's jersey queue has its own revision, and a folder
  switch already resets the rematch signature, so neither needed a change.
- `f5e090df`: reviewed MCP team updates keep a category or emblem set while they waited unless
  the request changes them (`ReviewedChanges` in `src/team_review_queue.rs`). Unlike SwiftUI,
  the review sheet lists a category change only when approval will apply it.
- `d1cf944d`: What's New items for languages, face review and Teams, and the colour label note.
- `e9844dc1`: the Description Assistant is hidden until 3.1
  (`ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE`): the AI Draft buttons, Improve Descriptions
  with AI…, the VLM Develop advice button, its two Settings panes (also left out of Settings
  search, which SwiftUI still searches), and its What's New item. The caption language gets a
  picker under Left-to-Right Names.
- `l10n/swiftui.json` re-imported from the 3.0.0 catalog.

Nothing to port: `3df48a19` (data-language defaults). Rust's UI-language override lives in
SwiftUI's preferences domain, not its own, so `sys_locale` already reads the Mac's language
order. `565b7384` (AppKit menu-title matching) has no counterpart, since Rust dispatches
shortcuts through GPUI actions.

## Sync to SwiftUI main @ dd7cfe11 (PRs #186–#191)

Ported on branch `t3/swiftui-parity-recent-prs` (#190 was never opened):

- PR #186: receipts record accepted warnings as path-free
  `warning.<image-N|batch>.<rank>.<occurrence>` identifiers (`receipt_warning_identifiers` in
  `src/delivery_workflow.rs`), for plans from either app.
- PR #188: configurable colour label names (`src/metadata/label_names.rs`, Settings card in
  `src/settings_window/color_label_names.rs`), shared through SwiftUI's `colorLabelNames`
  default. Photo Mechanic names by default. Rust's old Photo Mechanic/Bridge switch in
  `settings.json` migrates once and is removed. Rust loads the names at launch and when
  Settings opens, so a change made in SwiftUI while Rust runs shows up only then.
- PR #187: Person Shown write status (`src/person_shown_status.rs`,
  `src/app/face_write_names.rs`) with the face bar badge and Write Names buttons. Write Names
  now records `appliedPersonShownNames` when the write is queued.
- PR #191: Write Names wording, click-to-select review card pictures (double-click opens),
  no preview tooltip in the face grid, sidebar hidden while the expanded face view is open.
  Each review answer still saves face data on the UI thread (~58 ms at 6,000 faces), and
  there is no spinner during Write Names.
- PR #189: optional team `category` (women/men/mixed) in team files and MCP team tools,
  `{team1}`, `{team2}`, `{match}`, `{teamCategory}` variables (`src/sports_match_variables.rs`),
  category control, rename hint and badges in the Teams library, and the expanded face view's
  match row with quick pick (`src/match_quick_pick.rs`, `src/app/match_row.rs`). Sort and
  sharpness moved to the window toolbar (`src/app/face_toolbar_controls.rs`). The affix rules
  editor has no sample-value preview.

## Sync to SwiftUI main @ 76156ef1 (PRs #183–#185)

Ported on branch `t3/sync-swiftui-latest-prs`:

- `ebe7aff1` Team emblems (`src/team_emblem.rs`, `src/app/team_emblem_view.rs`, editor in
  `src/app/ui_team_emblem_editor.rs`), MCP emblem support, the larger Teams manager, and the
  app side of SwiftUI's AI-client team import review queue (`src/team_review_queue.rs`,
  `src/app/ui_team_import_review.rs`) with the pending-imports banner and badge.
- PR #183: face queue "Decide later" (L) and target-group notes, held order under the active
  card, jersey-queue order hold and "Name player…" (P), Match Setup in the Face lens, Known
  People matching that prefers the folder's own people, Delete Jersey Data…, scan without a
  confirmation dialog plus "Rescan Faces + Jerseys (Force Full)", key-cap fixes.
- PR #184: player suggestions from shirt numbers in face review (keys 2–4), hover previews,
  wider main-face framing.
- PR #185: UI localization in nb, de, fr, es and zh-Hans, reusing SwiftUI's catalog. See
  [../localization.md](../localization.md).

The face bar's Scan button follows SwiftUI's configured scan (`src/app/face_bar_scan.rs`):
Faces and Jerseys toggles beside it, a click scans only new photos, Option+click (Alt+click
off macOS) forces a full rescan, and right-click opens the rescan menu. Rust's force-full
keeps named and edited detections, where SwiftUI deletes the folder's face data first.

The menu's "Review Authorized Face Scan…" is SwiftUI's native face-scan review
(`src/face_scan_review.rs`, `src/app/face_scan_review_sheet.rs`). It prepares the open folder,
if it's inside an MCP-authorized root, and shows its exact photo list for explicit consent.
The review expires after five minutes and is rechecked before the scan starts. The scan
records a receipt in SwiftUI's `Automation/FaceScanReceipts` archive, using the same format
and `flock`.

Known gaps: Face-scan requests from AI clients aren't handled. SwiftUI's helper keeps them in
its request archive and hands them to the app over a code-signed local socket, and admitting
one writes the shared `Automation/Operations` registry. Rust has neither, so Rust receipts
have no operation-registry entry. A reviewed Rust scan also doesn't re-check the folder
before each save, as SwiftUI's anchored scanner does. Rust's own MCP helper refuses team
writes while Teams iCloud sync is on instead of queuing them for review as SwiftUI's helper
does. Analysis reports and other exported text keep fixed English date and number formats.
