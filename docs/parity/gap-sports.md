# Gap analysis: Sports, jersey numbers, Teams and Match Setup (SwiftUI 8fce56c6 → Rust)

**Repositories**
- Reference: the SwiftUI repo (`Aagedal-Photo-Agent`) at `main` 8fce56c6. SwiftUI paths below are relative to `Aagedal Photo Agent/`, unless they start with `Tests/`, which means `Aagedal Photo Agent Tests/`.
- Rust: this repo at `d82ec72`.

**Abbreviations used in references**

| Abbreviation | File |
|---|---|
| FRVM | `ViewModels/FaceRecognitionViewModel.swift` |
| EFMV | `Views/Faces/ExpandedFaceManagementView.swift` |
| MSV | `Views/Teams/MatchSetupView.swift` |
| TLV | `Views/Teams/TeamsLibraryView.swift` |
| ST | `Tests/SportsTaggingTests.swift` |

**Scope.** This report covers the jersey engine (OCR, crops, association, colour clustering, number→player claims), the jersey review queue (behaviour and data, not layout), Teams, Match Setup, Planning team pickers, the tagging keys and caption features that use the roster, and the MCP team tools. The face grid and the face review queue are covered by another analyst. Where a sports feature lives inside the face grid (number tiles, group number badge, the yellow review-target outline), it is listed with a "coordinate" note.

## 0. Summary

Rust has a basic team library, a per-folder Match Setup that is saved but **never loaded**, and a "Jerseys & Clothing" modal.

- **Jersey modal.** It reads digits out of the existing caption, not the photo. It has no OCR, stores no number data, and has no review queue, colour clustering or claim model.
- **Missing jersey engine.** Everything in §1.1–1.7 is missing: tiled OCR, deduplication, torso association, CIELAB k-means, resolution, sticky decisions, auto-confirm, confirm placing the face in the face groups, undo, ordering, live review during a scan, and the `{number}` variable.
- **Match Setup and Teams.** Each is a simplified subset. Missing are:
  - in teams: kit colours beyond one, sport enum, staff, tagging keys, editing after creation;
  - in Match Setup: the searchable picker, sport filters and the kit check;
  - Person Names links;
  - in captions: `@lr` with numbers, a localized "From left:", `@all`;
  - in the MCP tools: correct keys, `create_team`, staff, revision checks, the write opt-in.
- **Recommended OCR approach.**
  - On macOS: Apple Vision `VNRecognizeTextRequest`, called through the raw objc FFI pattern already used in `src/faces.rs:1830-2183`.
  - On other platforms: PaddleOCR mobile detection and recognition ONNX models through `ort`, downloaded on demand with the existing pinned-SHA downloader. About 12.6 MB in total (§3.0, item S20).

## 1. SwiftUI feature spec (source of truth)

**Coordinate convention.** SwiftUI boxes are Vision-normalised with the origin at the **bottom left**, so `y` grows upward. Rust `FaceBox` is normalised with the origin at the **top left** (`src/faces.rs:78-91`); Vision boxes are flipped at `src/faces.rs:2146-2147`. Convert every formula below: "below the face" is `y + h` in Rust and `minY − …` in Swift. Store Rust number boxes top-left as well.

### 1.1 Jersey engine: OCR, colour, association

**When OCR runs.** Only as an explicit scan action.
- `detectionConfig` always sets `sportsModeEnabled = false` (FRVM:1079-1084). A face scan sets it from the jersey toggle (FRVM:1868).
- Settings keys (`Models/UserDefaultsKeys.swift:69-77`, read at FRVM:1081-1084):
  - `sports.ocrConfidenceThreshold`, default 0.5
  - `sports.numberMinHeightFraction`, default 0.02
- `sports.colorDistanceThreshold` is declared but unused. `sports.modeEnabled` is legacy.

**Working image.** A jersey scan decodes the high-detail working image: 4096 px long side instead of 2048, EXIF-oriented (`Services/FaceDetectionService.swift:11-17`, `:151-155`). Chest numbers are about 0.025–0.035 of image height; back numbers are about 0.07–0.11 (`:83-85`).

**`JerseyDetectionService.detectNumbers`** (`Services/JerseyDetectionService.swift:41-93`):
1. OCR the whole frame (`:50-54`).
2. OCR overlapping tiles of a **3×3 and a 4×4 grid**, 25 tiles (`:61-83`).
   - Each tile extends 15% of a tile size past its cell and is clamped to the unit square (`tileRegions`, `:151-167`).
   - Tiles are copied into a fresh, tightly packed bitmap (`materializeCrop`, `:174-209`). The Rust FFI already builds a fresh CGImage from owned bytes.
   - Boxes are mapped back from tile space to full-image space (`:71-76`, `:119-125`).
3. **Deduplicate** (`:216-241`):
   - Rank candidates two-digit first (value ≥ 10), then by confidence, then by box area.
   - Keep a candidate unless its box coincides with one already kept. Boxes coincide when they intersect **and** (either centre lies inside the other box, **or** IoU > 0.3).
   - Coinciding reads count as one number even when their values differ ("4" inside "14").
4. Drop boxes with height < `minHeightFraction` (`:87`).
5. Sample one colour per survivor (`:88-92`).

**OCR request** (`:99-134`):
- `VNRecognizeTextRequest`: `recognitionLevel = .accurate`, `usesLanguageCorrection = false`, `recognitionLanguages = ["en"]`.
- For each observation take `topCandidates(1)`. Keep it if confidence ≥ threshold **and** `parseJerseyNumber` succeeds.
- Vision only reports coarse confidences (about 0.3, 0.5 and 1.0; `:38-39`).

**`parseJerseyNumber`** (`:139-147`):
1. Trim whitespace.
2. Require 1–3 characters, with at most one non-digit.
3. Require exactly one digit run, of length ≤ 2, with value 0…99.

Tests (ST:313-328):

| Input | Result |
|---|---|
| `"14"`, `" 7 "`, `"c17"`, `"d7"`, `"#9"` | 14, 7, 17, 7, 9 |
| `"TO26"`, `"07.06.2026"`, `"026"`, `"100"`, `"ROAD"`, `""` | nil |

Dedup test (ST:330-357): `[4 inside 14, 7@0.5, 14, 7@1.0]` → `{14, 7@1.0}`.

**Colour sample** (`sampleDominantColor` and `medianColor`, `:247-331`):
1. Expand the number box by 60% in total and clamp it.
2. Draw the crop into 16×16 sRGB.
3. Skip pixels with alpha ≤ 16.
4. Take the per-channel **median**, giving `ColorRGB{r,g,b}` in 0…1.

The test "recovers a solid jersey colour" is at ST:553.

**Known limitation** (`:31-33`): outline or keyline digits are never proposed by Vision.

**Torso estimate** (`Services/ClothingFeatureService.swift:16-49`), in Vision coordinates:
- `gap = 0.2·faceH`, `torsoH = 1.5·faceH`, `torsoW = 1.8·faceW`.
- `torsoY = face.minY − gap − torsoH`, `torsoX = face.midX − torsoW/2`.
- Intersect with the unit square. Return nil if width ≤ 0.3·faceW or height ≤ 0.3·faceH.
- In Rust top-left terms: `torso.y = face.y + 1.2·face.h`.

**Rust caveats:**
- Vision face boxes are padded by +12% on each side, +20% on top and +10% at the bottom (`src/faces.rs:2149-2157`). SCRFD boxes differ again. Compute the torso from an unpadded box, or re-derive the constants.
- Rust's own `torso_roi_for_face` (`src/ai_masking.rs:2973-2980`, 2.2w×2.4h) is a different formula. Do not reuse it for association.

**Association in a face+jersey scan** (`FaceDetectionService.swift:284-344`):
1. Find the nearest torso: among the torsos that **contain the number's centre**, take the one with the nearest centre (`JerseyReadingMerger.nearestTorso`, `Services/JerseyReadingMerger.swift:31-40`).
2. That face keeps its highest-confidence number in its denormalised fields: `jerseyNumber`, `numberConfidence`, `jerseyNumberBox`, `jerseyColorRGB`.
3. A displaced lower-confidence number is **demoted to a standalone `NumberDetection`, never dropped**, because packed shots overlap torsos.
4. Numbers that no torso contains become standalone detections.
5. Photos with **no faces** still produce standalone numbers (`:178-184`, `:368-390`).

**Jersey-only pass**, a per-photo detector given the photo's existing faces (`detectJerseyNumbers`, `:348-364`):
- Uses `JerseyReadingMerger.associate` (`:15-29`): each face keeps only its most confident number, and every other reading gets `faceID = nil`. Test: `Tests/AddJerseyNumbersTests.swift:42-54`.
- `JerseyReadingMerger.merge` (`:42-74`) is **strictly additive**:
  - **Skip** a reading whose box overlaps a known box for the same photo. Known boxes are existing `numberDetections` boxes and faces' `jerseyNumberBox`. Overlap means intersection > 0.3 × union (`:76-81`).
  - **Attach to the face** only if the face exists, has no `jerseyNumber`, and is not already some detection's `associatedFaceID`.
  - **Otherwise** append a new standalone `NumberDetection`.
  - Existing decisions are never touched.
  - Tests (`Tests/AddJerseyNumbersTests.swift:16-39`):

    | Reading | Result |
    |---|---|
    | The misread the user corrected | Not re-added |
    | New number on a face | Goes onto the face |
    | Second number on an already numbered face | Standalone |
    | Number on a deleted face | Standalone |
    | A second merge of the same readings | Adds nothing |

**Number crops** (`Services/NumberCropService.swift`). The source is a 1400 px EXIF-oriented thumbnail (`:109-118`, `:172-180`).

| Crop | Ref | Geometry |
|---|---|---|
| `crop` | `:27-50` | Pad 0.6×w and 0.6×h on each side, then clamp |
| `contextCrop`, active review card | `:55-105` | Pad left/right `max(2.2w, 0.11)`, above `max(2.8h, 0.14)` (toward the face), below `max(1.4h, 0.07)`. Also returns the number's highlight rect in **top-left normalised** coordinates inside the crop (test ST:609) |
| `tile`, number tile in a group | `:218-239` | 180×180 aspect-fill of `crop` |
| `faceContext`, hover | `:191-203` | `x = midX − 1.6w`, `w = 3.2w`, `y = minY − 2.4h`, `h = 4.2h` |

Cache limits (`:142-155`): crops 256 / 32 MB; context crops 128 / 32 MB; previews 64 / 32 MB; tiles 512 / 48 MB; decoded sources 24 / 64 MB. The cache key is path + mtime + size + box×10000.

### 1.2 Number data model and persistence

**`NumberDetection`** (`Models/NumberDetection.swift:44-108`). Codable keys as listed:

| Key | Type | Notes |
|---|---|---|
| `id` | UUID | |
| `imageURL` | URL | |
| `number` | Int | 0…99 |
| `numberConfidence` | Float | Becomes **1** after a human correction |
| `boundingBox` | CGRect | Vision coordinates |
| `jerseyColorRGB` | `{r,g,b}`? | |
| `teamSide` | `"home"`/`"away"`? | Derived |
| `manualTeamSide` | `"home"`/`"away"`? | Hand-picked; wins over colour |
| `associatedFaceID` | UUID? | A hint only; never renames a group |
| `resolvedPlayerName` | String? | |
| `claimState` | `"suggested"`/`"confirmed"`/`"rejected"`? | nil ⇒ suggested |

- `isUncertainReading` means `numberConfidence < 0.75` (`:81`). It drives the "?" mark.
- `rejected` is sticky.
- `ColorRGB` holds 0…1 doubles (`:7-17`).

**`DetectedFace` jersey fields** (`Models/FaceData.swift:172-182`): `jerseyNumber`, `numberConfidence`, `jerseyNumberBox`, `jerseyColorRGB`, `teamSide`.

**Group fields:**
- `FaceGroup.manualNumber: Int?` (`:263-265`) is display-only. It overrides the OCR and roster numbers and is never written into names.
- `FaceGroup.knownPersonID` (`:267-268`).

**`FolderFaceData`** (`:470-517`):
- `numberDetections: [NumberDetection]?` holds standalone numbers **and** face claims promoted by resolution.
- `activeLens: "face"|"redCarpet"|"sports"|"expression"` (`:338-376`).
- Numbers follow folder moves (`rebase`, `:579-605`) and renames (`:610-652`). Duplicate ids are removed on load (`:522-541`).

**Files:**
- Faces: `<folder>/.face_data/face_data.json`, thumbnails in `.face_data/thumbnails/<uuid>.jpg` (`Services/FaceDataStorageService.swift:15-34`).
- Match setup: `<folder>/.face_data/match_roster.json` (`Services/MatchRosterService.swift:53,67,83`).

**Reset ("Delete Face Data")** removes everything in `.face_data` except `match_roster.json` and the legacy `mission_context.json`. The directory stays while either file exists (`FaceDataWriteCapability.keptOnReset`, `Services/FaceDataWriteCapability.swift:257`; `FaceDataStorageService.swift:125-140`). Its confirmation text is at EFMV:386.

Commit 7ad7f073 also made `correctNumber` work **with no match roster**: it stores the number and clears the old name (FRVM:4630-4669; test ST:1109-1130). Number decisions live in `face_data.json` and *are* deleted by a reset. "Keeps number corrections" therefore means two things: correcting still works after the roster is lost, and the roster file survives a reset.

**Rescans:**
- A face scan with jerseys **always runs as a full rescan**: `forceFullScan = forceFullScan || includeJerseyNumbers` (`Models/FaceData.swift:12-17`). That is why "Add Jersey Numbers" exists.
- Incremental face scans keep `numberDetections` only for unchanged files (FRVM:2097-2102).

**Runtime state, not persisted:**
- `ambiguousNumberDetections`, rebuilt on every resolution.
- `reviewSteps`, the undo history.
- `numberArrivals`, the arrival waves.

On folder open, the roster is loaded and resolution runs again (FRVM:1646-1650, 4032-4050).

### 1.3 Resolution: numbers → player claims

**`MatchRoster`** (`Models/MatchRoster.swift:26-95`; full field list in §1.8):
- `isReady` = either snapshot is set.
- `hasBothTeams`.
- `effectiveMode` defaults to `.team`.
- `swapsShirtColors` = `clusterMappingConfirmed && clusterFlipped`.

**`PlayerResolver.resolve(number, side, match)`** (`Services/PlayerResolver.swift:23-43`):

| Side | Outcome |
|---|---|
| Known | Look in that team only → `.resolved(player, side)` or `.notFound` |
| nil | Exactly one team has the number → resolved. Both → `.ambiguous(home, away)`. Neither → `.notFound` |

`Team.player(forNumber:)` returns the first roster match.

**`runSportsResolution(isAutomatic:)`** (FRVM:4120-4135):
- Requires `isReady`.
- Clusters colours only when mode is team **and** both teams are set. Otherwise it uses no cluster and resolves by number alone.
- Cluster input: every `face.jerseyColorRGB` plus every `numberDetection.jerseyColorRGB` (`shirtColorCluster`, FRVM:4111-4116).

**`TeamColorClusterer.cluster(colors, homeKits, awayKits)`** (`Services/TeamColorClusterer.swift:31-95`):
- Space: CIELAB with a D65 white point (0.95047, 1, 1.08883); distance is ΔE76, plain Euclidean. sRGB↔Lab formulas are at `:137-176`.
- Seeds: `homeKits[0]` and `awayKits[0]`. Missing kits default to black for home and white for away. If ΔE(seeds) < 1, add 10 to the away seed's L.
- Iterate at most 12 times and stop when total centroid movement < 0.5. An empty cluster is re-seeded with the point farthest from the other centroid.
- Map centroids to sides by the cheaper assignment, using each side's **nearest** kit among primary, secondary and goalkeeper (`Team.kitColors`, `Models/Team.swift:15-19`).
- `confidence = sep/(sep + meanSpread + 1)`, clamped to 0…1.
- Returns nil when there are fewer than 2 colours.
- `side(for:in:flipped:)` returns the nearer centroid, inverted when flipped (`:117-124`).
- Tests: `Tests/TeamColorClustererTests.swift:10-71`.

**`applyResolution`** (FRVM:4143-4180):
1. Set `face.teamSide` from colour.
2. A detection's `manualTeamSide` overrides its face's side.
3. Call `reconcileNumberClaims`, a pure static function (FRVM:4188-4263):
   1. **Promote** every face with `jerseyNumber` that is not yet some claim's `associatedFaceID` to a claim, with box `jerseyNumberBox ?? faceRect`.
   2. **Side:** use `manualTeamSide` in team mode, else derive it from colour.
      - A **confirmed** claim whose associated face's group name equals the claim's name is skipped. This is the "dragged onto a person" rule; test `Tests/AddJerseyNumbersTests.swift:159-177`.
      - `resolved`: set the name. Keep `rejected`; if the name changed, set `suggested`.
      - `ambiguous`: name = nil; `suggested` unless rejected; add to the ambiguous list.
      - `notFound`: name = nil; `suggested` unless rejected.
   3. **Auto-confirm** a suggested claim when the **same photo** has a face whose group name, case-insensitively, equals the claim's name. Groups excluded from Person Shown are ignored (`independentFaceNamesByURL`, FRVM:4270-4287).

   Tests: ST:143-249.

**Display name.** A roster player linked to a Known Person with a non-empty name gets that name; otherwise `playerName` (FRVM:4292-4299).

**Sticky-decision rules:**
- Changing team ids or the mode clears **all** `manualTeamSide` values (`setMatchTeams`, FRVM:4071-4088; `clearManualTeamSides`, FRVM:4445-4451).
- Confirming a claim pins `teamSide` and `manualTeamSide` to the resolved side. This applies in team mode when there is no manual side and the resolved name equals the claim's name. It stops later photos re-clustering a confirmed name (`setClaimState`, FRVM:4455-4471).

**Live resolution:**
- During a scan, resolution re-runs every `max(2 s, 20× its own duration)`. It counts as an automatic step, not a user edit (FRVM:285-294).
- After the scan, the roster is reloaded and resolution runs again. That run keeps ⌘Z valid (FRVM:4032-4050).
- In a `RAW` or `JPEG` subfolder, the parent's roster is inherited (FRVM:4002-4030).

**Roster helpers:**
- `rosterMatches(forNumber:)` returns 0–2 `{number, side, teamName, playerName}`. Event mode uses the team name "Startlist" (FRVM:4316-4345).
- `rosterName(forNumber:side:)` (FRVM:4348).
- `nameGroup(_:fromNumber:side:)` (FRVM:4358-4366).
- `teamSheet()` (FRVM:4370) builds `TeamSheet` (`Models/TeamSheet.swift`; see §1.8).

### 1.4 Jersey review queue: behaviour and data

The model is at FRVM:404-695 and FRVM:4400-4670. The view is `SportsReviewSidebar` (EFMV:1038-1531).

**Items.** `SportsReviewItem{detection, reason}`. Only `numberOnly` and `unconfirmedFace` can be confirmed directly (`canConfirm`, FRVM:441-460).

| Reason | Card text (EFMV:1750-1757) |
|---|---|
| `numberOnly` | "number only — no face. Could be a supporter." |
| `unconfirmedFace` | "face not yet identified — verify the number." |
| `ambiguousSide` | "on both teams — pick a side." |
| `notOnTeamSheet` | "nobody on the team sheet has this number. Correct it if it was misread." |

**Two lists** (`matchedReviewPhotoGroups`, FRVM:650-695; `unlistedReviewPhotoGroups`, FRVM:578-605):
- **Matched:** `suggested` claims that are in `ambiguousNumberDetections` (reason `ambiguousSide`) or have a non-empty name. Reason is `numberOnly` with no associated face, otherwise `unconfirmedFace`.
- **Unlisted:** only when `matchRoster.isReady`. Suggested claims that have no name and are not ambiguous. Claims whose associated face's group already has a name are skipped. Reason `notOnTeamSheet`.
- The queue is `matched + unlisted` (`allSportsReviewPhotoGroups`). It is then filtered to the browser's star/label/filter scope when one is set (`reviewPhotoScope`, FRVM:104-108; `setReviewPhotoScope`, FRVM:6841).
- A photo can be listed twice; the unlisted group id is prefixed `unlisted:` (FRVM:463-471).

**Ordering, stable while decisions are made** (tests ST:964-1045, ST:1132-1182):
1. Group claims by photo.
2. Sort photos by **arrival wave**. `numberArrivals[path]` is 0 for numbers present before the scan, otherwise the wave in which they first appeared. Late photos join the end (FRVM:262-283).
3. Matched lists only: next sort by photo rank. Rank is 0 if any *named or ambiguous* claim in the photo is number-only, else 1. It is computed over all claims, not only pending ones, so a decision never reorders the queue.
4. Then by Finder-style filename, then id.
5. Within a photo: number-only claims first, then `boundingBox.minX` ascending, then number, then id. Unlisted lists sort by arrival, then filename; claims within a photo by `minX`.

**Decisions.** After each one, focus moves to the next item, or the previous item at the end (EFMV:1408-1415).

| Action | VM function | Effect |
|---|---|---|
| Confirm (⏎/Y) | `confirmNumberClaim`, FRVM:4475-4485 | Sets `confirmed`, pins the side, removes the claim from the ambiguous list, and places the face in the groups (§1.5). One undo step. |
| Reject (⌫/N) | `rejectNumberClaim`, FRVM:4572-4577 | Sets `rejected`. The detection is kept, so it is never resurrected. |
| Pick side (H/A, ambiguous only) | `assignSide`, FRVM:4384-4405 | Sets `teamSide` and `manualTeamSide` on the claim and its face, re-resolves, stays `suggested`. |
| Switch team (T) | `switchTeam`, FRVM:4437-4443 | Only when `otherTeamMatch` exists (FRVM:4411-4414). Applies the other side as a manual side and stays `suggested`. Focus stays on the card. |
| Correct number (E/C/digit; ⏎ on unlisted) | `correctNumber`, FRVM:4630-4669 | Sets the number and the face's `jerseyNumber`, confidence = 1. If a roster is ready it re-resolves (an ambiguous result goes back to that list); otherwise name = nil. Sets `suggested`. A corrected unlisted number that now matches a player moves up and becomes confirmable. |
| Reject all of one unlisted number (⇧⌫ / ⇧N) | `rejectUnlistedNumbers`, FRVM:637-648 | One step. The count comes from `unlistedNumberCounts` (FRVM:632-635). |

**Undo** (FRVM:476-562):
- `recordingReviewStep(action, ids, edits)` records `{action, changes[before, after, faceSide, faceNumber, wasAmbiguous], groupsBefore?, revisionBefore, revisionAfter}`.
  - `groupsBefore` holds all groups and faces when the step changed groups.
  - Revisions come from the global `userEditRevision`.
  - At most 100 steps are kept, and nested calls join the outer step.
- **`lastReviewStep`** is the newest step whose "after" claims still match the data (number, state, name, manual side). A step that touched groups is valid only while `revisionAfter == userEditRevision`.
- **⌘Z** works only when `lastReviewStep.revisionAfter == userEditRevision` (`canUndoReviewStepWithKeyboard`). The Undo button on the "last decision" bar works more loosely.
- **`undoLastReviewStep`** restores the claims, faces and groups, puts claims back in the ambiguous list where needed, and removes this step and all later ones. It re-arms the previous step so repeated ⌘Z walks back. It returns the first restored id, which gets focus.
- Tests: ST:1047-1107; `Tests/AddJerseyNumbersTests.swift:105-157` (undo while a scan runs).
- "Last decision" bar labels: Confirmed, Rejected, Team picked, Team switched, Number corrected, plus the name and "×N" (EFMV:1538-1546).

**Keyboard** (EFMV:1470-1525). All keys are ignored while the number field is open.

| Key | Action |
|---|---|
| ↑ ↓ / K J | Move |
| ⏎ | Confirm. On `notOnTeamSheet`: open the number field. |
| Y | Confirm |
| ⌫ (U+007F) / ⌦ / N | Reject. With ⇧ on an unlisted claim: reject all of that number. |
| H / A | Pick side, ambiguous claims only |
| T | Switch team |
| E / C | Number field opens with the current number **selected** |
| A digit | Number field opens prefilled with that digit, caret at the end |
| Space / O | Open the photo full screen, focused on the number |
| X | Toggle the wide layout, persisted as `reviewQueueExpanded` |
| ⌘Z | Undo |

**Number field** (`NumberCorrectionButton`, EFMV:2279-2360): accepts 0–99. Return commits **what the field currently shows** (fix 1778933d). The expanded queue uses a 28 pt field.

**Focus:**
- A click anywhere in the queue gives it the keyboard (EFMV:1241-1253).
- When the match setup key changes (team ids, snapshot `updatedAt`, flip), select the first item and follow the top until the user acts (EFMV:1063-1080, 1129-1140).
- If the focused item disappears, select the first item.
- The focused item's photo is sent to the external clean feed (EFMV:1155-1162).

**Empty states** (EFMV:1255-1292):
- When `!isReady && (folderHasJerseyData || scanning)`: "Set up the match to start reviewing", then "N jersey number(s) found [so far]. Choose the teams, so the numbers can be matched to players. [You can do it while the scan runs.]", and a **Set Up Match…** button.
- Filter hides everything: "Nothing to review in the photos the browser's filters show. N numbers are in other photos."
- While scanning: "Numbers appear here while the photos are scanned."

The header shows "Review queue · nothing written until confirmed", a filter badge, scan progress and the pending count. `jerseyNumberCount` is at FRVM:301-306.

**Active card data:**
- The claim's team in its kit colour, from `claimTeams(for:)` (FRVM:4418-4433).
- "‹Other team› has no #N" when nobody on the other team has the number (EFMV:1979).
- The context crop with the highlight box.
- The other numbers in the same photo, labelled on one line.
- The "?" mark for uncertain readings.

### 1.5 Confirm places the face in the face groups (e81ed5a3)

`jerseyGroupPlan(for:)` (FRVM:4487-4534) is shown as a preview for the focused card and applied on confirm (`applyJerseyGroupPlan`, FRVM:4544-4569). The *player group* is the **largest** non-excluded group whose trimmed, lowercased name equals the claim's name.

| Situation | Plan | Apply |
|---|---|---|
| No associated face, or the face has no group | `.existing(playerGroup)`, or `.newPlayer(name)` if none | Nothing changes. A new player only appears as a confirmed player card. |
| The face's group already has the player's name | `.existing` | — |
| A player group exists elsewhere | `.moveFace(face, playerGroup)` | `moveFaces` |
| The face's group is unnamed, and the face is a lone, non-user-created face (it shows in Unmatched) | `.newGroup(face, name)` | Name its own group |
| The face's group is unnamed, otherwise | `.nameGroup(group, name)` | Name the whole group. Uses `nameGroup(from: RosterPlayer)` when the claim maps to a roster player with the same display name, which also stores `knownPersonID`. |
| The face is in someone else's named group | `.newGroup(face, name)` | `createNewGroup(withFaces:)`, then name it |

- The plan is applied in the same undo step (`reviewStepChangedGroups = true`).
- Grid preview (coordinate with the face-UI analyst; EFMV:1343-1371): a yellow outline on the target group with a note, "+ this face" or "→ Name". `.newGroup` shows a dashed placeholder card. `.newPlayer` shows a dashed card in Confirmed players (EFMV:959-978).
- Tests: ST:1563-1668.

### 1.6 Confirmed numbers elsewhere

- **Confirmed player cards** (FRVM:416-439):
  - Grouped by name. The photo count is the union of the photos of face groups with that name and the photos of the numbers. Sorted by count, then name.
  - Right-click: "Remove player (reject numbers)", one undo step (EFMV:983-1027).
- **Number tiles inside the player's group** (`confirmedNumbersByGroup`, FRVM:1366-1410; test ST:1421-1459):
  - Placed on the largest group with that name, at most one per photo, highest confidence first.
  - Only shown for photos where no *visible* face of that group appears; the sharpness filter counts.
  - Display only.
  - Tile menu (`Views/Faces/FaceGroupCardView.swift:1338-1406`): Preview Photo, Correct Number…, Move to ‹named group› (`bindNumberDetection`, FRVM:4584-4610), Remove #N from ‹group› (reject).
  - Tile selection is exclusive with face selection.
- **Full screen** steps through the group's faces, then its confirmed numbers, once per photo, and outlines the number boxes (`fullScreenNavigationItems`, FRVM:6156-6184; test ST:1461-1490).
- **Group number badge**, Sports lens only (`groupNumber`, FRVM:3878-3925). The number is the first available of:
  1. `manualNumber`
  2. the majority vote over the faces' `jerseyNumber`
  3. the roster number via `knownPersonID`
  4. the roster number via a name match

  Clicking the badge (`FaceGroupCardView.swift:1533-1660`):
  - An unnamed group with exactly one roster match is assigned in one click; Option-click shows the menu instead.
  - Menu: "Assign #N Name (Team)" for each match, or a disabled "#N is not on the current team sheet" / "No team sheet configured for this folder"; then "Name from Team Sheet…" (when ready), "Change Number…" (`setManualNumber`, FRVM:3958) and "Clear Manual Number".
- **Name from Team Sheet** (EFMV:2022-2146):
  - Two columns, each listing players by number, then staff with their role. 640×620, or 420 wide with one column.
  - The field starts with the group's number, selected.
  - Typing filters with `TeamSheet.matches`; ↑↓ cycles; Return assigns. Clicking a row assigns it.
  - A player assigns through `nameGroup(from:)`, staff by name.
- **`bindNumberDetection`** (drag a number onto a card, or Move to): confirms the claim with the group's name. If the group is unnamed, the group takes the claim's name.
- **`detachNumberFromFace`** (FRVM:4612-4627) clears the face's number fields and sets `associatedFaceID` to nil.
- **Excluding a group from Person Shown** (referees) rejects every claim on its faces (FRVM:3967-3985).
- **Apply** writes the names of confirmed claims **only while `activeLens == .sports`**. Names are deduplicated per photo against face names; claims whose face is in an excluded group are skipped (FRVM:4857-4880).
- **`{number}` / `(number)` caption variable** (`SportsCaptionNumberResolver`, `Models/Team.swift:57-104`; `Utilities/VariableSpanResolver.swift:223-235`; batch at `Models/VariableMetadataBatch.swift:444-451`; reference text at `Views/Templates/VariableReferenceView.swift:171`):
  - The value is the sorted, comma-joined union of:
    - the numbers of confirmed claims in the photo;
    - for each non-excluded group with a face in the photo: its `manualNumber`, else the roster number of its `knownPersonID`, else the roster number of a **unique** case-insensitive name match.
  - Test: ST:477-519 gives `"7, 9"`.
- **Merge by numbers** (`jerseyMergePlan`, FRVM:804-853) is never automatic:
  - A group takes part if its numbered faces agree on one number.
  - The target is the named group first, then the largest.
  - Groups with different names never merge.
  - The average colours must be within RGB Euclidean distance 0.25; groups without a colour never merge.
  - Low priority: the SwiftUI UI no longer exposes it.

### 1.7 Scan controls and lens

**Toggles.** A Jersey toggle (tshirt icon) sits next to the Face toggle (`Views/Faces/FaceBarView.swift:433-449`). It lives in the view model, so it survives expanding and collapsing the face manager.

**Scan button** (`triggerConfiguredScan`, FaceBarView:458-475):

| Toggles | Result |
|---|---|
| Jerseys on, faces off, folder already scanned | `addJerseyNumbers` |
| Jerseys on, otherwise | `confirmFaceAndJerseyScan` |
| Faces only | Face scan; Option-click forces a full scan |

**`confirmFaceAndJerseyScan`** (`Views/Faces/FaceJerseyScanConfirmation.swift:6-34`):
- If the folder is already scanned (`canAddJerseyNumbers`, FRVM:2923-2927):
  - Title "Add Jersey Numbers?"
  - Text: "The faces in ‹folder› are already scanned. Add jersey numbers and keep your face groups and names, or rescan everything and replace the face groups, folder-local names and jersey results. Your Known People library and photo metadata are preserved either way."
  - Buttons: **Add Jersey Numbers** / Cancel / **Rescan Faces + Jerseys**.
- Otherwise:
  - Title "Scan Faces + Jerseys?"
  - Text: "This scans all photos in ‹folder› for faces and jersey numbers. Jersey OCR takes longer…"
  - Buttons: Cancel / **Scan Faces + Jerseys**.

**Scan menu:** "Scan Jerseys Only", disabled unless `canAddJerseyNumbers` (FaceBarView:897-901; EFMV:759-763), and "Scan Faces + Jerseys" (EFMV:764-766).

**`addJerseyNumbers`** (FRVM:2933-2945) runs the normal incremental face scan first, then **`runJerseyPass`** (FRVM:2982-3153):
1. Waits for pending saves, then loads the folder data from disk.
2. Works on a live copy the user can keep editing. Sets the lens to Sports (`defaultLensForScan`, FRVM:350-358).
3. Starts the arrival waves and loads the roster.
4. Runs detection with concurrency `max(4, min(8, cores))`.
5. Publishes readings on the live-resolve cadence: merge, note arrivals, resolve.
6. Saves when there are user edits and 5 s have passed, or only new numbers and 15 s have passed.
7. A cancelled pass keeps its numbers. The final save is retried up to 6 times.

Error messages (FRVM:3120-3124): "Jersey numbers were not scanned. …", "Failed to save jersey numbers: …", "N photo(s) couldn't be read for jersey numbers." Test: `Tests/AddJerseyNumbersTests.swift:56-103`.

**The face+jersey scan** feeds numbers into the live queue through `applyLiveDelta` (FRVM:2255-2273).

**Restoring the toggle** (`restoreJerseyScanChoice`, FRVM:388-401; called at FRVM:1584, 1646):
- Opening a folder whose data has numbers, or whose `activeLens == .sports`, turns the jersey toggle **on**.
- It never turns the toggle off, and reloading the same folder respects the user's choice.
- Tests: `Tests/JerseyScanChoiceTests.swift:36-88`.

**Sports lens and toolbar:**
- The Sports lens is offered when the folder has jersey data or a jersey scan is running (FRVM:361-378).
- Toolbar (EFMV:795-809), shown in the Sports lens only: a "Home vs Away" button (`matchLabel`, EFMV:905-913) or a prominent "Match Setup…" button. The "More" menu has "Resolve Names" (EFMV:749-752).
- In-progress text: "Scanning jersey numbers (x/y) — you can review numbers and name groups while it runs." (EFMV:241-242).

### 1.8 Team and match models

Source: `Models/TeamRecord.swift`, `Models/Team.swift`, `Models/MatchRoster.swift`, `Models/TeamSheet.swift`.

**`RosterPlayer`** (TeamRecord:10-27): `{id UUID, number Int, playerName, knownPersonID UUID?}`. `knownPersonID` links the player to a Known People identity. It is set by confirming a face for a number, or by picking a face in the editor.

**`TeamStaffMember`** (:30-51): `{id, name, role}`.
- `role` defaults to `"Coach"`. The head-coach constant is `"Head coach"`.
- `displayRole` falls back to "Coach" when blank.
- `effectiveStaff` drops entries with a blank name.

**`TeamKitColor`** `{r,g,b}`: sRGB doubles in 0…1. `isSameColor` uses a tolerance of 0.001 (:54-70).

**`TeamSport`** (:73-115): `football`, `handball`, `basketball`, `iceHockey`, `volleyball`, `rugby`, `americanFootball`, `athletics`, `cycling`, `other`, in that order.
- Display names include "Ice hockey" and "American football".
- Each sport has an SF Symbol. Rust needs equivalent icons.

**`Team`** (:122-257):

| Field | Type | Notes |
|---|---|---|
| `id` | UUID | |
| `name` | String | |
| `primaryColor` | TeamKitColor | UI label "Home kit colour" |
| `secondaryColor` | TeamKitColor? | Alternate or away kit |
| `goalkeeperColor` | TeamKitColor? | |
| `sport` | TeamSport? | nil means `.other` (`effectiveSport`) |
| `taggingKey` | String? | |
| `roster` | [RosterPlayer] | |
| `staff` | [TeamStaffMember]? | An empty list is stored as nil |
| `createdAt`, `updatedAt` | Date | |

- `kitColors` = `[primary, secondary?, goalkeeper?]` (Team.swift:14-20).
- `player(forNumber:)` returns the first match.
- **`sanitizedTaggingKey`** (:184-192): trim, lowercase, keep ASCII letters only. Fewer than 2 letters gives nil. More than 4 letters is **truncated** to 4. Single letters are banned so they never clash with `h`, `a`, `f` or `b`. Tests: `"VG"`→`vg`, `" rbk "`→`rbk`, `"v"`→nil, `"a1-b2-c3-d4-e5"`→`abcd` (InlineMentionServiceTests:601-667).
- **`preservingFaceLinks(in:from:)`** (:214-256) keeps `knownPersonID` when a roster is replaced:
  1. A unique normalised-name match.
  2. Then an unclaimed match on the same number.

**`RosterTextImporter`** (Team.swift:25-51):
- Strips a BOM.
- For each line, splits at the first space, comma or tab. The number must be an Int in 0…9999 and the name must be non-empty; otherwise the line is skipped, which drops headers.
- Merges by number. An existing player keeps its `id` and `knownPersonID`.
- Output is sorted by `(number, name)`.

**`TeamLibraryBundle`** (Team.swift:111-347), the share format:
- Shape: `{"schemaVersion":1,"exportedAt":ISO8601,"teams":[…]}`. `knownPersonID` is stripped.
- Import accepts a bundle, a bare `[Team]` or a single Team. A newer schema version is an error. Duplicate ids keep the newest `updatedAt`.
- Conflict strategies:
  - "Update existing (keep face links)": keeps the existing id and `createdAt`; keeps the old taggingKey and staff when the incoming value is nil.
  - "Skip existing".
  - "Import as new copies": fresh team and player UUIDs.
- A team matches an existing one by the same id, or by the same name (trimmed, case-insensitive) **and** the same `effectiveSport`.

**`MatchRoster`**, the per-folder match setup (MatchRoster.swift:26-149):

| Field | Default |
|---|---|
| `folderURL` | |
| `homeTeamID`, `awayTeamID` | |
| `homeTeamSnapshot`, `awayTeamSnapshot` | Team? |
| `mode` | `"team"` or `"event"`; nil means team |
| `clusterMappingConfirmed` | false |
| `clusterFlipped` | false |
| `lastUpdated` | |

- Snapshots keep names resolving after the library team is edited or deleted.
- Event mode stores the startlist in the home slot, away nil, `clusterMappingConfirmed:true`, `clusterFlipped:false` (FRVM:4093-4107).
- **Tag codes:**
  - `mentionTags(number, side)` (:100-114) returns the primary tag `<key><N>` if the team has a key, otherwise the fallback. The fallback is `h<N>`, `a<N>`, or `b<N>` in event mode. All codes are `[custom, fallback]`. Example: home #7 with key vg gives `("vg7", ["vg7","h7"])`; away #9 with no key gives `("a9", ["a9"])`.
  - `taggedPlayers()` (:117-129) lists home then away, each sorted by `(number, name)`.
  - `taggedStaff()` (:133-148) makes per-team codes `<prefix>t<i+1>` for each prefix in `[key?, fallback]`, for example `ht1` and `vgt1`. Any code equal to a player code is dropped.

**`TeamSheet`** (TeamSheet.swift:5-55):
- One column per side; home only in event mode. Fallback titles are "Startlist", "Home" and "Away".
- Each column lists players by number, then named staff.
- `matches(text)`:
  - Strips `#` and whitespace.
  - Digits match only that exact number.
  - Anything else matches a name or role that contains the text, ignoring case and diacritics.
  - Empty text matches nothing.
- Test: ST:1493-1510.

### 1.9 Persistence of teams and match setup

**Teams library:**
- One file per team: `~/Library/Application Support/Aagedal Photo Agent/Teams/teams/<UUID>.json`. Pretty-printed with sorted keys. Dates use Apple's default reference date: a Double, seconds since 2001-01-01.
- Writes are atomic.
- **Deletion is a tombstone**, `<UUID>.deleted` containing `{"deletedAt":…, "id":…}`:
  - Order: write the marker, verify it, then remove the record.
  - Tombstones are kept 30 days.
  - On load, a `.json` that has a tombstone is deleted.
- Load rules:
  - A file whose JSON id differs from its filename is ignored.
  - A corrupt file is copied to `<file>.json.corrupt.<ISO8601>`.
  - Teams are sorted by name, case-insensitive.
- `upsert` stamps `updatedAt`. Saving to a tombstoned id mints a new UUID.
- An optional iCloud root is used when the defaults key `teams.iCloudEnabled` is set. On conflict, the newest `updatedAt` wins (RosterStore.swift:149-516).
- **Rust:** no iCloud. Keep the per-file layout and tombstones under `app_config_dir()/teams/`, so a future sync can work file by file.

**Match setup** is stored at `<folder>/.face_data/match_roster.json`:
- Pretty-printed, sorted keys, written atomically. `lastUpdated` is stamped on save.
- An unreadable file counts as "no setup".
- After a save, FRVM:4058 posts `folderMissionContextDidChange`.
- Save-failure text: "The match setup for this folder couldn't be saved, so it will be gone when you reopen the folder. …" (FRVM:4063).
- The file survives a face-data reset (§1.2).

### 1.10 Match Setup sheet (`Views/Teams/MatchSetupView.swift`, MSV)

**Opening:**
- Toolbar in the Sports lens: "Match Setup…" before any match is set, "Home vs Away" after.
- The queue's empty state.
- Size: team mode `min(920, max(680, screenW-80))`; event mode 580 wide; height `min(860, max(520, screenH-100))` (MSV:342-348, 480).

**Layout, top to bottom** (MSV:350-477):
1. **Type card**, a segmented control: "Team match" / "Individual event".
   - Team caption: "Two teams that may share a number, told apart by kit colour."
   - Event caption: "One startlist — each bib number maps directly to an athlete, no team colour."
2. **"Resolve ambiguous numbers" card**, team mode only, shown when ambiguous detections exist. It comes first (:1199-1236). Each row shows `#N`, the filename, and two buttons titled with the home and away player names (fallback "Home"/"Away"). The buttons call `assignSide`.
3. **"Match teams" header:**
   - A sport filter, shown only if the library has more than one sport.
   - "Swap Shirt Colours", shown only when shirt colours were found.
   - A link: "Manage All Teams…", or "Open Teams Library…" when the library is empty. It opens the library as a nested sheet.
4. **Home and Away cards**, always side by side and of equal width.
   - In event mode: a "Startlist" header and one "Athletes" card, with "Manage All Startlists…".
5. A red save-error box.
6. **Footer:** "Close", a hint saying why save is disabled, and **"Save & Resolve"**. Return triggers Save & Resolve while no inline creator is open.

**Team card** (:611-709):
- A **kit strip** (:713-752):
  - Primary band at full width; alternate and goalkeeper bands 52 pt each; 28 pt high.
  - A ColorPicker for the **primary colour only**. The edit is kept as a pending `kitEdits[teamID] = {original, color}` and written to the library only on Save & Resolve, and only if the colour changed.
- Header:
  - Icon `tshirt`, or `list.number` in event mode.
  - Title.
  - Capsule "N players" or "N athletes".
  - Capsule `@<key|h|a|b>#`, tooltip "Type @x<number> in captions…".
- A TeamPickerField (§1.11) plus a "New…" button. While creating, the button reads "Creating…" and is disabled.
- A hint "Showing football teams, to match Brann" when the opponent narrows the list and this slot is empty.
- A roster preview:
  - Sport label.
  - Rows `#N` (monospaced, 44 pt, right-aligned), name, grey `@tag`. Scroll height `max(160, sheetH-490)`.
  - Then staff rows with the role on the right.
  - An empty roster shows "No players in roster yet. Add them in Manage All Teams…".
- Placeholder: "No home team selected yet." or "No startlist selected.".
- With an empty library, a callout with "Create First Team" and "Open Teams Library…".

**Kit check note under the strip** (`KitColorCheck.evaluate`, `Services/KitColorCheck.swift:23-39`). "Outfield kits" are the primary and secondary colours.

| Condition | Case | Note text |
|---|---|---|
| No opponent | `notUsed` | ⓘ "Kit colour is used once both teams are set." |
| No cluster, and every outfield kit within ΔE 20 of every opponent outfield kit | `kitsLookAlike` | orange "Both teams have nearly the same kit colour, so shared numbers can't be told apart." |
| No cluster, otherwise | `notCompared` | "Must match the shirts worn in this match for jersey matching to work." |

With a cluster:
- `seen` = the home centroid if `(side == home) XOR swapped`, else the away centroid.
- `looksRight` = some outfield kit passes `couldBeSameShirt(seen, kit)`.
- If swapped, the result depends only on `looksRight`.
- Otherwise, cluster confidence < 0.5 gives `photosLookAlike`: "…Both teams' shirts look alike, so check this is the right team."
- Otherwise `matches` needs `looksRight`, **and** the team's nearest kit (goalkeeper included) must be no farther from `seen` than the opponent's nearest kit.
  - `matches`: green "…It fits the kit colour above."
  - `doesNotMatch`: orange "…It doesn't fit the kit colour above.", plus a **"Use Colour from Photos"** button that sets the kit edit to `seen`.
- Notes that carry a photo colour show a 22×14 swatch of it.

`couldBeSameShirt` (TeamColorClusterer.swift:104-113):
- If both chromas are > 8, the hue difference must be ≤ 45°.
- Otherwise the weaker chroma must be ≤ 18, the stronger ≤ 35, and |ΔL| ≤ 40.

**Photo colours:** `shirtColorCluster(home, away)` is recomputed 100 ms after the matchup changes (ids plus kit colours).

**Swap Shirt Colours:**
- Toggles `swappedMatchup` between nil and the current matchup.
- The swap is active only while `swappedMatchup == matchup`, so changing a team or a kit colour quietly cancels it.
- On reopen, a saved swap is restored only if the snapshot kit colours equal the current ones (:394-402, 503-508).

**Save & Resolve:**
- **Enabled when** there is a folder, no inline creator is open, no save is running, and:
  - Team mode: at least one valid team; the two teams differ; their sports are compatible.
  - Event mode: a startlist is selected.
- **Disabled hints:**
  - "Save the new team above first, or cancel."
  - "Create at least one team above…"
  - "Home and Away must be different teams."
  - "Home and Away must play the same sport."
  - "Select or create at least one team."
- **Flow** (:540-589):
  1. Save kit edits. On failure: "Couldn't save the kit colour. …".
  2. `setMatchTeams(home, away, swaps)`: snapshots the teams from the store and sets `clusterMappingConfirmed = clusterFlipped = swaps`. If the mode or ids changed, it first clears every `manualTeamSide`. Event mode calls `setEventStartlist` instead.
  3. `runSportsResolution()`.
  4. The sheet **closes only if no ambiguous numbers remain**. Otherwise it stays open with the ambiguous card on top.

**On open** (:494-518):
- Load the store and the roster; drop ids no longer in the library; restore the swap.
- **If the library is empty, the inline creator opens automatically.**

**Inline creator** (:875-1121):
- Titles: "New Home Team" / "New Away Team" / "New Event Startlist".
- Name placeholders: "e.g. Home FC" / "e.g. Away United" / "e.g. Oslo Half Marathon".
- Default colours: home (0.2,0.4,0.9), away (0.85,0.2,0.2), event (0.2,0.6,0.5).
- Default sport: the opponent's, else the filter's, else football. In event mode: the filter's, else athletics.
- Fields. Event mode hides Sport, Kit, Tagging key and Coaches.
  - Name.
  - Sport and Kit colour.
  - "Tagging key (optional)", with a live `@key7` preview or an orange "2–4 letters".
  - "Jersey numbers & players" / "Bib numbers & athletes": a monospaced editor 110–170 pt high showing a parsed count, plus "Import .txt…" (UTF-8, ≤ 50 MB).
  - "Coaches (optional, comma-separated)". The first name becomes "Head coach", the rest "Coach".
- Buttons:
  - Save: "Save & Use as Home" / "…Away" / "Save & Use Startlist".
  - "Cancel", shown only when the library is not empty.
- Error text: "Couldn't save team. …".

**Closing the nested library:**
- Ids that were deleted are dropped.
- If exactly one team was added, it fills the first empty compatible slot.
- If the library is still empty, the creator reopens.

### 1.11 TeamPickerField and MatchTeamFilter

**Button** (`Views/Teams/TeamPickerField.swift`): bordered, with a kit swatch, sport icon, name (middle-truncated) and a chevron. The placeholder is "Choose…".
- The kit swatch is 24×16, radius 3, in the primary colour, with an 8 pt strip of the alternate kit if there is one.

**Popover**, 340 pt wide:
- Search field "Search by name or sport", focused on open.
- ↑/↓ move the highlight and Return picks. The highlight starts on the current selection, else the first match, and typing resets it to the first match.
- Rows are 30 pt: label, player count, and a checkmark on the selection.
- List height `min(340, count*31+12)`.
- Empty states: "No teams to choose from" / "No teams match “q”".
- "Clear Selection" appears when something is selected.

**`MatchTeamFilter`** (MSV:104-145):
- `areCompatible(a, b)` = the sports are equal, or either is `.other`.
- `options(from:sport:opponent:currentID:)`:
  1. Always keep `currentID`.
  2. Then apply the sport filter.
  3. Then drop the opponent itself and any incompatible sport.
- `search(q)`:
  - Folds case and diacritics.
  - Every word must occur in `"name sportDisplayName"`.
  - Names that start with the query come first.
- `sports(in:)` returns the sports present, in `TeamSport` order.
- Which slot limits which: Away is always limited by Home; Home is limited by Away only while Home is empty. `setHome` clears Away when the sports now mismatch or both slots hold the same team.
- Choosing a sport filter deselects teams from other sports.

Tests: ST:1382-1419.
- Opponent Norway (handball) gives `["France","Unset"]`.
- Search `"norge handball"` gives `[Håndball Norge, Norge(hb)]`.
- Search `"GLIMT foot"` gives `[Bodø/Glimt]`.

### 1.12 Teams library (`Views/Teams/TeamsLibraryView.swift`, TLV)

**Hosts:** a sheet (min 820×480) and Settings › Teams. A 256 pt list pane sits beside an editor.

**List pane:**
- Top button: "Review Imports" (MCP proposals).
- Search, a plain name-contains match.
- Sport menu.
- Group-by-sport toggle, persisted as `teamsListGroupBySport`. Section titles read "Football (N)".
- Row: 14 pt kit circle, name or "Untitled Team", an `@key` capsule, "Football · N players", and the sport icon.
- Bottom bar:
  - `+` immediately upserts a blank team with primary (0.2,0.4,0.9) and selects it.
  - Trash, behind the alert "Delete this team? …".
  - Import JSON (multiple files).
  - Export JSON.
- **There is no duplicate-team action.**

**Editor** (`TeamEditorView`, TLV:422-1156), a grouped form:
- **Autosave** fires 500 ms after a change and flushes when switching teams or closing. Saving trims the name, **drops rows with blank names**, sorts the roster by number, and drops blank staff.
- **"Team" section:**
  - Name, Sport and Tagging key (preview `@vg7`). Help text: "Optional 2–4 letter prefix for @ mentions in captions (e.g. @vg7). Home and away teams always also work as @h7 and @a7."
  - "Home kit colour".
  - Toggle "Has an alternate (away) kit", which reveals "Away kit colour" (default 0.95 grey).
  - Toggle "Goalkeeper wears a different colour", which reveals "Goalkeeper colour" (default 0.9,0.8,0.1).
- **"Roster (N)" section:**
  - The header reads "· M not in Person Names" when relevant, and holds the "Add to Person Names…" button.
  - Columns: No. / Player / Face.
  - Row:
    - Number field, 56×44 monospaced, integer, no range check.
    - Name field.
    - Person Names badge.
    - `@<key><N>` capsule.
    - 44 pt face tile. A linked face shows its thumbnail with a check; otherwise a dashed "add" glyph. The tile opens a Known People popover with search, up to 3 suggested matches by name similarity (minimum 2 characters), and "Unlink Face". Picking a person fills an empty name.
    - A remove button.
  - "Add player" appends a row numbered max+1.
  - "Import" menu: "From file…" (.txt) or "Paste…". The paste sheet reads "Paste one player per line, e.g. "9 Berg" or "9, Berg"." Both merge through RosterTextImporter.
  - "Export" menu: PDF… or Roster text (.txt)….
- **"Coaches & Staff (N)" section:**
  - Rows: name, badge, role (placeholder "Coach").
  - "Add coach or staff" adds a row whose role is "Head coach" if the list is empty, else "Coach".
- **Blank-row fix** (ea503ea3): an outside refresh applies only when the editor is not dirty. It re-appends the editor's unnamed rows, so a newly added blank row survives until a name is typed.
- **No validation of duplicate numbers.**

**Import and export:**
- JSON import sheet:
  - Toggle rows; an orange "Exists" capsule on teams that match an existing one.
  - A conflict-strategy picker, shown when some teams match.
  - "Import N Teams".
- Export sheet:
  - Select teams.
  - Default filename `<Team>.json`, or "Aagedal Teams.json" for several.
  - Text: "Personal face links are excluded."
- Roster text export writes lines `"<n> <name>"`.
- PDF export (`RosterPDFExporter`):
  - A4, 48 pt margins.
  - Header: kit swatch, title, "N players · <date>", a staff line "Role: Name · …".
  - Two balanced columns of 38 pt rows: face thumbnail, number, name.
- The Rust PDF export already matches most of this (§2).

### 1.13 Person Names links ("Add to Person Names…")

Sources: `Services/PersonNamesLinks.swift`, `Services/PersonNamesLinkResolver.swift`, `Views/Teams/PersonNamesTeamImportSheet.swift`, `Models/PersonNamesTeamImport.swift`, `Services/PersonNamesCategoryVocabulary.swift`.

**Badges on roster and staff rows** are shown only when the Person Names list has loaded and is non-empty.

| Status | Badge | Behaviour |
|---|---|---|
| `notFound` | grey question badge | "“X” is not in Person Names. Click to add." Opens the sheet with only that member preselected. |
| `ambiguous` | orange `person.2` | |
| `linkedViaSynonym` | blue swap badge | "Listed as “Y”…", not clickable |
| `linked` / `moved` | none | |

Matching: the key is trimmed, NFC, lowercased, with accents kept. A name match comes first, then a synonym match. Among several matches, one under a category named like the team wins.

**Sheet** (580×540), title "Add “Team” to Person Names":

*Category path:*
- Text field, placeholder "Sport › Football › Team". The parser accepts `›`, `>` and `/`.
- "Choose…" opens a popover listing up to 300 categories plus "Top level". The team name is appended to the picked path unless it already ends with it.
- A hint below: "Existing category." or "Will create X › Y.".
- When categories will be created, a picker "New categories in" offers Automatic or one of 7 languages.

*Proposed path* (PersonNamesTeamImport.swift:110-153), first that applies:
1. An existing category named like the team. Prefer one under this sport, then one under any sports category, then the only one.
2. The category remembered for this sport, if it still exists, plus the team.
3. A category named like the sport, in any language, plus the team.
4. `[existing top-level sports category, or "Sport"/localized] › [sport name] › [team]`. `.other` has no sport level.

*Rows:*
- Players show "#10". Staff show a caption "Head coach, added as its @title".
- The right side shows "New", "Already here", or a picker. With one existing entry the picker offers Skip / Move here / Add here too; with several, Skip / Add here too.
- New rows have a checkbox and default to added. With 2 or more new rows, a tri-state "All new names" control appears.

*Apply:*
- Missing categories are created as containers.
- Moved entries keep their subtree.
- Staff get their role as `@title`. Jersey numbers are never copied.
- Saving is one write that checks a baseline. On conflict, an orange note says "Person Names changed while this was open…".
- On success, the category path minus the team is remembered per sport.

Footer: "Adds N names." / "Moves N names." / "Adds N and moves M." / "Nothing to add.".

**Rust equivalent store:** the Person Names list is `structured_import.rs` `load_structured_person_shown` / `save_structured_person_shown` (`src/structured_import.rs:1210-1234`).

### 1.14 Planning: mission match configuration

**`MissionMatchConfiguration`** (`Models/PlannedMission.swift:210-267`): `{mode, homeTeamID?, awayTeamID?, homeTeamSnapshot?, awayTeamSnapshot?}`.
- Event mode uses the home slot.
- `summaryLabel`: "Home vs Away", one team name, or the startlist name.
- The mission stores no sport.

**Editor** (`Views/Planning/MissionEditorPanelView.swift:704-781, 1000-1062`), card "People Auto-Suggest & Match":
- A mode picker: None / Two-Team Match / Event Startlist.
- Team mode:
  - Two `TeamPickerField`s, "Home team" vs "Away team", using `MatchTeamFilter.options` but **no** same-sport error.
  - Note: "When accepted on ingest, writes `.face_data/match_roster.json` so jersey OCR is ready immediately."
- Event mode:
  - A "Startlist" picker.
  - Note: "Bib numbers resolve directly to athlete names after ingest."
- An empty library shows "No teams or startlists saved yet. …".
- Selecting a team stores a fresh snapshot. A deleted team falls back to its snapshot.

**Seeding `match_roster.json`** from a mission (`makeMatchRoster`, PlannedMission.swift:248-258; the cluster flags are left false):

| Event | Overwrites an existing file? |
|---|---|
| Link a folder | Yes |
| Ingest | **Only if absent** |
| Post-ingest refresh | Only if it was absent before ingest |
| Relocate the linked folder | Yes |
| Every mission edit, debounced 250 ms, to every linked folder | **Yes** |

Browser load (`BrowserViewModel.swift:209-252`) reads the folder's roster, with the RAW/JPEG parent fallback, into `activeFolderMatchRoster`, which feeds the priority slots.

### 1.15 Tagging from teams

**Priority slots** (`FolderPrioritizedPeopleMerger.slots`, PlannedMission.swift:345-431):
- **Order:**
  1. Mission people, badge "Mission". A person who is also on the roster keeps the Mission slot and inherits the roster codes.
  2. Roster players (`taggedPlayers`), badge "Roster", role `"#N Team"`, `knownPersonID` copied.
  3. Staff, badge "Staff", role `"<displayRole> <Team>"`. Staff come last so a coach never renumbers a player.
- Dedupe key: trimmed, folded for case and diacritics.
- **Codes:** `["<slot#>"] + roster codes`, deduplicated.
- `slotBadge` is `"N · tag"`.
- `matchesQuery` strips `@` and matches a code exactly or by prefix. Otherwise it folds the name (ø→o, æ→ae, œ→oe, ß→ss, đ/ð→d, ł→l) and matches by contains.
- Test (InlineMentionServiceTests:601-667): codes `["1","vg7","h7"]`, `["2","vg10","h10"]`, `["3","a9"]`. A coach gets `["3","not1"]`, and `ht1` is dropped because it collides with a player code (ST:1348-1380).

**Ranking** (`ApprovedListService.prioritizedSuggestions`, :532-631): exact code, code prefix, name prefix, dimmed prefix, substring, dimmed substring, then other sources. Limit 12.

**Inline `@` candidates in Headline, Description and Extended Description** (`MetadataPanel.swift:1284-1395`; ranking in `InlineMentionService.rank`):

| # | Candidate | Codes | Notes |
|---|---|---|---|
| 1 | Each left-to-right confirmed person | `f<i>`, badge `F<i>` | Label "Number · L→R" or "Face · L→R" |
| 2 | Macro `@lr` | `lr` | Code-only. Inserts the formatted list *with* the direction phrase and adds all names to Person Shown |
| 3 | Person Shown names | | |
| 4 | `@all` | `all` | Code-only. Face names L→R, then Person Shown, deduplicated. No phrase. Offered when there is more than one name, or at least one face. Listed without a query when there are 2 or more names, forced into the last visible row |
| 5 | Every priority slot | Slot codes | |
| 6–8 | Person Names, quick list, Known People | | |

Ranking details:
- An exact code ranks above everything.
- Among code prefixes, numeric codes rank before macros.
- A trailing number sorts numerically (`vg7 < vg11`).

**Left-to-right with numbers** (`CaptionConfirmedPersonOrdering.people`, `Models/CaptionWorkspaceSpeedTools.swift:24-108`):
1. Named faces with a usable rect: finite, positive size, inside [0,1].
2. Then **confirmed** number claims in the same photo, in descending confidence order:
   - Skip an empty name, or an associated face whose group is excluded.
   - Position: the face rect if usable, else the number box (`isLocatedByNumber`).
   - Skip names already placed, compared by canonical key: trim, NFC, lowercase.
3. Rects are mapped through the display orientation.
4. Sort by `midX` ascending, then higher on the image first, then name.

- When any redaction mask exists, `isLocatedByNumber` people are dropped (`RedactedFaceFilter.swift:47-49`).
- Tests: CaptionWorkspaceSpeedToolsTests:1647-1717.

**Phrase and conjunction** (`CaptionNameListStyle`, :112-141):

| Language | Phrase | Conjunction |
|---|---|---|
| bokmal | `Fra venstre:` | `og` |
| nynorsk | `Frå venstre:` | `og` |
| english | `From left:` | `and` |

- The language comes from defaults `descriptionAssistant.language`, else the system locale (nb/no, nn, en), else English.
- Custom overrides are the defaults keys `captionNameList.directionPhrase` and `captionNameList.conjunction`. Blank means "use the language default".
- `joined` gives `"A, B <conj> C"`, **with no Oxford comma**.
- `format` adds the phrase only when there are 2 or more names.
- Settings › Metadata › Variables has a section "Left-to-Right Names" with fields "Phrase" and "Before last name", an "Example" row, and the caption "Used when you type @lr in a caption and by the Description Assistant…".

**Face Management priority strip** (EFMV:483-560; keys at `FaceGroupCollectionView.swift:76-116`):
- Shows 20 chips.
- A bare digit 1–9 names the focused **unnamed** group after slot N, then moves to the next unnamed group.
- Hint: "1–9 names it, then moves on · ↵ edits name".
- This UI overlaps the face-management analyst's area. The slot *data* belongs to this report; the strip UI should be built by whoever owns `ui_faces.rs`.

**Caption Workspace:** ⌃⌥1–9 (or ⌥1–9 when no editor has focus) inserts the i-th left-to-right person (`CaptionWorkspaceView.swift:1680-1700`).

### 1.16 MCP team tools

Sources: `Services/Automation/MCPTeamLibrary.swift`, `MCPServerCore.swift:3044-3069`.

**Tools.** There are exactly four: `list_teams`, `get_team`, `create_team`, `update_team`. **There is no delete.** Every schema has `additionalProperties:false`, and an unknown key gives `invalid_arguments`.

**Gate.**
- Writes require local automation **and** `allowsTeamCreation == true`.
- Settings toggle: "Allow team creation and updates". Caption: "Allows AI clients to add teams and update existing player rosters while preserving linked faces…".
- Reads require only that automation is enabled.
- The gate is re-checked just before publishing a write.

**Failure codes:** `team_creation_disabled` ("Enable local automation and Allow team creation and updates in Photo Agent Settings."), `cloud_library_unavailable`, `invalid_arguments`, `team_already_exists`, `team_not_found`, `stale_team_revision` ("This team changed since you read it. Call get_team…"), `team_storage_unavailable`, `team_review_queue_full`.

**Field schemas:**

| Field | Rule |
|---|---|
| `teamID` | UUID |
| `name` | 1–256 characters, ≤ 1024 bytes, no control characters, trimmed |
| `sport` | The 10-value enum |
| colour | `{r,g,b}` in 0…1, or `"#RRGGBB"`. Nullable for secondary and goalkeeper in updates |
| `roster` | ≤ 1000 rows of `{number 0…9999, playerName}`. Numbers unique, sorted |
| `staff` | ≤ 100 rows of `{name, role?}`. Names unique case-insensitively. Role defaults to "Coach" |

**`list_teams {sport?, query?}`** returns:
- `teams[]`: `{teamID, name, sport, primaryColor, secondaryColor?, goalkeeperColor?, playerCount, staffCount, linkedFaceCount, updatedAt ISO, revision}`.
- Plus `count`, `storage`, `teamCreationEnabled`, `undownloadedCount`.
- `revision` is `"sha256:" + hex(file bytes)`.

**`get_team {teamID}`** returns:
- The list-entry fields.
- `roster[{number, playerName, hasLinkedFace}]` and `staff[{name, role}]`.
- `knownPersonID` and the tagging key are never exposed.

**`create_team`:**
- Required: `teamID, name, sport, primaryColor, roster`. `staff` is optional.
- It is idempotent: an identical retry returns `created:false`, and a difference gives `team_already_exists`. A tombstoned id gives `team_already_exists`.
- The file is published with no-overwrite semantics (`linkat`).

**`update_team {teamID, expectedRevision?, name?, sport?, colours?, roster | (upsertPlayers, removeNumbers), staff | (upsertStaff, removeStaff)}`:**
- Validation:
  - Mixing a full replacement with incremental fields is invalid.
  - At least one change is required.
  - A stale `expectedRevision` gives `stale_team_revision`.
- Players:
  - A full roster replacement uses `preservingFaceLinks`.
  - Incremental: removals first, then upserts by number. An existing number keeps its id. Then links are re-run.
- Staff: upsert by key. The name is respilled and the role is set only if given. New members default to "Coach".
- The tagging key is preserved.
- Returns `changes {playersAdded, playersUpdated, playersRemoved, staffAdded, staffUpdated, staffRemoved, preservedFaceLinks}`.

**iCloud review queue:** proposals live in `Automation/TeamImports/` and are reviewed in `TeamImportReviewView`. Rust reads and decides them (`src/team_review_queue.rs`, Teams › Review Imports in `src/app/ui_team_import_review.rs`, SwiftUI ebe7aff1), but its own MCP helper still refuses writes with iCloud on (`cloud_library_unavailable`) instead of queuing them.

**Emblems (SwiftUI ebe7aff1):** `TeamEmblem` → `src/team_emblem.rs`; `TeamEmblemView`/`TeamBadge` → `src/app/team_emblem_view.rs`; the editor's Emblem section → `src/app/ui_team_emblem_editor.rs`.

**Tests:** MCPServerCoreTests:501-1046.

### 1.17 Keyboard shortcuts and menus (sports-related)

- **No menu-bar commands** exist for Teams or Match in SwiftUI.
- **Match Setup:** Return = Save & Resolve.
- **Picker:** ↑ / ↓ / Return.
- **Library:** Done = Return.
- **Import, export and Person Names sheets:** Return confirms, Esc cancels.
- **Review queue:** see §1.4.
- **Face grid** (another analyst's area): digit 1–9 names a group from a priority slot; Return edits the name.

### 1.18 Constants summary

| Constant | Value | Ref |
|---|---|---|
| OCR confidence threshold | 0.5 (setting) | FRVM:1081 |
| Minimum number height | 0.02 of image height (setting) | FRVM:1083 |
| Jersey working image | 4096 px | FaceDetectionService:11-17 |
| Tiles | full frame + 3×3 + 4×4, 15 % overlap | JerseyDetectionService:61-83, 151-167 |
| Dedup IoU | 0.3, or centre containment | :233-241 |
| Merge overlap | intersection > 0.3 × union | JerseyReadingMerger:76-81 |
| Uncertain reading | < 0.75 | NumberDetection:81 |
| Colour sample | box +60 %, 16×16, median, alpha > 16 | :247-331 |
| Torso | gap 0.2h, height 1.5h, width 1.8w, minimum 0.3 of face | ClothingFeatureService:16-49 |
| k-means | k=2, Lab D65, ΔE76, 12 iterations, < 0.5 converge | TeamColorClusterer:31-95 |
| Kits look alike | ΔE < 20 | KitColorCheck:20 |
| Minimum cluster confidence | 0.5 | KitColorCheck:21 |
| Merge-plan colour distance | RGB < 0.25 | FRVM:804-853 |
| Jersey pass concurrency | `max(4, min(8, cores))` | FRVM:2982+ |
| Live resolve cadence | `max(2 s, 20 × duration)` | FRVM:285-294 |
| Pass saves | 5 s with edits, 15 s with numbers only, final save retried ×6 | FRVM:3060-3153 |
| Undo history | 100 steps | FRVM:476-562 |
| Number crop source | 1400 px | NumberCropService:109-118 |
| Number range in teams | 0…9999 (OCR 0…99) | Team.swift:40 |
| Tagging key | 2–4 ASCII letters | TeamRecord:184-192 |
| Team editor autosave | 500 ms | TLV:984 |
| Tombstone retention | 30 days | RosterStore:149 |
| Queue widths | default 340 (280–540); expanded 760 (560–1400); key `reviewQueueExpanded` | EFMV:1038-1531 |

## 2. What exists in Rust today

All paths are relative to the Rust repo root.

**Verdict scale:**
- **None:** absent.
- **Stub:** something exists but does not work like SwiftUI.
- **Partial:** a subset exists.
- **Close:** behaves mostly like SwiftUI.

| Area | Rust location | Verdict | Notes |
|---|---|---|---|
| Jersey OCR | — | **None** | `JERSEY_OCR_FILENAME = "jersey_ocr.onnx"` (`src/ai_masking.rs:45`) is only probed for presence (`:309-329`; badge in `src/settings_window/transcription.rs:700-733`). There is no spec, URL, SHA or inference. The doc comment names a `detect_jersey_number_for_face` that does not exist (`:3215`). |
| Number parsing | `parse_jersey_digits` `src/ai_masking.rs:3194-3211` | Stub | Takes the first 1–4 digit run. SwiftUI accepts 0…99 with at most one non-digit and rejects dates, `026` and `100`. |
| Digit source | `run_jersey_and_clothing_scan` `src/app/drawers/media_tools.rs:2424-2536` | Stub | Digits come from the photo's **existing caption**, not pixels. It decodes 512 px previews **on the UI thread**. Only the first face of each unnamed cluster is used. |
| "Number detection" | `detect_jersey_contrast_score` `src/ai_masking.rs:3217-3255` | Stub | Luma standard deviation inside the torso box. Reads no digits. |
| Torso box | `torso_roi_for_face` `src/ai_masking.rs:2973-2980` | Stub | 2.2w × 2.4h. SwiftUI uses gap 0.2h, height 1.5h, width 1.8w on an unpadded face box. |
| Clothing re-ID | `ClothingSignature`, `extract_clothing_signature`, `clothing_cosine_similarity` `src/ai_masking.rs:2984-3089` | Extra | Not in SwiftUI's jersey flow. It may stay as an optional helper but must not drive claims. |
| Team-colour clustering | — | **None** | No Lab, k-means, `couldBeSameShirt` or KitColorCheck. |
| Player resolution | `match_jersey_against_rosters` `src/ai_masking.rs:3149-3191` | Stub | Ranks Match Setup teams first. It has no side, no ambiguous/notFound outcome and no claim state. |
| Number data and persistence | `JerseyScanCandidate` `src/ai_masking.rs:3135-3146`; `jersey_scan_candidates` in `src/app/mod.rs:255-256` | **None** | In memory only. `rejected` is never set. Nothing per folder. |
| Group number | `FaceCluster {id,name,face_ids,ignored,representative_face_id}` `src/faces.rs:128-136` | **None** | No `manualNumber`, no `knownPersonID`, no excluded-from-Person-Shown flag. |
| Review queue | `render_jersey_scan_modal` `src/app/drawers/media_tools.rs:2538-2757`, mounted at `src/app/mod.rs:4364` | Stub | Rows show "Bib #". "Confirm & Name" writes `cluster.name` directly (`:2697-2729`), **bypassing `FaceDatabase::rename_cluster`** (`src/faces.rs:429-459`, which merges same-named clusters). "Skip" just removes the row. No correction, undo, team switching, ordering, unlisted list, crops or keyboard. |
| Confirm places the face in groups | — | **None** | `FaceDatabase` already has the primitives: `split_detection(s)_to_new_cluster` (`src/faces.rs:567-572`), `move_detections_to_cluster` (`:625`), `merge_clusters` (`:683`), `rename_cluster` (`:429`). |
| Scan controls | "Jerseys & Clothing" button `src/app/ui_faces.rs:1578-1594`; `scan_faces_in_folder` `src/app/faces_teams.rs:8-~210` | **None** | No jersey toggle, no "Scan Jerseys Only", no confirmation dialogs, no 4096 px mode for jerseys (the face scan does choose 2048/4096 through `load_preview_dynamic`), no live publication, no toggle restore. |
| Sports lens | — | **None** | |
| Team model | `TeamMember`, `Team`, `TeamStore` `src/teams.rs:10-105` | Partial | Has `short_code` (can serve as the tagging key), free-text `category` (sport), a single `kit_color_hex: u32`, `members` (staff = members with an empty number and a free-text role), and slug ids. Missing: sport enum, secondary and goalkeeper colours, staff model, member ids, `known_person_id`, `created_at`/`updated_at`. |
| Team persistence | `load_team_store` / `save_team_store` `src/teams.rs:727-743` | Partial | A single `app_config_dir()/teams.json`, written non-atomically. Demo teams when the file is missing (`:644-725`). No tombstones. |
| Roster text import | `parse_roster_lines` `src/teams.rs:538-642` | Close+ | Handles text/CSV/TSV/semicolon, a BOM and a trailing `(Head Coach)` role. `upsert_member` dedupes by **name**, not number (`:292-317`), which differs from SwiftUI's merge by number. |
| Bundle import/export | `import_bundle_json` / `export_bundle_json` `src/teams.rs:148-217` | Partial | Snake_case keys, matching by name or short code. The drawer always skips conflicts. No strategy picker, no schemaVersion check. |
| Roster PDF | `export_team_roster_pdf` `src/teams.rs:1058-1230` | Close | A4, two columns, kit swatch, face thumbnails. Missing the staff line. No save dialog (it writes to the folder or Desktop, `src/app/drawers/teams.rs:58-134`). |
| Teams UI | `render_drawer_teams` `src/app/drawers/teams.rs:4-1312` (396 px drawer, Shift+T) | Partial | Create (name/code/category/org), flat list, ★ active toggle, delete, paste import, quick add, filter. **No editing after creation**, no staff section, no kit picker, no search/sport grouping, no inline row edit, no face tile, no duplicate (SwiftUI has none either). |
| Match Setup model | `MatchSetupMode`, `MatchSetupConfig {mode, home_team_id, away_team_id, event_team_id}` `src/teams.rs:954-1031` | Partial | Stored at `<folder>/.photo_metadata/match_setup.json` (atomic, `:1041-1050`). **`load_folder_match_setup` (`:1034-1039`) is never called outside tests**: `match_setup` starts at default (`src/app/mod.rs:1322`). `apply_active_teams` overwrites the **global** `active_team_ids`. No snapshots, no swap/confirm flags, no RAW/JPEG parent inheritance. |
| Match Setup UI | `src/app/drawers/teams.rs:310-557` | Stub | Home/Away/Startlist buttons **cycle** through teams. No picker, search, swatch, sport filter, kit check, swap, ambiguous card, inline creator, or Save & Resolve. |
| Person Names links | — | **None** | The store exists: `load_structured_person_shown` / `save_structured_person_shown` `src/structured_import.rs:1210-1234`. |
| Linking players to faces | `rename_cluster_with_team_lookup` `src/app/faces_teams.rs:760-799`; `lookup_code` `src/teams.rs:346-392` | Partial | Typing `9`, `#9` or `nor9` in the face rename field or Person Shown resolves a roster name (`src/app/input.rs:2268-2292`). No Known-People link per player. |
| Priority people / roster in `@` | `prioritized_folder_people` `src/app/browser.rs:514-531`; `merge_mission_and_roster_people` `src/planning.rs:494-544` | Partial | Roster players appear with badge "Roster" and role `#9 Team`. No numbered slots, no codes (`InlineMentionCandidate` has no code field, `src/inline_mentions.rs:47-63`), no staff ordering. |
| `@lr` / `@all` / `f<i>` | — | **None** | |
| Left-to-right | `FaceDatabase::named_persons_left_to_right` `src/faces.rs:718-749`; `format_persons_sentence` `src/templates.rs:856-867` | Partial | Named clusters only; ignores numbers. The phrase is **hard-coded English with an Oxford comma** (`"From left: A, B, and C"`, `:864`). SwiftUI gives "A, B and C" with a localized or custom phrase. |
| `{number}` variable | `src/variable_provenance.rs:1448-1455`; `src/templates.rs:878` | Stub | Resolves only from a custom variable named `number`. |
| Planning | `PlannedMission.match_team_ids: Vec<String>` `src/planning.rs:725`; chips `src/app/ui_planning.rs:2886-2968` | Stub | A flat list with no roles. Seeding appends to the global `active_team_ids` (`src/app/browser.rs:480-497`, `src/app/scopes_workspace.rs:1014-1022`, `src/app/batch_ops.rs:2443-2450`) and never writes a folder match setup. |
| MCP | `src/mcp.rs:707-737` (schemas), `:1266-1371` (dispatch), capability `team-library` `:1116` | Stub, **buggy** | `get_team` matches the JSON key `"code"` and `update_team` writes `"code"` / `"sport"`, but the struct keys are `short_code` / `category`, so these writes are silently lost (verified at `src/mcp.rs:1266-1330`). Writes `linked_known_person_id`, which the struct drops. No `create_team`, no staff, no revisions, no write gate. |
| Face-data reset | — | **None** | Only `KnownPeopleDatabase::purge_biometric_data` (`src/faces.rs:1592`). |
| Model download infrastructure | `src/face_models.rs:42-73, 100-113, 210-223, 285-439, 832-852`; `src/ai_masking.rs:67-160, 404-540`; `src/ai_mask_downloads.rs:115-311` | Reusable | Curl to a tmp file, then exact byte count, SHA-256 and an atomic rename, with progress and cancel. Both kind enums are closed. `download_and_verify_model_into` is private and tied to face models. |
| Vision FFI | `mod apple_vision` `src/faces.rs:1830-2183` | Reusable pattern | Raw `objc_msgSend` transmutes, CGImage from owned RGBA, synchronous `performRequests:error:`, autorelease pool. No objc crates. |
| Clean feed | `src/app/clean_feed.rs` | Exists | Can be fed the focused review photo (§1.4). |
| App state | `src/app/mod.rs:255-256, 620-633, 1321-1334`; `InputFieldId::Team*` `src/app/types.rs:659-667` | — | Sports state is spread over fields in `PhotoApp`. |
| Shortcuts | `ToggleTeamsDrawer` Shift+T (`src/shortcuts.rs:84/440/691/1106`; `src/app/input.rs:1900-1905`); menu "Team Manager & Rosters..." (`src/main.rs:125/247`) | — | No shortcuts for jersey review, Match Setup or priority naming. SwiftUI has no menu items for these either. |

**Summary of faithfulness.**
- **Reusable as is:** the roster PDF, roster text parsing, the FFI pattern and the download infrastructure.
- **Upgrade in place:** the team model, the team drawer and match setup persistence.
- **Replace:** the jersey modal and the heuristic scan.
- **Fix now** (small, independent): the MCP key bug and the never-loaded match setup.

## 3. Work items

### 3.0 OCR recommendation

**Design.** Put a small engine trait behind the detection pipeline, so tiling, parsing, dedup, colour and association are shared and tested once:

```rust
// src/jersey_ocr/mod.rs
pub struct TextReading { pub text: String, pub confidence: f32 /* calibrated 0..1 */, pub raw_confidence: f32, pub bbox: FaceBox /* top-left, crop-normalised */ }
pub trait TextRecognizer: Send + Sync {
    fn id(&self) -> OcrEngineId;                          // AppleVision | PaddleOnnx
    fn recognize(&self, rgba: &image::RgbaImage) -> anyhow::Result<Vec<TextReading>>;
    fn tile_plan(&self) -> TilePlan;                      // engine-specific, see below
}
pub fn best_available_recognizer(pref: OcrEnginePreference) -> Option<Arc<dyn TextRecognizer>>;
```

**A. macOS: Apple Vision `VNRecognizeTextRequest` through raw objc FFI** (`src/jersey_ocr/apple_vision.rs`, `#[cfg(target_os = "macos")]`). This is the default on macOS: no download, and it matches SwiftUI.
- **Copy the existing helpers.** Take `msg_id`/`msg_void`/`msg_f32`/`msg_cgrect`, the CGImage-from-RGBA builder and the autorelease-pool handling from `src/faces.rs:1862-2077`. Copy them rather than editing `faces.rs`, which the face work owns.
  - Optional follow-up, after the face work lands: move the shared FFI helpers into `src/apple_ffi.rs`.
- **Call sequence:**
  1. `req = [[VNRecognizeTextRequest alloc] init]`.
  2. `[req setRecognitionLevel: 0]` (NSInteger; 0 = `VNRequestTextRecognitionLevelAccurate`).
  3. `[req setUsesLanguageCorrection: NO]` (BOOL passed as `i8`).
  4. `[req setRecognitionLanguages: @[@"en"]]`. Build the NSString with `[NSString stringWithUTF8String:]` and the array with `[NSArray arrayWithObject:]`.
  5. `handler = [[VNImageRequestHandler alloc] initWithCGImage:cg options:@{}]`, then `[handler performRequests:@[req] error:&err]`. This is synchronous and needs no blocks, exactly as in `faces.rs`.
  6. For each `obs` in `[req results]` (a `VNRecognizedTextObservation`):
     1. `cands = [obs topCandidates: 1]`; skip if `count == 0`.
     2. `c = [cands objectAtIndex: 0]`.
     3. `text = [[c string] UTF8String]`, copied into a Rust `String` before the pool pops.
     4. `conf = [c confidence]` (an f32 msgSend).
     5. `bbox = [obs boundingBox]`: a CGRect with a bottom-left origin. Flip it to top-left.
  7. Release `req` and `handler`, then pop the pool.
- Requires macOS 10.15 or later. Create one request per call; Vision objects are cheap and this avoids sharing them across threads.
- **Confidence:** pass Vision's value through unchanged (`confidence = raw_confidence`), so SwiftUI's 0.5 threshold and the 0.75 "uncertain" mark keep their meaning.
- **Tile plan:** exactly SwiftUI's: full frame + 3×3 + 4×4 with 15 % overlap (§1.1). Each tile is copied into its own RGBA buffer (`image::imageops::crop_imm(..).to_image()`), which is what `materializeCrop` does.

**B. Cross-platform fallback: PaddleOCR mobile models through `ort`** (`src/jersey_ocr/paddle.rs`), downloaded on demand. All files are Apache-2.0 and pinned to commits.

| Role | File | Source URL (pinned) | Bytes | SHA-256 |
|---|---|---|---|---|
| Text detection (DBNet, PP-OCRv4 mobile) | `jersey_ocr_det_ppocrv4.onnx` | `https://huggingface.co/SWHL/RapidOCR/resolve/1cfba2e90fc938db55889873735088de210cc173/PP-OCRv4/ch_PP-OCRv4_det_infer.onnx` | 4,745,517 | `d2a7720d45a54257208b1e13e36a8479894cb74155a5efe29462512d42f49da9` |
| Text recognition (en PP-OCRv5 mobile rec, CTC) | `jersey_ocr_rec_en_ppocrv5.onnx` | `https://huggingface.co/monkt/paddleocr-onnx/resolve/7b02d0a30a07ba2b92ad1ff5a8941ae2c633de65/languages/english/rec.onnx` | 7,830,888 | `4e16deb22c4da6468bdca539b2cd3c8687825538b67109177c47d359ab994cd7` |
| Recognition dictionary (436 lines, starts `0`…`9`, `A`…`Z`, `a`…`z`) | `jersey_ocr_rec_en_dict.txt` | `https://huggingface.co/monkt/paddleocr-onnx/resolve/7b02d0a30a07ba2b92ad1ff5a8941ae2c633de65/languages/english/dict.txt` | 1,416 | `e025a66d31f327ba0c232e03f407ae8d105e1e709e7ccb3f408aa778c24e70d6` |

Total: about **12.6 MB**.

Alternatives, all checked:

| Model | Source | Bytes | SHA-256 | Notes |
|---|---|---|---|---|
| English PP-OCRv3 det | SWHL `PP-OCRv4/en_PP-OCRv3_det_infer.onnx` | 2,423,224 | `f139598bc2af4e4b6fe98dec11574e30edfdd91fc94ac1425c18ace3bd5a866b` | Smaller detector |
| PP-OCRv3 det | monkt `detection/v3/det.onnx` | 2,429,873 | `ee40e80071ba3a320d4efda75f3e22047a7d049e9bf7bcaaf9daea23fc21b935` | |
| PP-OCRv3 en rec | SWHL `PP-OCRv3/en_PP-OCRv3_rec_infer.onnx` | 8,967,018 | `ef7abd8bd3629ae57ea2c28b425c1bd258a871b93fd2fe7c433946ade9b5d9ea` | Needs PaddleOCR `en_dict.txt` |

Do **not** use monkt `detection/v5/det.onnx`: it is the 88 MB server model. The `ocrs` crate (rten runtime) would work but adds a second inference runtime. It is not recommended, since `ort` is already a dependency.

**Pipeline**, all in plain Rust plus `image`:
1. **Detection preprocessing.** Resize so the long side is at most `limit_side_len`, with both sides rounded to multiples of 32. Then scale `/255` and normalise with PaddleOCR's DB values: mean `[0.485,0.456,0.406]`, std `[0.229,0.224,0.225]`. PaddleOCR feeds BGR from OpenCV; feed BGR to match, and confirm on test images. Layout is NCHW f32.
2. **DB postprocessing.**
   1. Threshold the probability map at 0.3.
   2. Find 4-connected components. `src/ai_masking.rs:1770 connected_components_4` is private; write a small rectangular version or make it `pub(crate)`.
   3. For each component, take the axis-aligned box and its mean probability. Keep boxes with score ≥ 0.5 (the PaddleOCR default is 0.6; jersey digits benefit from a lower value).
   4. Unclip, i.e. expand by `area*1.5/perimeter` on each side. Clamp. Drop boxes shorter than 3 px.
   5. Rotated boxes are not needed: jersey digits are close to upright.
3. **Recognition preprocessing.** Crop each box from the *source tile at full resolution*. Resize to height H, keeping the aspect ratio, with the width capped at 320 and right-padded with zeros. Normalise `(x/255 - 0.5)/0.5`.
   - Read H from the session's input shape. If it is dynamic, use **48**, the PP-OCRv5 default. The monkt config claims 32, so verify this when the model loads.
4. **CTC greedy decode.** Take the argmax per timestep, collapse repeats and drop blank (index 0). Character `i` is `dict[i-1]`; an index past the dictionary is a space. `raw_confidence` is the mean of the kept characters' max probabilities.
5. **Calibration** to Vision's scale, so the shared 0.5 threshold and 0.75 "uncertain" mark work unchanged:
   - Start with `confidence = clamp((raw - 0.5) / 0.45, 0, 1)`: raw 0.725 maps to 0.5 (accept) and raw 0.84 to 0.75.
   - Store `raw_confidence` and `engine` on each detection, so this can be re-tuned later without rescanning.
   - Put the formula behind a const and test it.
6. **Tile plan** for the Paddle engine. DBNet is fully convolutional and finds small text much better than Vision does at a fixed size, so 25 tiles are unnecessary.
   - Start with the full frame at `limit_side_len = 2048`, plus 2×2 tiles with 15 % overlap at `limit_side_len = 1536`.
   - Run through the same dedup.
   - Tune against Vision on a set of sports photos, with a debug command or test that runs both engines.
7. **Sessions.** Use `face_models::build_ort_session` (`src/face_models.rs:832-852`; CoreML EP on macOS, at most 4 intra-op threads). Cache the two sessions in `OnceLock<RwLock<Option<…>>>` slots, as `ai_masking.rs` does.

**Download wiring:**
- Reuse the AI-mask artifact machinery instead of the face-model one, because it already supports several artifacts per model:
  - Extract the per-artifact loop of `download_and_verify_ai_mask_model` (`src/ai_masking.rs:404-540`) into `pub fn download_and_verify_artifacts(artifacts: &[AiMaskModelArtifact], cancel: &AtomicBool, progress: Option<&AiMaskDownloadProgress>) -> Result<Vec<PathBuf>>`.
  - Have the existing function call it.
  - Declare `pub static JERSEY_OCR_ARTIFACTS: [AiMaskModelArtifact; 3]` in `src/jersey_ocr/paddle.rs`.
- **Do not** add a variant to `AiMaskModelKind`. `AiMaskModelKind::ALL` is iterated by the develop and mask UIs in at least 8 files, and the OCR model would show up there.
- Replace the `JERSEY_OCR_FILENAME` presence probe in `VisionModelStatus::probe` (`src/ai_masking.rs:309-329`) with "all three artifacts present at the expected size".
- Add Download and Remove buttons next to the existing badge in `src/settings_window/transcription.rs:700-733`. Run the download on a background thread with `AiMaskDownloadProgress`, as `download_ai_mask_models` does (`src/app/drawers/media_tools.rs:66-226`).

**Engine selection:**
- Add a setting `jersey_ocr_engine: Auto | AppleVision | Paddle` with default `Auto`:
  - macOS: Vision.
  - Elsewhere: Paddle when installed.
  - Otherwise: show "Download the jersey OCR model (12.6 MB)" with a button in the scan confirmation, and do not run the pass.
- Keep the jersey scan disabled when no engine is available.

### 3.1 Prioritised work items

**Sizes:**
- S: up to 1 day.
- M: 2–4 days.
- L: 1–2 weeks.

**Priorities:**
- P0: the core macOS sports workflow.
- P1: parity features.
- P2: polish.

Items are listed in priority order. §4 gives the build order and the files each item touches.

---

#### S1. Fix MCP team key bug (P0, S)
- **Build:**
  - `get_team` should look up `short_code`, not `"code"`.
  - `update_team` should write `short_code` and `category`, not `code` and `sport`.
  - Stop writing `linked_known_person_id`, which the struct drops.
  - Add a regression test that round-trips through `TeamStore`.
  - This is a stop-gap until S19.
- **SwiftUI refs:** n/a. This is a Rust bug.
- **Rust:** `src/mcp.rs:1266-1330`.
- **Data model:** none.
- **Apple-only:** none.
- **Depends on:** nothing.

#### S2. Team model upgrade and per-file storage (P0, M)
- **Build:**
  - `TeamSport` enum: the 10 values, serialised with SwiftUI raw names (`football` … `iceHockey` … `other`), plus display names and icons.
  - Secondary and goalkeeper kit colours.
  - Staff.
  - Member ids and `known_person_id`.
  - A sanitised tagging key.
  - Timestamps.
  - Merge-by-number roster import (RosterTextImporter semantics).
  - `preserving_face_links`.
  - `kit_colors()`, `player_for_number()`.
  - Per-file storage with tombstones and atomic writes.
  - Bundle import and export compatible with SwiftUI's `TeamLibraryBundle` (camelCase, `schemaVersion: 1`, `knownPersonID` stripped), with the three conflict strategies. Keep reading the current Rust snake_case bundle.
- **SwiftUI refs:** `Models/TeamRecord.swift:10-257`, `Models/Team.swift:14-51, 111-347`, `Services/RosterStore.swift:149-516`. See §1.8–1.9.
- **Rust:** `src/teams.rs`:
  - structs `:10-105`
  - `create_team` `:240-282`
  - `upsert_member` `:292-317` (switch to merge by number)
  - `import_bundle_json` / `export_bundle_json` `:148-217`
  - `load_team_store` / `save_team_store` `:727-743`
  - `parse_roster_lines` `:538-642` (keep; add a 0…9999 check for roster use)
- **Data model** (all `#[serde(default)]`, additive):
  - `Team.sport: Option<TeamSport>`. On load, migrate from `category` by matching names case-insensitively: football/fotball/soccer, handball/håndball, basketball, ice hockey/ishockey, volleyball, rugby, american football, athletics/friidrett, cycling/sykkel. Keep `category` for display and back-compatibility.
  - `Team.secondary_color_hex: Option<u32>`, `Team.goalkeeper_color_hex: Option<u32>`. Keep `kit_color_hex` as primary.
  - `Team.tagging_key: Option<String>`, sanitised to 2–4 lowercase ASCII letters, truncated. Initialise from the sanitised `short_code` when it is valid. Keep `short_code`, because `\code\` Photo Mechanic expansion (`src/teams.rs:453-482`) depends on it.
  - `Team.staff: Vec<TeamStaffMember{id, name, role}>`. On load, move members with an empty `number` into staff; the role defaults to "Coach".
  - `TeamMember.id: String`, `TeamMember.known_person_id: Option<String>`, using the same type as Known People ids in `src/faces.rs`.
  - `Team.created_at`, `Team.updated_at` (chrono).
  - Storage: `app_config_dir()/teams/<id>.json` plus `<id>.deleted` tombstones kept 30 days.
    - Migrate once from `teams.json`, renaming it to `teams.json.migrated`.
    - Keep `active_team_ids` in `app_config_dir()/teams/state.json` as a legacy fallback, used only when the current folder has no match setup.
    - Drop the demo teams (`:644-725`) for new installs, or keep them only when no file exists at all. That is a product decision.
- **Apple-only:**
  - iCloud gets no replacement; storage is local only. The per-file layout keeps a future sync possible.
  - SF Symbols map to `src/ui/icons`.
- **Depends on:** nothing.

#### S3. Match setup model, persistence and folder load (P0, M)
- **Build:** extend `MatchSetupConfig` into the equivalent of SwiftUI's `MatchRoster`:
  - Team snapshots.
  - `cluster_mapping_confirmed` and `cluster_flipped`.
  - `last_updated`.
  - Helpers: `is_ready`, `has_both_teams`, `effective_mode`, `swaps_shirt_colors`, `team(side)`, `mention_tags`, `tagged_players`, `tagged_staff`, and a `TeamSheet` builder with `matches()`.
- **Load and save:**
  - Load the setup in `load_directory`, inheriting from the parent folder for `RAW` and `JPEG` subfolders.
  - Store it in app state.
  - The current folder's setup drives roster lookups (`lookup_code`, prioritised people) instead of the global `active_team_ids`.
- **Keep the file at `<folder>/.photo_metadata/match_setup.json`.** It already survives deletion of `.face_data`, which matches SwiftUI's `keptOnReset` guarantee. Extend the schema additively; old files have `mode`, ids and `event_team_id`, and migrate `event_team_id` into the home slot.
- **SwiftUI refs:** `Models/MatchRoster.swift:26-149`, `Models/TeamSheet.swift:5-55`, FRVM:4002-4107 (load, inherit, save, `setMatchTeams`, `setEventStartlist`), `Services/MatchRosterService.swift:53-173`.
- **Rust:**
  - `src/teams.rs:954-1050`
  - `load_directory` `src/app/browser.rs:50` (next to `FaceDatabase::load` at `:170`)
  - `refresh_active_folder_mission_context` `src/app/browser.rs:480-497`: stop the global append, see S18.
  - `lookup_code` `src/teams.rs:346-392`: accept `vg7`, `h7`, `a7`, `b7` and staff codes from the setup.
  - App state `src/app/mod.rs:621, 1322`.
  - For RAW inheritance, reuse the owner-folder logic in `load_folder_mission_context_with_owner` (`src/planning.rs`).
- **Data model:** `MatchSetupConfig { mode, home_team_id, away_team_id, home_team_snapshot: Option<Team>, away_team_snapshot: Option<Team>, cluster_mapping_confirmed: bool, cluster_flipped: bool, last_updated: Option<DateTime<Utc>> }`. `event_team_id` is kept for reading only.
- **Apple-only:** none.
- **Depends on:** S2 (snapshots).

#### S4. Jersey data model and per-folder sidecar (P0, M)
- **Build:** `src/jersey.rs` holding a pure model and storage:

  ```rust
  pub struct JerseyFolderData {            // <folder>/.face_data/jersey_numbers.json, schema_version 1
      pub schema_version: u32,
      pub scanned_for_jerseys: bool,       // drives "Sports lens available" + toggle restore
      pub sports_lens_active: bool,        // persisted activeLens == sports (coordinate with the face analyst's lens enum)
      pub detections: Vec<NumberDetection>,
      pub cluster_manual_numbers: BTreeMap<u64, u8>, // FaceGroup.manualNumber, keyed by FaceCluster.id
  }
  pub struct NumberDetection {
      pub id: String,                      // generate like planning.rs generate_*_id
      pub photo_name: String,              // same key convention as FaceDetection.photo_name
      pub number: u8,                      // 0..=99
      pub confidence: f32,                 // calibrated, see 3.0; 1.0 after human correction
      pub raw_confidence: Option<f32>, pub engine: Option<OcrEngineId>,
      pub bbox: FaceBox,                   // TOP-LEFT normalised (convert all SwiftUI formulas)
      pub jersey_rgb: Option<[f32; 3]>,
      pub team_side: Option<TeamSide>, pub manual_team_side: Option<TeamSide>,
      pub face_id: Option<u64>,            // = SwiftUI DetectedFace.jerseyNumber owner AND associatedFaceID
      pub resolved_player_name: Option<String>,
      pub claim_state: Option<ClaimState>, // None = suggested
  }
  ```

- **One list instead of two.** Use a single list, with the invariant **at most one detection per `face_id`**. That detection plays the role of the face's own `jerseyNumber` fields. SwiftUI's "promotion" step becomes a no-op, and the merge rule "attach only if the face has no number and is not associated" becomes "no detection has this `face_id`".
- **Store manual numbers in the sidecar,** keyed by cluster id. This keeps `src/faces.rs` free of sports fields and avoids conflicts with the face work.
- **On load:**
  - Set `face_id` to None when the face no longer exists; it becomes standalone, as in SwiftUI.
  - Prune `cluster_manual_numbers` entries for missing clusters.
  - Remove duplicate ids.
- **Renames:** follow them with `rename_photo_references`, called next to `self.face_db.rename_photo_references` at `src/app/batch_ops.rs:1415`.
- **Incremental face scans:** drop detections for photos whose faces were rescanned. That mirrors FRVM:2097-2102, which keeps numbers only for unchanged files.
- **Saving:** save atomically. Run a debounced save after each decision.
- **SwiftUI refs:** `Models/NumberDetection.swift:7-108`, `Models/FaceData.swift:172-182, 263-268, 470-652`, `Services/FaceDataStorageService.swift:15-34`.
- **Rust:**
  - new `src/jersey.rs`
  - `src/main.rs` (module declaration)
  - a hook in `src/app/batch_ops.rs:1415`
  - load in `src/app/browser.rs:170`
  - state in a new `src/app/sports_state.rs` (a `SportsState` struct holding the match setup, jersey data, ambiguous ids, review steps, arrivals and the focused review id), added to `PhotoApp` as one field in `src/app/mod.rs`
- **Apple-only:** none.
- **Depends on:** nothing. S3 is needed for resolution.

#### S5. OCR engine trait and Apple Vision text FFI (P0, M)
- **Build:**
  - `src/jersey_ocr/mod.rs`: the trait, `TextReading`, `OcrEngineId`, `best_available_recognizer`.
  - `src/jersey_ocr/apple_vision.rs`: `VNRecognizeTextRequest` through raw objc FFI, exactly as in §3.0.A.
  - A `#[cfg(target_os="macos")] #[ignore]` test that renders "14" into an image and recognises it.
- **SwiftUI refs:** `Services/JerseyDetectionService.swift:99-134`.
- **Rust:** new files only. Copy the FFI helpers from `src/faces.rs:1862-2077`; do not edit `faces.rs`.
- **Data model:** none.
- **Apple-only:**
  - Vision text recognition stays on macOS through FFI.
  - Other platforms get S20 (Paddle).
- **Depends on:** nothing.

#### S6. Jersey detection pipeline (P0, M)
- **Build** pure, unit-tested functions in `src/jersey.rs` (or `src/jersey_detect.rs`). Unit-test each one, porting ST:311-357 and the `Tests/AddJerseyNumbersTests.swift` cases:
  - `tile_regions(grid, overlap=0.15)`
  - `detect_numbers(recognizer, &RgbaImage, cfg) -> Vec<NumberReading>`: full frame plus tiles per `recognizer.tile_plan()`, map tile boxes back, parse, dedup, minimum height, colour
  - `parse_jersey_number(&str) -> Option<u8>`
  - `deduplicate` and `boxes_coincide`
  - `sample_dominant_color(rgba, bbox)`: box +60 %, resize to 16×16 with `image::imageops::resize` (Triangle), per-channel median over alpha > 16
  - `estimate_torso_rect(face_box)` in top-left coordinates: `x = cx − 0.9w`, `y = face.y + face.h + 0.2h`, `w = 1.8w`, `h = 1.5h`, clamped, rejected if ≤ 0.3 of the face size
  - `nearest_torso`, `associate(readings, faces)`
  - `merge_readings(&mut JerseyFolderData, photo, readings, faces)` with the additive rules of §1.1
- **Unpad Vision face boxes.** Rust Vision face boxes are padded (`src/faces.rs:2149-2157`): pad_x 12 %, top 20 %, bottom 10 %. Undo the padding before the torso estimate when `FaceDetection` came from Vision, or re-derive the torso constants for padded boxes. SCRFD boxes are unpadded. Add a `face_box_unpadded(det)` helper in `src/jersey.rs` keyed on the detector. If the detector is not recorded per detection, ask the face analyst to expose it. Otherwise use the padded constants: `gap = 0.2h_raw` with `h_raw = h/1.30`, and so on.
- **Delete the old heuristics:** `torso_roi_for_face`, `detect_jersey_contrast_score`, `parse_jersey_digits` and `match_jersey_against_rosters`, once S11 replaces the modal.
- **SwiftUI refs:** `Services/JerseyDetectionService.swift:41-331`, `Services/ClothingFeatureService.swift:16-49`, `Services/JerseyReadingMerger.swift:15-81`, `Services/FaceDetectionService.swift:284-390`.
- **Rust:** new `src/jersey.rs` (or `src/jersey_detect.rs`); later removal in `src/ai_masking.rs:2973-3255`.
- **Data model:** `NumberReading { number, confidence, raw_confidence, bbox, rgb }`.
- **Apple-only:** CGImage cropping and drawing are replaced by the `image` crate.
- **Depends on:** S4, S5.

#### S7. Resolution engine (P0, M)
- **Build** in `src/jersey_resolve.rs`, pure and unit-tested:
  - `PlayerResolver`.
  - sRGB↔Lab (D65) and ΔE76.
  - `cluster_team_colors` (k=2, the §1.3 rules).
  - `couldBeSameShirt`.
  - `KitColorCheck::evaluate`.
  - `apply_resolution`, `reconcile_number_claims`: side, sticky rejected, confirmed survives only while the name is unchanged, the dragged-onto-person rule, auto-confirm when the same photo has an independent face name.
  - `resolved_display_name`, using the Known Person name when the player is linked.
  - `clear_manual_team_sides` when the mode or ids change.
  - Pinning the side on confirm.
  - `run_sports_resolution(is_automatic)`, which fills `ambiguous_ids`.
- **Tests to port:** ST:143-249, `Tests/TeamColorClustererTests.swift:10-133`, `Tests/AddJerseyNumbersTests.swift:159-177`.
- **SwiftUI refs:** `Services/PlayerResolver.swift:23-43`, `Services/TeamColorClusterer.swift:31-176`, `Services/KitColorCheck.swift:20-39`, FRVM:4111-4299, 4445-4471.
- **Rust:** new `src/jersey_resolve.rs`. Calls from `src/app/sports_state.rs`.
- **Data model:** `Resolution {Resolved{player, side}, Ambiguous{home, away}, NotFound}`; `ShirtColorCluster {home_lab, away_lab, confidence}`.
- **Apple-only:** none; this is pure math.
- **Depends on:** S2, S3, S4.

#### S8. Jersey pass, scan controls and live publication (P0, L)
- **Build:**
  1. **`start_jersey_pass` / `cancel_jersey_pass`** in a new `src/app/jersey_scan.rs`, modelled on `scan_faces_in_folder` (`src/app/faces_teams.rs:8-210`):
     - Background thread.
     - A rayon pool of `max(4, min(8, cores))`.
     - Decode at 4096 px with `load_preview_dynamic`.
     - For each photo: `detect_numbers`, then `associate` against a snapshot of that photo's faces.
     - Results go over a channel. The UI side merges them, records arrival waves, and runs live resolution every `max(2 s, 20 × duration)`.
     - Saves after 5 s if there are user edits, or 15 s with numbers only.
     - The final save is retried up to 6 times. A cancelled pass keeps its numbers.
     - Error texts as in FRVM:3120-3124.
  2. **"Add Jersey Numbers"**: an incremental face scan, then the pass. **"Scan Faces + Jerseys"**: a full face rescan, then the pass.
     - v1 may run them one after the other, at the cost of decoding twice. The behaviour is equivalent, because the jersey-only `associate` gives the same result as association during the scan.
     - v2 can feed numbers from inside the face-scan chunk loop.
  3. **Jersey toggle:** `sports.scan_jerseys_enabled`. The scan-button logic follows `triggerConfiguredScan`. The two confirmation dialogs use the exact texts in §1.7, and there is a "Scan Jerseys Only" menu item.
  4. **Restore the toggle on folder open:** turn it on if the folder has numbers or the Sports lens is active. Never turn it off.
  5. **Lens:** set the Sports lens when a pass starts. Offer the Sports lens when the folder has jersey data or a scan is running.
- **SwiftUI refs:** FRVM:95, 262-306, 345-401, 2923-3153; `Views/Faces/FaceJerseyScanConfirmation.swift:6-34`; `Views/Faces/FaceBarView.swift:433-475, 897-901`; EFMV:241-242, 749-766, 795-809; tests `Tests/AddJerseyNumbersTests.swift:56-157`, `Tests/JerseyScanChoiceTests.swift:36-88`.
- **Rust:**
  - new `src/app/jersey_scan.rs` and `src/app/ui_sports_dialogs.rs` (the confirmation modals)
  - a modal mount in `src/app/mod.rs`, replacing the `render_jersey_scan_modal` mount at `:4364`
  - **hooks in `src/app/ui_faces.rs`**, coordinate: one call to `self.render_jersey_scan_toggle(cx)` next to the face scan button, and one menu item. Replace the "Jerseys & Clothing" button (`:1578-1594`).
  - `src/app/faces_teams.rs`: only an optional `on_scan_complete` callback to chain the pass.
- **Data model:** `SportsState { scan_jerseys_enabled, pass: Option<JerseyPassHandle>, arrivals: HashMap<String, u32>, wave: u32 }`.
- **Apple-only:** none, apart from the OCR engine.
- **Depends on:** S4–S7. S10 for live crops.

#### S9. Review-queue model (P0, L)
- **Build:** pure logic in `src/jersey_review.rs`, unit-tested by porting ST:961-1182, 1286-1347 and 1563-1668:
  - **Items and reasons.** Matched and unlisted lists, filtered by the browser's star/label/filter scope when one is active.
  - **Ordering.** Arrival wave; then photo rank computed over *all* claims; then natural filename order; then id. Within a photo: number-only first, then `minX`.
  - **Decisions:**
    - confirm
    - reject
    - reject every unlisted claim with number N
    - assign side
    - switch team (needs `other_team_match`)
    - correct number (works without a roster)
    - bind a number to a cluster
    - detach from a face
    - "remove player" (reject every claim with that name)
    - exclusion rejects claims (when the face analyst adds an "excluded from Person Shown" flag)
  - **Undo.**
    - `ReviewStep { action, changes: Vec<ClaimChange{before, after, face_side, face_number, was_ambiguous}>, clusters_before: Option<FaceDbSnapshot>, revision_before, revision_after }`, keeping 100 steps.
    - `last_review_step` validity rules.
    - The keyboard-undo condition `revision_after == user_edit_revision`.
    - `undo_last_review_step` restores the claims, clusters and ambiguous ids, and returns the id to focus.
    - Needs a global `user_edit_revision: u64` counter, bumped on every face/claim edit.
  - **`JerseyGroupPlan`** (Existing, MoveFace, NameGroup, NewGroup, NewPlayer) and `apply_plan`, using `FaceDatabase::{rename_cluster, move_detections_to_cluster, split_detection_to_new_cluster}`. **Always rename through `rename_cluster`**, so same-named clusters merge; the current modal bypasses it.
  - **Confirmed player cards.** Union of photos, sorted by count, then name.
  - **`confirmed_numbers_by_cluster`.** At most one per photo, the highest confidence, only where no *visible* face of that cluster is in the photo.
- **SwiftUI refs:** FRVM:404-695, 1366-1410, 3967-3985, 4400-4670; EFMV:1408-1415, 1538-1546.
- **Rust:** new `src/jersey_review.rs`; state in `src/app/sports_state.rs`. It calls `FaceDatabase` methods in `src/faces.rs` (read and call only, no edits).
- **Data model:** as above.
- **Apple-only:** none.
- **Depends on:** S4, S7.

#### S10. Number crop service and cache (P0, S/M)
- **Build** `src/jersey_crops.rs`:
  - Source: a 1400 px EXIF-oriented thumbnail, from the existing preview loader.
  - Crop functions:
    - `crop`: pad 0.6.
    - `context_crop`: pad `max(2.2w, .11)` left and right, `max(2.8h, .14)` toward the face (above, in top-left terms, which means a smaller y), `max(1.4h, .07)` below. It returns the highlight rect in the crop.
    - `tile`: 180 px square, aspect-fill.
    - `face_context`: `x = cx − 1.6w`, `w = 3.2w`, `y = face.y − 0.8h` in top-left terms, `h = 4.2h`. SwiftUI's `minY − 2.4h` is bottom-left: it extends 2.4h below the face and 0.8h above.
  - A byte-bounded LRU with the limits in §1.1. Hand-written, since there is no `lru` dependency.
  - Results become GPUI `RenderImage`s through the existing thumbnail conversion path.
- **SwiftUI refs:** `Services/NumberCropService.swift:27-267`; test ST:609.
- **Rust:** new `src/jersey_crops.rs`.
- **Data model:** none.
- **Apple-only:**
  - CGImage and ImageIO thumbnailing are replaced by the existing decoder and the `image` crate.
  - NSCache is replaced by a custom LRU.
- **Depends on:** S4.

#### S11. Review-queue UI and keyboard; remove the legacy modal (P0, L)
- **Build:** `render_jersey_review_sidebar(&mut self, window, cx) -> AnyElement` in a new `src/app/ui_jersey_review.rs`.
  - Widths: default 340 (280–540), expanded 760 (560–1400). Persist the `review_queue_expanded` setting.
  - Header: "Review queue · nothing written until confirmed", filter badge, progress and count.
  - Empty states (§1.4), including the "Set Up Match…" button.
  - Active card: context crop with a highlight, team in kit colour, "‹Team› has no #N", the other numbers in the same photo, "?" for uncertain readings, and the reason text.
  - Group-plan preview text.
  - Number field: 0–99, and Return commits what the field shows.
  - "Last decision" bar with Undo.
  - Key handling (§1.4 table). Route it with one early line in `handle_key_down` (`src/app/input.rs:1009`), after the global shortcuts: `if self.sports.review_focused && self.handle_jersey_review_key(key, mods, cx) { return; }`.
  - ⌘Z goes to `undo_last_review_step` when `can_undo_review_step_with_keyboard()`.
  - Focus behaviour: a click focuses the queue; follow the top item after the match setup changes; focus the first item when the focused one disappears.
- **Mounting:** the sidebar is mounted by the face manager in the Sports lens with **one hook line in `src/app/ui_faces.rs`** (coordinate).
- **Delete the old modal:** `render_jersey_scan_modal` / `run_jersey_and_clothing_scan` (`src/app/drawers/media_tools.rs:2424-2757`), `show_jersey_scan_modal` and `jersey_scan_candidates` (`src/app/mod.rs:255-256, 988-989, 4364`).
- **SwiftUI refs:** EFMV:1038-1531, 1538-1546, 1750-1757, 1979, 2279-2465.
- **Rust:**
  - new `src/app/ui_jersey_review.rs`
  - `src/app/input.rs` (one hook)
  - `src/app/mod.rs` (state removal, modal mount)
  - `src/app/drawers/media_tools.rs` (deletion)
  - `src/app/types.rs` (a new `InputFieldId::JerseyNumberEntry`)
- **Data model:** none beyond S9.
- **Apple-only:** SwiftUI focus and `onKeyPress` are replaced by a GPUI `FocusHandle` plus the input.rs hook.
- **Depends on:** S9, S10. S13 for the empty-state button.

#### S12. TeamPickerField and MatchTeamFilter (P0, M)
- **Build:**
  - `MatchTeamFilter { are_compatible, options, search, sports_in }`: pure functions in `src/teams.rs`, with tests ported from ST:1382-1419.
    - Search folds case and diacritics with ø→o, æ→ae, å→a. A Unicode NFD strip is not available as a dependency, so write a small fold table and reuse it in S17.
  - A reusable GPUI picker component in a new `src/app/team_picker.rs`:
    - Bordered button with a 24×16 swatch, an 8 pt alternate strip, the sport icon, the name and a chevron.
    - A 340 pt popover with search ("Search by name or sport"), ↑/↓/Return, 30 pt rows with count and checkmark, height `min(340, n·31+12)`, the empty-state texts, and "Clear Selection".
- **SwiftUI refs:** `Views/Teams/TeamPickerField.swift`; MSV:104-145, 246-278.
- **Rust:** `src/teams.rs`; new `src/app/team_picker.rs`; `src/app/types.rs` (an `InputFieldId::TeamPickerSearch(slot)` variant).
- **Data model:** none.
- **Apple-only:**
  - The popover becomes a GPUI `deferred` / `anchored` overlay.
  - SF Symbols map to icons.
- **Depends on:** S2.

#### S13. Match Setup sheet (P0, L)
- **Build** a modal `src/app/ui_match_setup.rs` with everything in §1.10:
  - Type segmented control.
  - Ambiguous-numbers card first.
  - Header with the sport filter, "Swap Shirt Colours" and "Manage All Teams…" (opens the Teams drawer or S14 editor).
  - Side-by-side cards:
    - kit strip
    - primary-colour edit held as a pending `kit_edits` and saved on Save
    - KitColorCheck note with a photo swatch, and "Use Colour from Photos"
    - picker and "New…"
    - sport-narrowing hint
    - roster preview with `@tag`s and staff
  - Inline creator, with the defaults and texts listed in §1.10.
  - Save & Resolve: enable rules, disabled hints, flow. The sheet stays open while ambiguous numbers remain. Return = Save.
  - The library-empty callout, and the auto-open creator.
  - Behaviour when the nested library closes.
  - Sheet size formulas.
- **Entry points:**
  - The Sports-lens toolbar button, "Match Setup…" or "Home vs Away" (hook in `ui_faces.rs`, coordinate).
  - The queue's empty state (S11).
  - The Teams drawer: replace the cycling card at `src/app/drawers/teams.rs:310-557` with a summary and an "Open Match Setup…" button. Remove the `apply_active_teams` usage.
- **SwiftUI refs:** MSV (all), `Services/KitColorCheck.swift`, `Services/TeamColorClusterer.swift:104-124`, FRVM:4071-4135, EFMV:892-957.
- **Rust:**
  - new `src/app/ui_match_setup.rs`
  - `src/app/mod.rs` (mount and open flag)
  - `src/app/drawers/teams.rs:310-557`
  - `src/app/types.rs` (new `InputFieldId`s: inline team name, key, roster, staff)
  - `src/app/input.rs` (text routing for the new fields, following the existing Team* fields at `:2299-2303`)
- **Data model:** `MatchSetupUiState { mode, home, away, sport_filter, kit_edits: HashMap<TeamId,(orig,new)>, swapped_matchup: Option<Matchup>, creator: Option<InlineTeamDraft>, error }`.
- **Apple-only:**
  - **There is no colour picker in Rust today.** Build a small one: a hex field, preset swatches, and an HSV square or hue slider. Reuse it in S14.
  - The text file import uses GPUI `prompt_for_paths`, which is already used in `src/settings_window`.
- **Depends on:** S2, S3, S7, S12.

#### S14. Teams library editor parity (P1, L)
- **Build:** turn the Teams drawer into a list plus an editable editor.
  - **List:** search, sport menu, group by sport (persisted), rows with a kit circle, `@key` and "Sport · N players".
  - **Editor**, autosaved with a 500 ms debounce:
    - name, sport, tagging key with a preview, home, alternate and goalkeeper kits behind toggles
    - roster rows with number, name, `@code`, face tile and remove
    - "Add player" (max + 1)
    - Import from file or paste (merge by number)
    - Export PDF or txt
    - "Coaches & Staff" rows ("Head coach" first)
    - the blank-row fix
    - saving drops blank names and sorts
  - **JSON import sheet** with the conflict strategy and "Exists" capsules. **Export sheet** with team selection.
  - The PDF gains the staff line and uses a save dialog.
  - Keep the Rust-only "Apply Org" and keyword features: they are harmless extras.
- **SwiftUI refs:** TLV:12-1625; `Views/Teams/RosterPDFExporter.swift`.
- **Rust:**
  - `src/app/drawers/teams.rs` (rewrite; the drawer may become a wider sheet)
  - `src/app/faces_teams.rs:801-897` (form handlers)
  - `src/teams.rs:1058-1230` (PDF)
  - `src/app/types.rs` (`InputFieldId`s)
  - `src/app/input.rs`
- **Data model:** from S2.
- **Apple-only:**
  - The SwiftUI Form and ColorPicker are replaced by GPUI rows and the S13 colour picker.
  - NSSavePanel is replaced by `prompt_for_new_path`.
- **Depends on:** S2, S12 (sport icons), S13 (colour picker).

#### S15. Sports features in the face grid (P1, L; coordinate with the face analyst)
- **Build pure functions** in `src/jersey_review.rs`:
  - `group_number(cluster)`: manual, then majority over the face numbers, then roster via `known_person_id`, then roster via name
  - `roster_matches(number)`
  - `name_cluster_from_roster_player`
  - `set_manual_number`
  - `confirmed_numbers_by_cluster` (S9)
  - `full_screen_navigation_items(cluster)`: faces, then confirmed numbers, once per photo
- **Build UI pieces as separate render functions** in a new `src/app/ui_sports_faces.rs`, which the face grid calls:
  - **Number badge.** One-click assign when there is exactly one match and the group is unnamed; Option-click opens the menu. Menu: "Assign #N Name (Team)", "Name from Team Sheet…", "Change Number…", "Clear Manual Number".
  - **Number tile**, 180 px. Menu: Preview Photo, Correct Number…, Move to ‹group›, Remove #N.
  - **Name from Team Sheet modal**: two columns, 640×620 (or 420 wide with one column), filter field prefilled with the number, ↑↓ and Return.
  - **Yellow review-target outline** and dashed placeholder cards for the group plan.
  - **Number-box outlines** in full screen.
- **SwiftUI refs:** FRVM:3878-3960, 4584-4627, 6156-6184; `Views/Faces/FaceGroupCardView.swift:1338-1406, 1533-1660`; EFMV:959-1037, 1343-1371, 2022-2146.
- **Rust:** new `src/app/ui_sports_faces.rs` and `src/jersey_review.rs`. **Call-site hooks in `src/app/ui_faces.rs` are added by, or with, the face-UI owner.**
- **Data model:** `cluster_manual_numbers` (S4). It needs `FaceCluster.known_person_id` and an exclusion flag *if* the face work adds them; otherwise skip those branches.
- **Apple-only:** none.
- **Depends on:** S9, S10, S3. Coordinate on the face-grid layout.

#### S16. Outputs from confirmed names (P1, M)
- **Build:**
  1. **Apply (write names).** Add the names of confirmed claims only while the Sports lens is active. Deduplicate per photo against face names, and skip claims whose face is excluded.
  2. **`{number}` / `(number)` variable.** The sorted, comma-joined union of the photo's confirmed claim numbers, plus each group's manual number, roster number via Known Person, or unique name match (§1.6).
     - Add a `jersey_numbers: Option<String>` (or a provider callback) to the template evaluation context. The custom variable stays as a fallback.
     - Test: ST:477-519.
  3. **Left-to-right with numbers.** `jersey::people_left_to_right(face_db, jersey, photo, orientation)` (§1.15), with tests ported from CaptionWorkspaceSpeedToolsTests:1647-1717. Drop number-placed people when a redaction mask exists.
  4. **Name-list style.**
     - Replace the hard-coded `"From left: A, B, and C"` with `format_name_list(names, style, include_prefix)`, which gives "A, B og C" with **no Oxford comma**.
     - Add settings: phrase, conjunction and caption language (bokmål, nynorsk or English, defaulting from the system locale).
     - Add a "Left-to-Right Names" section with an Example row.
     - Update the `{personsLeftToRight}` example at `src/templates.rs:95` and the test at `:2876`.
  5. **`@lr`, `@all` and `f<i>`** in inline mentions (§1.15 table). These need code support from S17.
- **SwiftUI refs:** FRVM:4857-4880; `Models/Team.swift:57-104`; `Utilities/VariableSpanResolver.swift:223-235`; `Models/CaptionWorkspaceSpeedTools.swift:24-181`; `Services/InlineMentionService.swift:355-827`; `Views/Settings/SettingsView.swift:2163-2178`.
- **Rust:**
  - `apply_named_faces_to_metadata` `src/app/faces_teams.rs:494-538`
  - `src/variable_provenance.rs:1448-1455`
  - `src/templates.rs:92-95, 856-878, 2513` (`WorkspaceSettings` fields)
  - `src/inline_mentions.rs:47-63, 476+`
  - candidate building `src/app/mod.rs:2600-2680`
  - settings UI in `src/settings_window/templates.rs` or `general_meta.rs`
- **Data model:** `WorkspaceSettings { caption_language, caption_name_list_phrase, caption_name_list_conjunction }`.
- **Apple-only:** Locale detection uses `sys-locale`, or the `LANG` variable as a fallback; macOS uses `NSLocale.preferredLanguages` through FFI. The settings themselves are plain fields.
- **Depends on:** S4, S9. S17 for the codes.
- **Note:** `src/inline_mentions.rs` was recently edited by the mentions port (PR #28). Coordinate if another agent owns mentions.

#### S17. Tagging codes and numbered priority slots (P1, M)
- **Build:**
  - `folder_prioritized_slots(mission_people, match_setup) -> Vec<PrioritizedSlot{number, person, badge, codes, roster_tag, is_staff}>`: Mission, then Roster, then Staff; codes `[slot#] + roster codes`; `slot_badge "N · tag"`; `matches_query` with the fold table.
  - Extend `InlineMentionCandidate` with `codes: Vec<String>`, `badge: Option<String>`, `code_triggered_only: bool`, `listed_without_query: bool` and `metadata_person_names: Option<Vec<String>>`, plus the ranking rules (§1.15).
  - Person Shown typeahead ranking: exact code, code prefix, name prefix, …, limit 12.
  - Metadata-panel priority chip strip: 12 chips, 24 while an `@` query is active.
  - Expose `slots` so the face analyst's grid strip can bind digits 1–9.
  - Tests: InlineMentionServiceTests:454-476 and 601-667; ST:1348-1380.
- **SwiftUI refs:** `Models/PlannedMission.swift:337-499`; `Services/ApprovedListService.swift:532-631`; `Views/Metadata/MetadataPanel.swift:469-650`; EFMV:483-560.
- **Rust:**
  - `merge_mission_and_roster_people` `src/planning.rs:494-544` (replace)
  - `prioritized_folder_people` `src/app/browser.rs:514-531`
  - `src/inline_mentions.rs`
  - `src/app/mod.rs:2600-2680`
  - the Quick Name chip bar in `src/app/ui_faces.rs:747-850` (coordinate)
- **Data model:** as above.
- **Apple-only:** none.
- **Depends on:** S2, S3.

#### S18. Planning: mission match configuration and seeding (P1, M)
- **Build:**
  - Replace `PlannedMission.match_team_ids` with `match_configuration: Option<MissionMatchConfiguration{mode, home_team_id, away_team_id, home_snapshot, away_snapshot}>`. Serde migration: first id → home, second → away, mode team.
  - Editor card: a mode picker (None, Two-Team Match, Event Startlist) with S12 pickers, the notes listed in §1.14, and a fallback to the snapshot for deleted teams.
  - Seeding (write the folder match setup, S3):
    - when a folder is linked: overwrite
    - on ingest: only if absent
    - on every mission edit: debounced 250 ms, written to all linked folders, overwriting
  - **Stop** appending to the global `active_team_ids`.
- **SwiftUI refs:** `Models/PlannedMission.swift:210-267, 549-551`; `Views/Planning/MissionEditorPanelView.swift:704-781, 1000-1062`; `ViewModels/ImportViewModel.swift:2745-2753, 2947-2950`; `Services/MissionPlanStore.swift:479, 653-697`.
- **Rust:**
  - `src/planning.rs:725`
  - `src/app/ui_planning.rs:2886-2968`
  - `src/app/browser.rs:480-497`
  - `src/app/scopes_workspace.rs:1014-1022`
  - `src/app/batch_ops.rs:2443-2450`
  - MCP mission tools `src/mcp.rs:776-824` (accept `matchConfiguration {mode, homeTeamID?, awayTeamID?}`)
- **Data model:** as above.
- **Apple-only:** none.
- **Depends on:** S2, S3, S12.

#### S19. MCP team tools parity (P1, M)
- **Build:**
  - Exactly four tools with SwiftUI's schemas and behaviour (§1.16): `list_teams {sport?, query?}`, `get_team {teamID}`, `create_team` (idempotent, no overwrite), and `update_team` (revision check; incremental players and staff; face links preserved; change counters).
  - Exact failure codes and messages.
  - Strict argument validation (`additionalProperties:false`).
  - A Settings toggle "Allow team creation and updates", unset meaning denied, re-checked just before each write.
  - The revision is `"sha256:" + hex(file bytes)` of the per-team file (S2).
  - Rename the capability strings to `team-library-inspection`, `local-team-creation` and `local-team-update`.
  - **Do not** add `delete_team`.
  - The MCP binary `src/bin/photo_agent_mcp.rs` must use the `src/teams.rs` storage functions.
- **SwiftUI refs:** `Services/Automation/MCPTeamLibrary.swift:13-1036`; `MCPServerCore.swift:195-196, 3044-3069, 3581-3629, 3856-3913`; `Views/Settings/AutomationSettingsView.swift:37-45, 156-163`; tests MCPServerCoreTests:501-1046.
- **Rust:** `src/mcp.rs:707-737, 1116, 1266-1371`; the MCP settings location in Rust; `src/teams.rs`.
- **Data model:** none beyond S2.
- **Apple-only:**
  - `linkat` / `renameat` become `std::fs::hard_link` plus remove for create-without-overwrite (or `OpenOptions::create_new`), and `rename` for update.
  - The iCloud review queue is not needed.
- **Depends on:** S2.

#### S20. Cross-platform OCR fallback, PaddleOCR via ort (P1 on macOS, P0 on Linux and Windows; L)
- **Build:** everything in §3.0.B:
  - Pinned artifacts.
  - `download_and_verify_artifacts`, extracted in `src/ai_masking.rs`.
  - DB postprocessing, recognition, CTC, calibration, the tile plan.
  - Settings download and remove buttons, and the engine preference.
  - A parity test harness that compares Vision and Paddle on fixtures, on macOS.
- **SwiftUI refs:** n/a; this replaces Vision.
- **Rust:**
  - new `src/jersey_ocr/paddle.rs`
  - `src/ai_masking.rs:309-329, 404-540`
  - `src/settings_window/transcription.rs:700-733`
  - `src/face_models.rs:832` (`build_ort_session`, used read-only)
- **Data model:** `OcrEnginePreference` in settings.
- **Apple-only:** this item *is* the replacement for Vision.
- **Depends on:** S5 (the trait), S6.

#### S21. Face-data reset semantics (P1, S; coordinate)
- **Build:**
  - `jersey::delete_folder_jersey_data(folder)`.
  - Whoever implements "Delete Face Data" calls it, and must keep `.photo_metadata/match_setup.json`. This is automatic, since it sits outside `.face_data`.
  - Number correction must work with no match setup (covered in S9).
- **SwiftUI refs:** `Services/FaceDataWriteCapability.swift:257`; `Services/FaceDataStorageService.swift:125-140`; EFMV:386; ST:1109-1130.
- **Rust:** `src/jersey.rs`, plus the reset implementation, which belongs to the face work.
- **Data model:** none.
- **Apple-only:** none.
- **Depends on:** S4.

#### S22. Person Names links and "Add to Person Names…" (P1, L)
- **Build:**
  - `src/person_names_links.rs`:
    - a link resolver (key: trimmed, NFC, lowercased, accents kept; name before synonym; team-category tiebreak)
    - the proposed-path algorithm
    - the vocabulary in 7 languages, copied from `Services/PersonNamesCategoryVocabulary.swift:91-146`
    - the apply step: create containers, move keeping the subtree, staff get `@title`, never delete
    - per-sport path memory
  - A sheet UI in `src/app/ui_person_names_team_import.rs`.
  - Badges and the "· M not in Person Names" header in the S14 editor.
  - A save that checks the baseline and handles conflicts.
- **SwiftUI refs:** `Services/PersonNamesLinks.swift:33-53`; `Services/PersonNamesLinkResolver.swift:112-193`; `Models/PersonNamesTeamImport.swift:44-283`; `Views/Teams/PersonNamesTeamImportSheet.swift`; TLV:595-618, 804-853.
- **Rust:** new files; `src/structured_import.rs:1210-1234` (load and save, used read-only); badges in `src/app/drawers/teams.rs`.
- **Data model:** a settings map `person_names_sport_paths: HashMap<TeamSport, Vec<String>>` and `person_names_category_language`.
- **Apple-only:** NFC needs normalisation. Either add the `unicode-normalization` crate (small, pure Rust) or accept NFC input as is.
- **Depends on:** S2, S14.

#### S23. Known People link per player (P2, M)
- **Build:**
  - The face tile in the roster row: a popover with Known People search, up to 3 suggestions by name similarity (minimum 2 characters), and "Unlink Face". Picking fills an empty name.
  - When a group named after a roster player is confirmed or linked, store `known_person_id` on the library player and the snapshot (`rosterLinkTarget`, `linkPlayerToKnownPeople`). **Done**: "Remember Player for Future Matches" (`src/app/jersey_workspace/remember_player.rs`).
  - `resolved_display_name` prefers the Known Person's name.
  - The PDF uses face thumbnails from Known People; this already exists.
- **SwiftUI refs:** FRVM:4292-4299, 4672-4770; TLV:743-758, 1215-1354.
- **Rust:** `src/app/drawers/teams.rs` (or the S14 editor); `src/teams.rs`; the `src/faces.rs` `KnownPeopleDatabase`, read-only.
- **Data model:** `TeamMember.known_person_id` (S2).
- **Apple-only:** none.
- **Depends on:** S2, S14.

#### S24. Clean-feed preview of the focused review photo (P2, S)
- **Build:** send the focused review photo through the existing clean feed when the queue has focus.
- **SwiftUI refs:** EFMV:1155-1162.
- **Rust:** `src/app/clean_feed.rs`; `src/app/ui_jersey_review.rs`.
- **Depends on:** S11.

#### S25. Merge groups by numbers (P2, S, optional)
- **Build:** `jersey_merge_plan`: numbered faces agree on one number; named target first; never across different names; average RGB within 0.25. Exposed as a manual action only. Hidden in SwiftUI's current UI, so it can be skipped.
- **SwiftUI refs:** FRVM:771-853.
- **Rust:** `src/jersey_review.rs`.
- **Depends on:** S4.

#### Out of scope or not applicable
- iCloud team sync and conflict versions.
- The MCP iCloud review queue and `TeamImportReviewView`. Rust has no iCloud, so writes go straight to local storage when the toggle allows them.
- Exact SF Symbols.
- `sports.colorDistanceThreshold`, which SwiftUI declares but never uses.
- The Rust-only clothing re-ID (`ClothingSignature`). It can be kept but must not create claims.

## 4. Suggested implementation order and file-touch map

**Conflict rule.** The parallel face-management work owns `src/app/ui_faces.rs` and `src/faces.rs`.
- Sports work adds **new files**.
- In `ui_faces.rs`, sports work makes only **single-line call-site hooks**, batched into one late phase (Phase F) after agreeing placement with the face-UI owner.
- Sports work never edits `src/faces.rs`. It only calls existing `FaceDatabase` methods: `rename_cluster`, `move_detections_to_cluster`, `split_detection(s)_to_new_cluster`, `merge_clusters`, `rename_photo_references`.
- Sports-specific per-cluster data (manual numbers) lives in the jersey sidecar.
- If the face work adds `FaceCluster.known_person_id` or an exclusion flag, sports reads them in S15 and S16.

**Shared hot files.** These need small, append-only edits; rebase often:
- `src/app/mod.rs`: one `sports: SportsState` field, modal mounts, and removal of the legacy jersey fields.
- `src/app/types.rs`: new `InputFieldId` variants.
- `src/app/input.rs`: one key hook and text routing.
- `src/main.rs`: module declarations.

### Phases

| Phase | Items | Files touched (N = new) | Conflict risk with face work |
|---|---|---|---|
| **A. Foundations, pure logic** | S1, S2, S3, S4, S5 | `src/mcp.rs`; `src/teams.rs`; N `src/jersey.rs`; N `src/jersey_ocr/{mod.rs,apple_vision.rs}`; N `src/app/sports_state.rs`; `src/app/mod.rs` (one field); `src/app/browser.rs:50-170` (load match setup and sidecar); `src/app/batch_ops.rs:1415` (one rename hook); `src/main.rs` | Very low. `browser.rs` and `batch_ops.rs` get one or two lines each. |
| **B. Engine** | S6, S7, S10 | `src/jersey.rs` / N `src/jersey_detect.rs`; N `src/jersey_resolve.rs`; N `src/jersey_crops.rs` | None. Pure Rust with unit tests. |
| **C. Match Setup and pickers** | S12, S13 | `src/teams.rs`; N `src/app/team_picker.rs`; N `src/app/ui_match_setup.rs`; `src/app/drawers/teams.rs:310-557`; `src/app/types.rs`; `src/app/input.rs`; `src/app/mod.rs` (mount) | Low. |
| **D. Scan pass and review model** | S8 (minus UI hooks), S9 | N `src/app/jersey_scan.rs`; N `src/app/ui_sports_dialogs.rs`; N `src/jersey_review.rs`; `src/app/faces_teams.rs` (optional completion callback only) | Low. `faces_teams.rs` is scan plumbing; agree on the callback signature. |
| **E. Review queue UI** | S11, S24 | N `src/app/ui_jersey_review.rs`; `src/app/input.rs` (one hook); `src/app/mod.rs`; `src/app/drawers/media_tools.rs:2424-2757` (delete the legacy modal); `src/ai_masking.rs:2973-3255` (delete heuristics); `src/app/clean_feed.rs` | Low. |
| **F. Face-manager integration** (after the face-UI work merges, or jointly) | S8 hooks, S11 mount, S13 toolbar button, S15, S21 | N `src/app/ui_sports_faces.rs`; **`src/app/ui_faces.rs`: hook lines only** (jersey toggle next to the scan button, "Scan Jerseys Only" menu item, Sports-lens sidebar mount, toolbar "Match Setup…/Home vs Away", number badge and tile calls in the group card, review-target outline, removal of the "Jerseys & Clothing" button at `:1578-1594`); reset call | **The only phase that touches `ui_faces.rs`.** Schedule it as one PR. |
| **G. Outputs and tagging** | S16, S17 | `src/app/faces_teams.rs:494-538`; `src/variable_provenance.rs`; `src/templates.rs`; `src/inline_mentions.rs`; `src/app/mod.rs:2600-2680`; `src/planning.rs:494-544`; `src/app/browser.rs:514-531`; `src/settings_window/{templates.rs or general_meta.rs}` | Medium with whoever owns mentions and templates. Not with the face work, except the chip strip in `ui_faces.rs:747-850` (defer to F). |
| **H. Library, planning, MCP** | S14, S18, S19, S22, S23 | `src/app/drawers/teams.rs`; `src/app/faces_teams.rs:801-897`; `src/teams.rs`; `src/planning.rs:725`; `src/app/ui_planning.rs:2886-2968`; `src/app/scopes_workspace.rs:1014-1022`; `src/app/batch_ops.rs:2443-2450`; `src/mcp.rs`; N `src/person_names_links.rs`; N `src/app/ui_person_names_team_import.rs` | Low. |
| **I. Cross-platform OCR** | S20, S25 | N `src/jersey_ocr/paddle.rs`; `src/ai_masking.rs:309-329, 404-540`; `src/settings_window/transcription.rs:700-733` | None. Can run in parallel with any phase after A. |

### Parallelism

- **After Phase A,** three streams can proceed independently:
  - B then D then E: the engine, scan and queue.
  - C: Match Setup.
  - I: Paddle.
- **H** can start any time after S2.
- **G** needs S4, S9 and S17's candidate changes.
- **F** must wait for the face-UI work.

**Minimum shippable macOS slice:** S1–S13, plus the F hooks for the toggle, sidebar mount and toolbar button. With these, a user can scan jerseys with Vision, set up the match, review numbers, and confirm them into face groups.
