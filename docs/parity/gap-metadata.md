# Gap analysis: Metadata panel: inline @/# mentions, variable provenance, left-to-right names, dictation, white balance (SwiftUI 8fce56c6 → Rust)

**Repositories**
- Reference: the SwiftUI repo (`Aagedal-Photo-Agent`) at `main` 8fce56c6 (merge of PR #180). Rust claims parity up to PR #170 (merge `d5e409c9`), so this report covers `d5e409c9..8fce56c6`.
- Rust: this repo at `d82ec72` (branch `t3/rust-swiftui-parity`).

**Path conventions.** SwiftUI paths are relative to `Aagedal Photo Agent/`. `Tests/` means `Aagedal Photo Agent Tests/`. Rust paths are relative to the worktree root.

**Abbreviations**

| Abbreviation | File |
|---|---|
| IMS | `Services/InlineMentionService.swift` |
| MP | `Views/Metadata/MetadataPanel.swift` |
| CWV | `Views/Metadata/CaptionWorkspaceView.swift` |
| CST | `Models/CaptionWorkspaceSpeedTools.swift` |
| VP | `Models/VariableProvenance.swift` |
| PTV | `Views/Metadata/ProvenanceTextView.swift` |
| MVM | `ViewModels/MetadataViewModel.swift` |
| DTV | `Views/Metadata/DescriptionTranscriptionView.swift` |
| DDM | `ViewModels/DescriptionDictationModel.swift` |
| VMTS | `Services/VoiceMemoTranscriptionService.swift` |
| DLM | `Models/DevelopLayerMerge.swift` |
| WBC | `ViewModels/DevelopWhiteBalanceSessionCoordinator.swift` |

**Commits in scope**

| Area | Commits |
|---|---|
| Inline @/# mentions | 3d72cbcf (Headline @, faces, `@lr`, previous-photo strip, ⌃⇧P), f4486458 (Space confirms the first match), e6e0d308 (`@all` everyone row), d1e9d8ff (dedupe names on write) |
| Team and slot codes (shared with the teams analyst) | 66d21f4b, 0375b71d |
| Variable provenance | 69b0fbd4 |
| Left-to-right names | c143b45c (phrase, variable and settings only; jersey placement is in the sports report) |
| Dictation | PR #179: 8ca8b5bb, bde73799 |
| White balance | PR #180: 8551e6d6 |

**Face and jersey flags.** Items marked **[FACE]** need per-photo named face boxes. Rust has these (`src/faces.rs`, `src/app/faces_teams.rs`). Items marked **[JERSEY]** need confirmed jersey-number people. Rust has no such data; see the sports report. Where an item marked [JERSEY] can ship without jersey data, it keeps a hook for it.

---

## 0. Summary

| Area | Rust today | Gap |
|---|---|---|
| Mention engine: codes, slot badges, macros (`@lr`, `@all`), code-only rows | Name matching only | **Large.** No codes, badges, macros or numeric sort. |
| Space confirms the first match (f4486458) | Old rule (`input.rs:1222`) | Small |
| Headline @ | Description and Extended Description only | Small to medium |
| Face candidates F1..Fn, `@lr`, `@all` | None | Medium. **[FACE]** |
| Priority strip (toggle, expands during @, code highlight) | Add-only chips | Medium |
| Previous-photo strip, Copy all, ⌃⇧P "Copy People Only" | None. Rust ⌃⇧P runs the *full* Copy Previous. | Medium. **Shortcut collision.** |
| Caption workspace face chips, L→R button, ⌃⌥1–9 / ⌥1–9, numbered overlays | Plain L→R text readout | Medium. **[FACE]** |
| Left-to-right names style ("Fra venstre:", conjunction, settings) | None. `{personsLeftToRight}` is English-only. | Small to medium |
| Dedupe names on write (d1e9d8ff) | Mostly deduped already | Small: add one test and one dedupe step |
| Variable provenance: empty-anchor slot, move, nudge, drag | Diff-based edits, no slots, no inline anchors | Model: medium. Inline UI: large (optional). |
| Description dictation (PR #179) | **Nothing.** No microphone capture. FFmpeg Whisper exists for voice memos only. | Large |
| Template and paste white balance (PR #180) | Structurally immune (one relative WB model) | Small: regression test. Optional RAW Kelvin interop (M/L). |

---

## 1. SwiftUI spec (source of truth)

### 1.1 Mention engine (IMS)

**New candidate fields** (IMS:36-47):
- `shortcutCodes: [String]`, stored trimmed and lowercased.
- `slotBadge: String?`
- `metadataPersonNames: [String]?`. When set, the row is a *macro* row (`@lr`, `@all`).
- `isCodeTriggeredOnly: Bool`
- `isListedWithoutQuery: Bool`

`InlineMentionMatch` mirrors these and adds `matchedByCode: Bool` (IMS:114-119).

**`insertionText(for:)`** (IMS:169-190):
- Person, Space: `"value "`.
- Person, Enter: `"title value"`. Macro rows: `value` only.
- Person, Tab: `title` (or the value when there is no title). Macro rows: `value`.
- `addsToMetadata` is true **only for Enter** (IMS:196).

**Candidate merging** (dedup across sources):
- Badge: when both candidates have one, the badge from the lower `sourcePriority` wins. Otherwise keep the existing badge or adopt the candidate's.
- Codes: union of normalized codes.
- `isCodeTriggeredOnly`: AND of both.
- Dedup key: `canonicalKey` for normal rows; `"<macro>|<firstCode>"` for macro rows (IMS:534).

**Ranking** (IMS:604-815). `needle = normalized(query)`, the existing search fold.
1. Empty needle: skip code-only rows, except rows with `isListedWithoutQuery`.
2. Exact code match: `matchClass = -1`, tier 0, `matchedByCode = true`.
3. Code prefix match: `matchClass = 0`. Tier 1 for macro rows; otherwise tier 0 when the matched code ends in a digit, else tier 1. `matchedByCode = true`.
4. If no code matched and the row is code-only, skip it.
5. Name and title matching as before: class 0 with tiers 0/1/2; title-only matches are class 1.
6. Sort by class first.
   - When both rows matched by code: tier, then `trailingNumericSortKey` (the trailing digits as an Int; `Int.max` if there are none), then matched code length, then source priority, then original order.
   - Otherwise: memory count, last-used, tier, source priority, order, key.
7. Empty needle: if the listed-without-query row lands at index ≥ limit, move it to `limit - 1`.
8. Default limit: **8** (IMS:334, IMS:390).

**`everyoneInPhotoCandidate`** (IMS:355):
- `names` = face names followed by Person Shown, trimmed and deduped by `canonicalKey` (case-insensitive, diacritic-preserving).
- Return nil when `names.count <= 1` and there are no faces.
- Row: value `CaptionNameListFormatter.joined(names, style)`, codes `["all"]`, badge "All", `metadataPersonNames = names`, code-only, `isListedWithoutQuery = names.count > 1`, `sourcePriority = 1`, label `"\(n) in photo"`.

**Memory.** A selection is recorded only when the query is non-empty **and** `!matchedByCode` (MP:1506).

### 1.2 Candidate sources (MP:1284-1470, `inlineMentionSuggestions`)

Person candidates, in this order:
1. **Faces**, from confirmed people ordered left to right: one row per face.
   - Code `f{i}`, badge `F{i}`, priority 0.
   - Label "Face · L→R". When the person was placed by jersey number: "Number · L→R" **[JERSEY]**.
2. **`@lr`**: value `CaptionNameListFormatter.format(names, includeDirectionPrefix: true)`, code `lr`, badge "L→R", `metadataPersonNames` = face names, code-only, priority 0, label "N person" / "N people". **[FACE]**
3. **Person Shown**: priority 1, label **"In photo"** (renamed from "On photo"). Keyword rows use "In photo" too.
4. **Everyone row** (§1.1).
5. **Folder slots**: codes `slot.shortcutCodes`, badge `slot.slotBadge`, priority 2, label = the badge, or "Mission".
6. **Person Names**: priority 3.
7. **Quick list**: priority 4.
8. **Known People**: priority 5.

**Accepting a macro row with Enter** (`handleInlineMentionAccepted`, MP:1501-1530):
- Expand each name through `StructuredKeywordService.personShown.activation(forName:)` if it has one.
- Append all values to Person Shown.
- Add the side keywords for every activation.

### 1.3 Text editor behaviour

**Headline @** (3d72cbcf):
- `EditableTextField` takes an optional inline-mention provider. With one, it uses `ProvenanceTextView(isSingleLine: true)` (MP:5311): height 24, newlines in replacements become spaces, and Shift-Return inserts nothing.
- Headline wiring: MP:2689.
- `onInlineMentionQueryChanged` publishes the active person query to `activePersonMentionQuery` (MP:190). The priority strip uses it.

**Space** (f4486458): while the popover is active, Space confirms the highlighted row. The old condition (non-empty query, or the selection was moved) is gone. The popover is active on a bare `@` too, because of empty-needle listing. → still keeps the literal `@`.

**Popover rows:**
- The slot badge replaces the person or number icon: a monospaced `caption2` semibold capsule with a 0.14 opacity background.
- Macro rows may wrap to 2 lines.

**Popover footers:**
- Macro row: "Space text · ↵ text+tag all · → keep @"
- Person with title: "Space name · ↵ title+tag · ⇥ title · → keep @"
- Person: "Space name · ↵ name+tag · → keep @"
- Keyword: "Space text · ↵ text+tag · → keep #"

### 1.4 Person Shown priority strip (MP:467-760)

- Shows **all** slots, including people already in Person Shown (checkmark, secondary style).
- Click toggles: removes the person if present, otherwise adds them with structured activation.
- **Expanded while a person @ query is active:**
  - Accent-coloured header plus the hint "Type @# or name".
  - Limit 24 instead of 12; larger fonts.
- Highlighting:
  - Exact code match: filled accent badge and a 1.5 pt stroke.
  - Partial match: 0.18 background.
  - Non-matches: opacity 0.35 when the query is non-empty.
- Each chip shows the slot number, the name, and `@rosterTag`.
- Tooltip: "Name · @1, @vg7 · Click to add/remove from Person Shown".
- `FolderPrioritizedSlot.visible(limit)` keeps staff rows (0375b71d).

### 1.5 Previous-photo strip (MP:768-800; ContentView:6457)

- Label "Previous photo" with the `arrow.uturn.backward` icon.
- **"Copy all (⌃⇧P)"** appears only when some previous-photo people are missing from the current photo. Tooltip: "Add all people from the previous photo to Person Shown without changing other fields".
- Chips show a plus, or a checkmark when the person is already present. Present chips are disabled. Clicking adds the person with activation expansion.
- `BrowserMetadataPanelHost` (ContentView:6457) provides:
  - `confirmedPeople`: single selection only, orientation-aware.
  - `previousPhotoPeople`: Person Shown of the item before this one in `visibleImages`.

### 1.6 Caption workspace speed tools (CWV, 3d72cbcf; c143b45c)

- `activeConfirmedPeople` (CWV:108) is crop-aware.
- **Face chips** "N Name": horizontal scroll, max width 340. Tooltip "Insert Name (⌃⌥N or @fN)".
- **"L→R" capsule button**: inserts the formatted list at the caret of the active Headline, Description or Extended Description, and adds everyone to Person Shown.
- **Shortcuts:**
  - ⌃⌥1–9 inserts face N anywhere.
  - ⌥1–9 does the same only when no text editor owns input.
  - Both ignore key repeats and IME marked text (CWV:1680).
- **⌃⇧P** runs `copyPreviousPeopleOnly` (CWV:1246): `CaptionCopyPreviousService` with `.persons` in append mode.
  - No previous photo: "There is no previous photo in the current order."
  - Nothing new: "The previous photo has no additional people to copy."
- The Copy Previous menu gains "Copy People Only (⌃⇧P)", disabled when the previous photo has no people.
- Face overlays show a 1-based index badge (yellow on black) before the name.

### 1.7 Left-to-right name style (CST, c143b45c)

**`CaptionNameListStyle`** (CST:112):

| Language | Direction phrase | Conjunction |
|---|---|---|
| Bokmål | "Fra venstre:" | "og" |
| Nynorsk | "Frå venstre:" | "og" |
| English | "From left:" | "and" |

- Custom values are trimmed. An empty custom value falls back to the language.
- `.current(language: .captionDefault())` (CST:134) reads `captionNameList.directionPhrase` and `captionNameList.conjunction` (`Models/UserDefaultsKeys.swift:205-206`). Both keys sync through `Services/PreferencesSyncService.swift`.
- `DescriptionAssistantLanguage.captionDefault()` (`Models/DescriptionAssistantRequest.swift:39`): the saved assistant language, otherwise the system default (nb/no → Bokmål, nn → Nynorsk, en → English, anything else → English).

**`CaptionNameListFormatter`:**
- `uniqueLeftToRightNames` (CST:148).
- `joined` (CST:163): "A, B og C".
- `format` (CST:172): adds the phrase only when there are 2 or more names.
- The Description Assistant's `personListing` (CST:200) is `"\(phrase) \(joined)."`.

**Ordering** (`CaptionConfirmedPersonOrdering`, CST:24):
- Named groups with valid geometry; rects mapped to the display orientation.
- Sort by midX ascending, then midY descending (Vision coordinates), then name.
- Jersey people are placed in the same sort **[JERSEY]**.

**Settings > Metadata > Variables: "Left-to-Right Names"** (`Views/Settings/SettingsView.swift:2162-2177`), between "List Variable Separators" and "Conditional Prefixes & Suffixes":
- TextField "Phrase", with the language's phrase as the prompt.
- TextField "Before last name", with the language's conjunction as the prompt.
- Example line: "<phrase> Kari Hansen, Per Olsen <conj> Anders Bakke".
- Caption: "Used when you type @lr in a caption and by the Description Assistant. Leave the fields empty to follow the assistant's caption language, now <lang>."
- New search terms: "Left-to-Right Names", "From left", "Fra venstre", "Phrase".

### 1.8 Dedupe names on write (d1e9d8ff)

- `MetadataPhysicalFieldMutation.persons(applyingTo:)` (`Services/MetadataFieldMutationWriteService.swift:33`) applies `.uniqued()` (exact match) to the add and replace results.
- Test (`Tests/MetadataFieldMutationWriteServiceTests.swift`): existing `["Kari","Kari","Ola"]` saves without the "isn't in the correct format" verification error and writes `["Kari","Ola", …]`.

### 1.9 Variable provenance (69b0fbd4)

**Model (VP):**
- `applyEdit(..., emptyAnchorInsertionIndex:)` (VP:246). For a pure insertion at an offset that holds K empty anchors, the first `index` anchors stay at the offset and the remaining K − index shift right with the inserted text.
- `moveEmptyAnchor(id:toLocation:in:)` (VP:369):
  1. Clamp the target to the text.
  2. If the target is inside a non-empty span, snap to that span's nearer boundary.
  3. Reinsert the anchor after spans that come before the target and after empty anchors already at the target, but before a non-empty span that starts at the target.
- `nudgeEmptyAnchor(id:direction:in:)` (VP:412): swap with a neighbouring anchor at the same location if there is one; otherwise move by one composed character (grapheme).
- `MVM.moveProvenanceSpan` (MVM:7418) applies the move and persists the sidecar.

**Editor (PTV):**
- `caretAnchorSlot` (PTV:1080). `PendingEdit` carries the insertion slot and the post-delete slot.
  - After a deletion: slot = number of anchors at the deletion start.
  - After an insertion: slot = 0.
- ←/→ step through the anchor slots at the caret when the overlay is visible and no popover is active (PTV:507).
- Clicking the left or right half of an anchor dot places the caret before or after it.
- Dragging starts after **4 pt** and shows a drop line plus a token pill (PTV:1191-1275, PTV:1427-1490).
- Hover card for empty anchors: ← and → nudge buttons, "Move to Caret", and the help text "…Drag the anchor dot or use ←/→ arrow keys to type before or after it."

**Tests** (`Tests/VariableProvenanceTests.swift`): `emptyAnchorCaretSlotPreservesOrder`, `moveAndNudgeEmptyAnchors`.

### 1.10 Description dictation (PR #179)

**Insertion rule** (`Models/DictationInsertion.swift`, 4 tests):
- Trim the dictated text.
- Prefix a space unless the character before the caret is whitespace or newline (or the caret is at the start).
- Suffix a space unless the character after is whitespace, newline, end of text, or one of `. , ; : ! ? ) ] } » ” ’`.
- A selection is replaced.

**Session** (`DescriptionQuickDictation`, DTV:20):
- Methods: `begin`, `startRecording` (auto-starts once per source), `stop`, `cancel`, `popoverClosed` (stops if recording; cancels if still starting).
- `finish` (DTV:85):
  - On error: show the error.
  - On empty text: "Nothing was heard. Try again a little closer to the microphone."
  - Otherwise insert. If insertion fails, copy to the clipboard and say "The selected photo changed while recording, so the text was copied to the clipboard instead of inserted."

**Popover:**
- Width 320, arrow on the top edge.
- Status titles: Listening…, Transcribing…, Starting…, Downloading model…, Getting ready…, Set up transcription, Ready to record.
- Summary line: "<Lang> · Apple Speech", "<Lang> · <model>", or "<Lang> · Custom Whisper".
- A gear button toggles the settings panel. The panel opens automatically when the provider is not ready (`checkReadiness`, DTV:378).
- Buttons by state:
  - Recording: Stop (Return, red `stop.circle.fill`) and Cancel (Esc).
  - Working: Cancel.
  - Idle: Record (Return; disabled when not ready) and Close (Esc).
- Settings panel: a Provider picker (Apple Speech / Whisper / Custom FFmpeg Whisper).
  - Apple Speech: Language picker; a Download button for the language asset.
  - Whisper: model picker (sections "Downloaded" and "Available to Download" with sizes; download hidden while recording), language picker, download progress with Cancel, and "This model isn't downloaded yet." with a "Download Model" button.
  - Custom: language picker and a setup note.

**Mic button** (MP:1833 `toggleDescriptionDictation`; popover at MP:2774), in the Description header:
- First click opens the popover and starts recording. A second click stops, inserts and closes.
- Icon: `mic.fill`, red while recording; a mini spinner while transcribing.
- Disabled while transcribing, and when not recording if the selection is a batch, still loading, or not exactly one photo.
- Tooltips: "Dictate into the description" / "Stop and insert the text".

**Insertion** (`insertDictatedDescription`, MP:1860):
- Guards: the same image, the same `editorBufferLoadID`, not a batch, not loading.
- If the Description text is unchanged since the click, insert at the caret captured then. Otherwise append.
- The insertion is a tracked provenance edit, followed by `markChanged` and `commitEdits`.

**Recording** (DDM):
- WAV, 16 kHz, mono, 16-bit little-endian, file name `dictation.wav`.
- Workspace directory created with mode 0700 under `realpath(NSTemporaryDirectory())` (`createWorkspace`, DDM:222; `realPath`, DDM:239). This fixes Whisper failing on the `/var` → `/private/var` symlink; there is a test for it.
- A global "Whisper busy" guard is shared with voice memos.
- Default provider: `.appleSpeech`.

**Apple Speech** (`AppleSpeechModels`, VMTS:422):
- Language list: the union of `SpeechTranscriber` and `DictationTranscriber` supported locales.
- Resolution tries `SpeechTranscriber` first, then `DictationTranscriber` with `[.punctuation]`.
- Segments are joined with a single space.
- The same code serves dictation and voice memos.

**Info.plist** (`Aagedal Photo Agent/Info.plist`):
- `NSMicrophoneUsageDescription`: "Record spoken descriptions and reporting notes for transcription."
- `NSSpeechRecognitionUsageDescription`: "Transcribe camera voice memos and dictated descriptions on this Mac."

### 1.11 Template and paste white balance (PR #180)

- `CameraRawSettings.whiteBalanceAdapted(forIncrementalTarget:keeping:)` (DLM:202):
  - Incremental target (non-RAW): drop absolute Temperature and Tint. If the source has no incremental values, keep the target's `whiteBalance` and incremental values.
  - RAW target: the reverse.
- Callers: `templateResult`, `pastedResult`, `pastedIntoEditorResult`, sidecar paste, batch capture, the MCP preview, and `Views/Browser/EditWorkspaceView.swift`.
- WBC:183 `clearForeignWhiteBalance` runs in `setDisplayedTemperature`/`Tint`, `resetTemperature`/`Tint` and `applyPickedWhiteBalance`.
- Tests: `templateWhiteBalanceMatchesTargetForm`, and `slidersDropForeignWhiteBalance` (after a stuck reset, `whiteBalance == nil`).

### 1.12 Team and slot codes (66d21f4b; the teams analyst owns the data model)

- `Team.taggingKey`: 2–4 ASCII letters, lowercased (`sanitizedTaggingKey`, `Models/TeamRecord.swift:184`).
- `MatchRoster.mentionTags` (`Models/MatchRoster.swift:100`): custom key + number, plus the fallback `h`/`a` + number (team mode) or `b` + number (event mode).
  - `taggedPlayers`: home before away, sorted by number.
  - `taggedStaff`: `{prefix}t{n}`.
- `FolderPrioritizedPeopleMerger.slots` (`Models/PlannedMission.swift:345`):
  - Order: mission people first (inheriting roster codes when matched), then roster players, then staff.
  - Codes: `["<slotNumber>"] + rosterCodes`.
  - `slotBadge`: "N", or "N · tag".
  - `matchesQuery` / `matchesCodeExactly`: PlannedMission:464, PlannedMission:492.
- `ApprovedListService.prioritizedSuggestions(prioritizedWithCodes:)` (`Services/ApprovedListService.swift:534`): exact code matches, then code-prefix matches, then name matches. A leading `@` is optional.

### 1.13 Other changes to MetadataPanel, MetadataViewModel, BrowserViewModel and ContentView (item 6)

- BrowserViewModel: 4fcf6041 and 6b98fe4e are face and jersey work (other analysts). 66d21f4b is §1.12.
- ContentView: 4fcf6041, 48c3006d, 6b98fe4e and ea503ea3 are face and sports work. c143b45c adds `confirmedNumbers` to the panel host's load key **[JERSEY]**.
- MetadataPanel 0375b71d: staff rows in `FolderPrioritizedSlot.visible`.
- MetadataViewModel: only 69b0fbd4 (§1.9).

### 1.14 Tests to port

**`Tests/InlineMentionServiceTests.swift`:**
- `@1` → Person 1, 10, 11, 12, in that order. `@12` → only Person 12.
- `@f2` → face 2 first. `@f` → faces in order. `@a` keeps Anders (a name match) first.
- `@all` and `@lr` rank first.
- Formatter: nb, nn and en; a custom style (Swedish "Från vänster:" / "och").
- Everyone row:
  - nil for a single name with no faces;
  - label "3 in photo";
  - face names come first;
  - with a crowded list there are still 8 rows, with the everyone row last;
  - "ingvild" does not match the group row.
- Slots: codes `["1","vg7","h7"]`, `["2","vg10","h10"]`, `["3","a9"]`. `@vg7`, `h10` and `3` each resolve.

**`Tests/CaptionWorkspaceSpeedToolsTests.swift`:** the 4 `DictationInsertion` tests, the realpath workspace test, and jersey ordering (sports report).

**`Tests/VariableProvenanceTests.swift`:** the two tests in §1.9.

**`Tests/MetadataFieldMutationWriteServiceTests.swift`:** the duplicate test in §1.8.

---

## 2. Rust today

### 2.1 Mentions: faithful to PR #170, nothing newer

**`src/inline_mentions.rs`:**
- `InlineMentionCandidate` (:48; `person()` :66) has no codes, badge, macro, code-only or listed fields.
- `InlineMentionMatch` (:126) and `insertion_text` (:158) have no macro handling.
- `lookup_inline_mentions` (:452) and `rank_inline_mentions` (:476): `Scored { match_class: u8 }` (:679) cannot hold −1. The sort (:779) has no code tier, no numeric key and no listed-row pinning.
- The memory store and `active_inline_mention_query` (:334) are already faithful.

**`src/app/mod.rs`:**
- `inline_mention_lookup_state` (:2598): sources are On photo (0), Mission/Roster (1), Person Names (2), Folder (3) and Known People (4).
  - Labels still say "On photo".
  - No faces, slots, `@lr` or `@all`.
  - The limit is already 8.
  - The source priorities differ from Swift's 0–5 ordering; see work item M1.
- `active_inline_mention_query_for_input` (:2580): Description and ExtendedDescription only.
- `apply_inline_mention` (:2773) records memory whenever the query is non-empty, with no `matched_by_code` check. It handles multi-name tagging only for Person Names expansion.

**`src/app/input.rs`:**
- :1185-1257: the popover key handling. Space still requires `!query.is_empty() || self.inline_mention_moved` (:1222).
- Mention reset (:1288) and hint sync (:1402) are limited to the two Description fields.

**`src/app/ui_inspector.rs`:**
- `render_inline_mention_popover` (:3494): no badge capsule, and the footer text differs.
- Headline box (:1468-1475) has no popover. Description is at :1491-1515; ExtendedDescription at :2753-2775.
- The `field_header` closure (:69) holds only the variable `{}` button. The mic button goes here.
- Person Shown suggestions (:193-222) hide people already present and have no codes. Priority chips are at :2560-2650: add-only, no expansion, no highlighting.
- The caption workspace reuses the inspector through `render_metadata_inspector_inner(true)` (`src/app/ui_viewports.rs:1731`), so editor work carries over.

**Other files:**
- `src/app/mention_hint.rs`: the missing-list hint, limited to the Description fields.
- Folder people: `src/app/browser.rs:514` `prioritized_folder_people` → `src/planning.rs:494` `merge_mission_and_roster_people`. No slot numbers or codes.
- `src/planning.rs:567` `prioritized_suggestions`: no codes.
- `src/teams.rs:46` `Team` has `short_code` (2–5 characters, used for `\code\` replacement) but no `tagging_key`. Member numbers are strings.
- `MatchSetupConfig` (`src/teams.rs:972`) has TeamMatch and IndividualEvent modes with home, away and event ids. App state: `src/app/mod.rs:621`. The sports report says this is saved but never loaded; that must be fixed before roster codes work.

### 2.2 Caption workspace

- `src/app/ui_viewports.rs:915` `render_caption_center`:
  - Computes a left-to-right list inline from `bbox.x` (:947-973).
  - Shows it as a plain text readout (:1330-1346).
  - No chips, no L→R button, no ⌃⌥digits. Face overlays (:121-400) have no index badge.
- `src/app/loupe_compare.rs:94` `copy_previous_photo_metadata`: Fill Empty and Replace modes. No people-only mode.
- `src/faces.rs:718` `named_persons_left_to_right` sorts by `center_x`, with no midY or name tie-break and no orientation mapping.
- `src/app/faces_teams.rs:495-525` applies named faces left to right with case-insensitive dedupe.
- `src/templates.rs:856` `format_persons_sentence`: a Rust-only `{personsLeftToRight}` variable using an English Oxford comma. It does not exist in Swift. Keep it, but switch it to the new style (M5).

### 2.3 Caption language and settings

- No Description Assistant caption language exists. `VlmSettings` is at `src/ai_assist.rs:94`, and nothing equivalent to `personListing` exists.
- Settings: `src/settings_window/general_meta.rs:1569` `render_metadata_variables_subtab`. List Variable Separators is at :1629-1631 and Conditional Prefixes & Suffixes at :1821. Search terms live in `src/settings_window/mod.rs:213`.
- Persistence: `src/templates.rs:2513` `WorkspaceSettings` (settings.json; `user_initials` lives here). Device sync already includes settings.json (`src/device_sync.rs:179`), which matches Swift's PreferencesSyncService.

### 2.4 Dedupe names on write

- `add_person_in_form` (`src/types.rs:1652`) and `PhotoMetadata::add_person` (`src/metadata/model.rs:438`) both dedupe case-insensitively.
- Batch `write_into` (`src/types.rs:2073-2086`) keeps duplicates that already exist in the target.
- Rust has no write-verification step, so it never had Swift's "isn't in the correct format" failure.
- **Verdict:** low priority. Add an exact-match dedupe in `write_into` and a test.

### 2.5 Variable provenance

- `src/variable_provenance.rs`:
  - `FieldVariableProvenance` (:456): `new` sorts stably by location and length.
  - `apply_text_change` (:599) is diff-based (common prefix and suffix) and has no anchor-slot input. Empty anchors at the insertion offset always stay left.
  - No move or nudge. `detach_span` is at :677.
- `src/app/mod.rs:2319` `track_provenance_for_form_edit` is the only edit hook.
- The provenance "overlay" is a list panel (`src/app/ui_inspector.rs:1104-1330`) with Update and Detach buttons. There is no inline anchor rendering in `src/ui/text_input.rs` (`TextFieldBuffer` :37, `insert_str` :174).
- Offsets: provenance uses UTF-8 bytes, the cursor uses char offsets, and Swift uses UTF-16. Ported tests must convert.
- `src/app/batch_ops.rs:968` `insert_variable_token` shows how to insert at the caret, but it does not track provenance.

### 2.6 Dictation and transcription

**Nothing exists for dictation.** There is no microphone capture, no mic button and no popover.

What Rust has today for transcription, used for voice memos only:
- `src/voice_memo.rs`:
  - `TranscriptionSettings` (:18).
  - `build_ffmpeg_whisper_vad_args` (:332): an external **FFmpeg 8+** binary with the `whisper` audio filter, a user-provided GGML model path, and Silero VAD.
  - `transcribe_voice_memo_with_ffmpeg` (:404) writes into `std::env::temp_dir()`, **not canonicalized**. This is the same `/var` symlink bug Swift fixed.
  - `discover_shared_whisper_models` (:562).
- `src/settings_window/transcription.rs:75` `render_transcription_tab`.
- Not present: Apple Speech, a managed Whisper model catalog or downloader, `cpal`, `hound`, `whisper-rs`.
- Available as transitive dependencies: `objc2`, `block2` (raw `objc_msgSend` is used in `src/macos_edr.rs`), `unicode-segmentation`, `sys-locale`.
- No form load-generation counter exists. Equivalent points: `sync_form_from_selection` (`src/app/map_geo.rs:5`) and `maybe_auto_save_dirty_form` (`src/app/browser.rs:1408`).
- No app bundle or Info.plist, so macOS TCC microphone and speech prompts have no usage strings.

### 2.7 White balance

- One relative model: sliders −100..100, Bradford gains around a 5500 K reference.
  - `src/edits.rs:1644`: `temperature` / `tint` on `EditSettings`.
  - `src/edits.rs:6617` `temperature_slider_to_kelvin`, `:6664` `kelvin_tint_to_wb_gains`, `:6894` the renderer.
- Write: always `crs:IncrementalTemperature` / `IncrementalTint`, for every file type (`src/metadata/xmp.rs:2178`).
- Read: incremental values win. Absolute Kelvin is converted to a relative value via a mired delta from AsShot, or from 5500 K when AsShot is missing (`src/metadata/xmp.rs:131-155`).
- Templates and paste copy the whole struct: `src/templates.rs:2704`, `:2731` (`DevelopTemplate::apply_to`); `src/app/editor.rs:516`, `:850`, `:864`.
- **Verdict:** the PR #180 bug (a RAW template's absolute WB stuck on a JPEG, or the reverse) cannot occur, because Rust has only one WB form.
- **Interop gap (pre-existing):**
  - For RAW files Rust writes Incremental values. ACR and Lightroom ignore those for raw files, and so does Swift.
  - Rust misreads Swift's absolute Kelvin on RAW when AsShot is missing.
  - Fixing this needs as-shot Kelvin from the decoder (rawler), which Rust does not extract.

---

## 3. Work items (prioritized)

Sizes: **S** ≤ 1 day, **M** 2–4 days, **L** ≥ 1 week.

### M1. Mention engine: codes, slot badges, macro rows, everyone row (P0, M)

**What to build:**
- Extend `InlineMentionCandidate` and `InlineMentionMatch`:
  - `shortcut_codes: Vec<String>` (normalized)
  - `slot_badge: Option<String>`
  - `metadata_person_names: Option<Vec<String>>`
  - `is_code_triggered_only: bool`
  - `is_listed_without_query: bool`
  - on the match: `matched_by_code: bool`
- Port the merge rules: badge precedence, code union, AND of code-only, the `"<macro>|<firstCode>"` dedup key.
- Port the ranking (§1.1): change `match_class` to `i8`; add the code tier, `trailing_numeric_sort_key` (`u64::MAX` when there are no digits), matched code length, the code-only skip, and listed-row pinning at `limit - 1`.
- `insertion_text`: Enter and Tab return the plain value for macro rows.
- Add `everyone_in_photo_candidate(face_names, person_shown, style)`.
- `apply_inline_mention`:
  - Skip memory when `matched_by_code`.
  - For macro rows on Enter, append every name with Person Names activation and side keywords (MP:1501-1530).
- Rename "On photo" to "In photo" (persons and keywords).
- Re-map source priorities to Swift's: faces 0, Person Shown 1, slots 2, Person Names 3, quick list 4, Known People 5. Rust has no "quick list" source; leave a gap at 4.

**SwiftUI refs:** IMS:36-47, IMS:114-119, IMS:169-196, IMS:334-390, IMS:534, IMS:604-815; MP:1284-1530.

**Rust insertion points:** `src/inline_mentions.rs` (:48, :66, :126, :158, :452, :476, :679, :779); `src/app/mod.rs:2598`, `src/app/mod.rs:2773`.

**Data model changes:** in-memory only.

**Apple-only APIs:** none. The search fold already exists; `canonicalKey` is the case-insensitive, diacritic-preserving key. Use `to_lowercase()` without stripping diacritics.

**Dependencies:** M5 (the style used to join the everyone row). Faces (M4) and slots (M7) plug in as sources afterwards.

**Tests:** port the mention tests listed in §1.14. Use synthetic slots for the code tests.

### M2. Space confirms the first match (P0, S)

- Remove the `!query.is_empty() || inline_mention_moved` condition at `src/app/input.rs:1222`, and the comment above it. The `inline_mention_moved` field may then be unused.
- Make sure → (Right) still dismisses and keeps the literal `@` / `#`.
- SwiftUI ref: f4486458.
- Data model: none. Apple-only: none. Dependencies: none.

### M3. Headline @ mentions (P0, S/M)

**What to build:**
- Add `Headline` to `active_inline_mention_query_for_input` (`src/app/mod.rs:2580`), the mention reset (`src/app/input.rs:1288`) and hint sync (`src/app/input.rs:1402`).
- Attach the popover to the Headline box (`src/app/ui_inspector.rs:1468-1475`).
- Single-line rules:
  - Replace newlines with spaces in the inserted text.
  - Shift-Return must not insert a newline. Check how Headline handles Return today.
- Publish the active person query, for example `App::active_person_mention_query: Option<String>`, derived each render from the focused field. The priority strip (M8) reads it.
- Extend `src/app/mention_hint.rs` to Headline.

**SwiftUI refs:** MP:190, MP:2689, MP:5311 (`isSingleLine`).

**Rust insertion points:** the files named above.

**Data model:** none. **Apple-only:** none. **Dependencies:** M1 is recommended first, but not required.

### M4. Face candidates, `@lr`, and confirmed-people ordering (P1, M) [FACE] [JERSEY hook]

**What to build:**
- A shared helper `confirmed_people_left_to_right(path, orientation, crop) -> Vec<ConfirmedPerson { name, rect, source: Face | Number }>` that replaces both `src/faces.rs:718` and the inline sort at `src/app/ui_viewports.rs:947-973`.
  - Sort by mid-x ascending, then mid-y (top-left origin, so ascending y is the Swift "midY descending"), then name.
  - Map rects to the display orientation. Apply the caption crop in the caption workspace only (CWV:108).
  - `source: Number` is the hook for the sports analyst's jersey people.
- Feed the helper into `inline_mention_lookup_state`:
  - Face rows: code `f{i}`, badge `F{i}`, priority 0, label "Face · L→R" or "Number · L→R".
  - The `@lr` macro row.
  - The everyone row from M1.
- Single selection only; return nothing for a batch (ContentView:6457).

**SwiftUI refs:** MP:1284-1340; CST:24-110; ContentView:6457.

**Rust insertion points:** `src/faces.rs:718`, `src/app/faces_teams.rs:495-525`, `src/app/mod.rs:2598`, `src/app/ui_viewports.rs:947-973`.

**Data model:** none. Faces are already stored.

**Apple-only:** none.

**Dependencies:** M1, M5. Jersey people come from the sports work.

### M5. Left-to-right name style, caption language, and settings section (P1, S/M)

**What to build:**
- In a new `src/caption_names.rs` (or inside `src/templates.rs`):
  - `CaptionLanguage { Bokmal, Nynorsk, English }` with `system_default()` from `sys-locale` (nb/no → Bokmål, nn → Nynorsk, otherwise English).
  - `CaptionNameListStyle { direction_phrase, conjunction }` and `resolve(custom_phrase, custom_conj, lang)`.
  - `unique_left_to_right_names`, `joined`, and `format(include_direction_prefix)`. The phrase is added only for 2 or more names.
- Add `WorkspaceSettings.caption_name_list_direction_phrase: String` and `caption_name_list_conjunction: String`, both `#[serde(default)]`. They sync through settings.json.
- If a Description Assistant caption language is ever added (`src/ai_assist.rs:94`), `captionDefault` should read it. Until then use the system default and say so in the caption text.
- Settings card "Left-to-Right Names" between the separators card (`src/settings_window/general_meta.rs:1629`) and the conditional card (:1821):
  - two text inputs with placeholder prompts;
  - the live example line;
  - the caption text from §1.7.
- Add the search terms to `src/settings_window/mod.rs:213`.
- Switch `format_persons_sentence` (`src/templates.rs:856`) to `joined` with the style's conjunction. It is Rust-only, so this is optional, but it removes the English-only Oxford comma.

**SwiftUI refs:** CST:112-200; `Models/DescriptionAssistantRequest.swift:39`; `Views/Settings/SettingsView.swift:2162-2177`; `Models/UserDefaultsKeys.swift:205-206`.

**Data model:** two new settings fields.

**Apple-only:** `Locale.preferredLanguages` → `sys-locale` (already a transitive dependency; make it direct).

**Dependencies:** none.

**Tests:** the nb, nn and en formatter tests and the custom Swedish style.

### M6. Popover badge capsule and footers (P1, S)

- In `render_inline_mention_popover` (`src/app/ui_inspector.rs:3494`):
  - Render the `slot_badge` as a monospaced, small semibold capsule with a 0.14 alpha accent background, in place of the icon.
  - Let macro rows wrap to 2 lines.
  - Use the four footer strings in §1.3. Rust shows ⏎ / ⇥ glyphs; keep the Swift wording.
- SwiftUI ref: the popover row view in MP (3d72cbcf).
- **Dependencies:** M1.

### M7. Folder slots with codes and team tagging keys (P1, M) — coordinate with the teams analyst

**What to build:**
- Add `Team.tagging_key: Option<String>`: 2–4 ASCII letters, lowercased (`sanitizedTaggingKey`).
  - Keep `short_code` for `\code\` replacement.
  - A team-editor field; the teams report owns that.
- `MatchRoster::mention_tags`: the custom key + number, plus `h`/`a` + number (team mode) or `b` + number (event mode). Staff get `{prefix}t{n}`.
- Extend `merge_mission_and_roster_people` (`src/planning.rs:494`) into `slots()`:
  - `slot_number`, `codes = [slot_number] + roster codes`, `badge = "N"` or `"N · tag"`.
  - Mission people inherit roster codes when matched.
  - Staff are kept by `visible(limit)`.
- Add a code-aware path to `prioritized_suggestions` (`src/planning.rs:567`): exact code, then code prefix, then name, with an optional leading `@`.
- Feed the slots into the mention source at priority 2.

**SwiftUI refs:** `Models/TeamRecord.swift:184`, `Models/MatchRoster.swift:100`, `Models/PlannedMission.swift:345-492`, `Services/ApprovedListService.swift:534`.

**Rust insertion points:** `src/teams.rs:46`, `src/teams.rs:972`; `src/planning.rs:494`, `src/planning.rs:567`; `src/app/browser.rs:514`; `src/app/mod.rs:2598`.

**Data model:** `Team.tagging_key` (serde default); a slot struct.

**Apple-only:** none.

**Dependencies:** loading MatchSetup (sports report), M1.

**Tests:** the slot code tests in §1.14.

### M8. Priority strip: toggle, expanded view during @, code highlighting (P2, M)

**What to build** at `src/app/ui_inspector.rs:2560-2650`:
- Show all slots, with a checkmark and secondary style for people already present.
- Clicking toggles: remove the person if present, otherwise add them with structured activation.
- When `active_person_mention_query` (M3) is set:
  - accent header plus "Type @# or name";
  - limit 24 instead of 12, larger text;
  - exact code match: filled accent badge and a 1.5 px border;
  - partial match: 0.18 alpha background;
  - non-matches: opacity 0.35 when the query is non-empty.
- Chip content: the slot number, the name, and `@rosterTag`.
- The tooltip from §1.4.

**SwiftUI refs:** MP:467-760.

**Data model:** none.

**Dependencies:** M3, M7. The toggle can ship without M7, using numbered mission and roster people.

### M9. Previous-photo strip, "Copy all", and People-Only copy with ⌃⇧P (P2, M)

**What to build:**
- `previous_photo_people`: Person Shown of the item before the current one in the visible order, for a single selection only.
- The strip below the priority strip: label, icon, and chips with plus or check (disabled when present).
- "Copy all (⌃⇧P)" shown only when some people are missing, with the §1.5 tooltip.
- `copy_previous_people_only` in `src/app/loupe_compare.rs`: append-only on persons, with activation expansion, and the two status messages from §1.6.
- Add "Copy People Only (⌃⇧P)" to the Copy Previous menu, disabled when the previous photo has no people.

**Shortcut collision (important):**
- In Rust, `primary = platform || control` (`src/app/input.rs:1016`). The global check at `src/app/input.rs:1075` would therefore treat ⌃⇧P as ⇧⌘P (full Copy Previous).
- On macOS, add a check for `control && !platform && shift && !alt && "p"` **before** :1075.
- On Linux and Windows, Ctrl is the primary modifier, so Ctrl+Shift+P must stay Copy Previous. Pick another default there, for example Ctrl+Alt+Shift+P.
- Register it as a new `ShortcutAction::CopyPreviousPeopleOnly` in `src/shortcuts.rs` (around :1007) so it appears in the shortcut editor.

**SwiftUI refs:** MP:768-800; ContentView:6457; CWV:1246.

**Rust insertion points:** `src/app/ui_inspector.rs` (after the strip at :2650), `src/app/loupe_compare.rs:94`, `src/app/input.rs:1075`, `src/shortcuts.rs`.

**Data model:** none.

**Dependencies:** none. M8 is nice to have first.

### M10. Caption workspace: face chips, L→R button, ⌃⌥1–9 / ⌥1–9, numbered overlays (P2, M) [FACE] [JERSEY hook]

**What to build:**
- Replace the plain readout (`src/app/ui_viewports.rs:1330-1346`) with:
  - horizontally scrolling "N Name" chips, max width 340, with the tooltip "Insert Name (⌃⌥N or @fN)";
  - an "L→R" capsule that inserts `format(.., true)` at the caret of the active Headline, Description or Extended Description (provenance-tracked, as in `insert_variable_token`) and appends everyone to Person Shown.
- Shortcuts:
  - ⌃⌥1–9 everywhere. Check `control && alt && !platform && !shift` **before** the ⌃1–9 template block (`src/app/input.rs:1088`, which already requires `!alt`).
  - ⌥1–9 only when `active_input.is_none()`.
  - Skip auto-repeat (`event.is_held`) and IME composition.
  - Linux and Windows: Ctrl+Alt is AltGr on many layouts. Consider using ⌥ digits only, or make it configurable.
- A 1-based yellow-on-black index badge before the name on the face overlays (`src/app/ui_viewports.rs:121-400`).

**SwiftUI refs:** CWV:108, CWV:1246, CWV:1680; the face overlay view.

**Rust insertion points:** `src/app/ui_viewports.rs:915-1346`, `src/app/input.rs:1088`, `src/app/batch_ops.rs:968` (pattern).

**Data model:** none.

**Dependencies:** M4, M5.

### M11. Provenance model: empty-anchor slot, move, nudge (P2, M)

**What to build** in `src/variable_provenance.rs`:
- `apply_text_change(..., empty_anchor_insertion_index: usize)`: a pure insertion keeps the first `index` co-located empty anchors left and shifts the rest.
- `move_empty_anchor(id, to_location, text)`:
  - clamp; snap out of non-empty span interiors to the nearer boundary;
  - reorder: after earlier spans and co-located empty anchors, before a non-empty span that starts at the target.
  - Rust keeps spans sorted and `new` sorts stably, so the reorder must preserve the vector order. Do not rely on `new`.
- `nudge_empty_anchor(id, dir, text)`: swap with a co-located neighbour, otherwise move one grapheme (`unicode-segmentation`).
- App methods: `move_provenance_span` and `nudge_provenance_span`, which persist the sidecar (as `MVM.moveProvenanceSpan`, MVM:7418).
- Track `caret_anchor_slot` on the text buffer: set to the number of anchors at the deletion start after a delete, and to 0 after an insert. Pass it through `track_provenance_for_form_edit` (`src/app/mod.rs:2319`).

**SwiftUI refs:** VP:246, VP:369, VP:412; MVM:7418; PTV:1080.

**Rust insertion points:** `src/variable_provenance.rs` (:456, :599, :677), `src/app/mod.rs:2319`, `src/ui/text_input.rs:37`.

**Data model:** the sidecar format is unchanged; only the order and location of anchors change.

**Apple-only:** none. UTF-16 offsets → byte offsets plus grapheme stepping.

**Dependencies:** none.

**Tests:** port `emptyAnchorCaretSlotPreservesOrder` and `moveAndNudgeEmptyAnchors`, converting offsets.

### M12. Provenance panel: nudge and Move to Caret (P3, S)

- In the provenance list panel (`src/app/ui_inspector.rs:1104-1330`), add ←, → and "Move to Caret" buttons to empty-anchor rows, using M11.
- Add the help text from the Swift hover card.
- **Dependencies:** M11.

### M13. Inline anchor rendering, ←/→ slot stepping, drag (P4, L, optional)

**Status (2026-12-31):** done in `src/app/provenance_anchors/inline_ui.rs`: hover card (180/40/220 ms timing, Update, ← / →, Move to Caret, Remove Anchor / Detach), click on either half of a dot, and drag with a 4 px threshold, drop line and token pill. Anchors are still drawn as `•` markers in the text rather than an overlay dot with a dashed tick.

**What to build:**
- Draw anchor dots inside `TextFieldBuffer`'s text layout.
- Clicking a dot's half places the caret before or after it.
- ←/→ cycle through the slots before moving the caret, when the overlay is visible and no popover is open (PTV:507).
- Drag with a 4 px threshold, a drop line and a token pill.
- Hover card.

**SwiftUI refs:** PTV:507, PTV:1080, PTV:1191-1275, PTV:1427-1490.

**Rust insertion points:** `src/ui/text_input.rs`, and the field render paths in `src/app/ui_inspector.rs`.

**Dependencies:** M11. This is a large custom GPUI text-rendering job. M12 covers the function without it.

### M14. Description dictation (P1 for macOS; phased; L overall)

**M14a. Core: insertion rule, session, mic button, popover (M):**
- `src/dictation.rs`:
  - `dictation_insertion(text, cursor, selection, dictated) -> (new_text, new_cursor)` per §1.10, with the 4 tests.
  - `DictationSession { state: Idle | Starting | Recording | Transcribing | Downloading, source: DictationSource { path, form_load_generation, original_description, cursor, anchor }, error }`.
- Add `form_load_generation: u64` to `App`, incremented in `sync_form_from_selection` (`src/app/map_geo.rs:5`). This replaces `editorBufferLoadID`.
- A mic button in the Description `field_header` (`src/app/ui_inspector.rs:69`):
  - red while recording, spinner while transcribing;
  - the disabled rules and tooltips from §1.10.
- An anchored popover, 320 px wide:
  - status title, summary line, gear button with the provider, language and model panel;
  - Return starts and stops; Esc cancels or closes.
- Insertion:
  - Guard on the same path, the same generation, a single selection, and not loading.
  - Insert at the captured caret if the description is unchanged; otherwise append.
  - Make it a provenance-tracked edit, mark the form dirty, then auto-save (`maybe_auto_save_dirty_form`, `src/app/browser.rs:1408`).
  - If the guards fail, copy to the clipboard with the §1.10 message.

**M14b. Capture (cross-platform, M):**
- `cpal` input stream, downmix to mono, resample to 16 kHz (`rubato`, or a simple linear resampler), write i16 LE with `hound`.
- Workspace: `std::fs::canonicalize(std::env::temp_dir())` plus a per-session directory with mode 0700. Apply the same canonicalization to `transcribe_voice_memo_with_ffmpeg` (`src/voice_memo.rs:404`) to fix the existing `/var` bug.
- A global "transcription busy" guard shared with voice memos.

**M14c. Transcription backends.** Today Rust has only external FFmpeg Whisper. Recommendation:
1. **FFmpeg Whisper (works now).** Run the existing `build_ffmpeg_whisper_vad_args` path (`src/voice_memo.rs:332`) on `dictation.wav`. This is "Custom FFmpeg Whisper" in Swift.
2. **Apple Speech (macOS default, L).** Build a small Swift static library through `build.rs` (`swiftc -emit-library -static` or `swift-rs`), exposing `@_cdecl` functions:
   - `apple_speech_supported_locales()` returns the union of `SpeechTranscriber.supportedLocales` and `DictationTranscriber.supportedLocales`.
   - `apple_speech_asset_status(locale)` and `apple_speech_install_assets(locale, progress_cb)` use `AssetInventory`.
   - `apple_speech_transcribe_file(path, locale, cb)` uses `SpeechAnalyzer` with `SpeechTranscriber`, falling back to `DictationTranscriber` with `[.punctuation]`, and joins segments with " ".
   - Requires macOS 26 at run time. Behind `#[cfg(target_os = "macos")]` with an availability check.
   - Fallback for older macOS: `SFSpeechRecognizer` with `SFSpeechURLRecognitionRequest` (`requiresOnDeviceRecognition`, `addsPunctuation`) through `objc2-speech`, or in the same Swift shim.
   - TCC: an unbundled binary needs an embedded Info.plist. Use `-sectcreate __TEXT __info_plist Info.plist` in `build.rs` / `.cargo/config.toml` with `NSMicrophoneUsageDescription` and `NSSpeechRecognitionUsageDescription` (the Swift strings in §1.10), plus `AVCaptureDevice.requestAccess(for: .audio)` / `SFSpeechRecognizer.requestAuthorization` through the shim.
   - Use the same backend for voice memos, matching Swift.
3. **In-process Whisper (all platforms, L).** `whisper-rs` (whisper.cpp; Metal on macOS, CPU/Vulkan elsewhere) with a managed model catalog: ggerganov `ggml-*.bin` and NbAiLab `nb-whisper` GGML for Norwegian. Download with SHA-256 pinning, using the existing downloader pattern. This replaces the Swift "Whisper" provider and closes the separate pre-existing gap of having no managed Whisper.

Defaults: macOS → Apple Speech when available, otherwise Whisper. Linux and Windows → in-process Whisper if a model exists, otherwise FFmpeg.

**SwiftUI refs:** `Models/DictationInsertion.swift`; DTV:20-400; DDM:1-260 (DDM:222, DDM:239); MP:1833-1900, MP:2774; VMTS:422; `Info.plist`.

**Rust insertion points:** new `src/dictation.rs`, new `src/audio_capture.rs`, new `src/apple_speech.rs` plus `macos/AppleSpeechShim.swift`; `src/voice_memo.rs`; `src/app/ui_inspector.rs:69`, `src/app/ui_inspector.rs:1491-1515`; `src/app/map_geo.rs:5`; `src/settings_window/transcription.rs:75` (shared provider and model settings); `build.rs`; `Cargo.toml` (cpal, hound, optionally whisper-rs and rubato).

**Data model:**
- `TranscriptionSettings`: `provider: AppleSpeech | Whisper | CustomFfmpeg`, `language`, `whisper_model_id`.
- App state: `form_load_generation`, `dictation: Option<DictationSession>`.

**Apple-only APIs → Rust replacement:**

| Apple API | Rust replacement |
|---|---|
| AVAudioEngine / AVAudioRecorder | `cpal` + `hound` |
| SpeechAnalyzer / SpeechTranscriber / DictationTranscriber, `AssetInventory` | Swift shim on macOS 26; `whisper-rs` elsewhere |
| SFSpeechRecognizer | `objc2-speech` or the shim |
| NSTemporaryDirectory + realpath | `canonicalize(temp_dir())` |
| NSPasteboard | GPUI `cx.write_to_clipboard` |

**Dependencies:** M11's slot handling makes the insertion edit fully faithful but is not required.

### M15. Dedupe names on write (P3, S)

- In batch `write_into` (`src/types.rs:2073-2086`), dedupe exact repeats in the resulting persons list, keeping the first occurrence.
- Add a test with an existing `["Kari","Kari","Ola"]`.
- Check the same in the MCP and template write paths.
- SwiftUI refs: `Services/MetadataFieldMutationWriteService.swift:33`; its test.

### M16. White balance: regression test (P3, S); optional RAW Kelvin interop (P4, M/L)

**Test:** applying a develop template saved from a RAW file to a JPEG, and the reverse, keeps one coherent relative WB, and a reset returns to as-shot (0/0). Write it against `DevelopTemplate::apply_to` (`src/templates.rs:2704`).

**Optional interop:**
- For RAW targets, write absolute `crs:Temperature` / `crs:Tint` as `WhiteBalance=Custom`, computed from as-shot Kelvin plus the slider. For non-RAW targets, keep Incremental values.
- On read, use as-shot Kelvin from rawler instead of the 5500 K fallback.
- Then port `whiteBalanceAdapted` semantics so a template moves between the two forms correctly.
- Rust: `src/metadata/xmp.rs:131-155`, `src/metadata/xmp.rs:2178`; `src/edits.rs:6617`; the RAW decoder.
- SwiftUI: DLM:202, WBC:183.

---

## 4. Implementation order and files touched

| # | Item | Size | Rust files |
|---|---|---|---|
| 1 | M2 Space confirms | S | `src/app/input.rs` |
| 2 | M5 Name-list style and settings | S/M | new `src/caption_names.rs`; `src/templates.rs` (`WorkspaceSettings`, :856); `src/settings_window/general_meta.rs`; `src/settings_window/mod.rs` |
| 3 | M1 Engine: codes, macros, everyone row | M | `src/inline_mentions.rs`; `src/app/mod.rs` |
| 4 | M6 Popover badge and footers | S | `src/app/ui_inspector.rs` |
| 5 | M3 Headline @ | S/M | `src/app/mod.rs`; `src/app/input.rs`; `src/app/ui_inspector.rs`; `src/app/mention_hint.rs` |
| 6 | M4 Face candidates and `@lr` **[FACE]** | M | `src/faces.rs`; `src/app/faces_teams.rs`; `src/app/mod.rs`; `src/app/ui_viewports.rs` |
| 7 | M15 Dedupe on write | S | `src/types.rs` |
| 8 | M14a + M14b + FFmpeg backend: dictation working end to end | M+M | new `src/dictation.rs`, `src/audio_capture.rs`; `src/voice_memo.rs`; `src/app/ui_inspector.rs`; `src/app/map_geo.rs`; `Cargo.toml` |
| 9 | M14c Apple Speech shim (macOS priority) | L | new `src/apple_speech.rs`, `macos/AppleSpeechShim.swift`; `build.rs`; Info.plist section; `src/settings_window/transcription.rs` |
| 10 | M9 Previous-photo strip and People Only (⌃⇧P) | M | `src/app/ui_inspector.rs`; `src/app/loupe_compare.rs`; `src/app/input.rs`; `src/shortcuts.rs` |
| 11 | M10 Caption chips, L→R button, ⌃⌥digits, overlay badges **[FACE]** | M | `src/app/ui_viewports.rs`; `src/app/input.rs`; `src/shortcuts.rs` |
| 12 | M7 Slots, codes and tagging keys (after the teams and MatchSetup work) | M | `src/teams.rs`; `src/planning.rs`; `src/app/browser.rs`; `src/app/mod.rs` |
| 13 | M8 Priority strip toggle and expansion | M | `src/app/ui_inspector.rs` |
| 14 | M11 Provenance model | M | `src/variable_provenance.rs`; `src/app/mod.rs`; `src/ui/text_input.rs` |
| 15 | M12 Provenance panel buttons | S | `src/app/ui_inspector.rs` |
| 16 | M16 WB regression test; optional RAW Kelvin | S; M/L | `src/templates.rs` tests; `src/metadata/xmp.rs`; `src/edits.rs` |
| 17 | M14c in-process Whisper with model catalog | L | `src/voice_memo.rs`; new `src/whisper_models.rs`; `src/settings_window/transcription.rs` |
| 18 | M13 Inline provenance anchors (optional) | L | `src/ui/text_input.rs`; `src/app/ui_inspector.rs` |

**Rationale:**
- Steps 1–7 are pure logic plus small UI, and they unlock the visible @ behaviour.
- Dictation comes next because it is the largest user-visible gap and macOS is the priority. The FFmpeg backend gives a working path before the Swift shim.
- The roster-code items wait for the teams and MatchSetup fixes.
- Provenance and WB items are polish.

**Conflict hot spots:**
- `src/app/ui_inspector.rs` and `src/app/input.rs` are touched by M3, M6, M8, M9, M10, M12 and M14. Serialize them, or split by region: popover around :3494, strips around :2560-2650, header at :69, keys at :1075-1100 and :1185-1290.
- `src/app/mod.rs:2598` is shared by M1, M4 and M7. Land M1 first.
