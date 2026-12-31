# Gap analysis: face management, face review and Known People (SwiftUI 8fce56c6 vs Rust port)

Reference (source of truth): the SwiftUI repo (`Aagedal-Photo-Agent`), branch main @ `8fce56c6`.
SwiftUI paths below are relative to `Aagedal Photo Agent/` inside that repo.
Rust paths are relative to the repository root.

Out of scope here (covered by the sports/teams analyst): the jersey OCR engine, Match Setup sheet, Teams data and roster resolution. This report covers the review-sidebar *shell* those features share, and the jersey queue's UI and interaction. It flags every point where the two areas touch.

---

## 0. TL;DR

The Rust face workspace is an older design: an avatar-only overview grid plus a master/detail cluster view. It has a single-centroid Known People library. **It has none of** the following:
- the review queue (face or jersey)
- match doubt ("?" markers)
- the Known People group matcher, auto-name flag and suggestions
- negative examples
- the gallery curator
- the same-photo rule and rejected-group memory
- `notSamePerson`
- the keyboard-first priority naming flow, hover surroundings, reveal/yellow target marking
- delete confirmation and undo
- browser filter scoping and the clean feed review preview

Rust's Known People matching also *merges* clusters. It goes through `rename_cluster`, which auto-merges same-named clusters, and through the scan-time "join an existing same-named cluster" path. SwiftUI explicitly forbids that now.

Foundations come first:
1. data model fields (F1)
2. the clustering rules (F2)
3. the Known People multi-sample gallery (F4)
4. a tile-based group-card grid with keyboard focus (F9), which nearly every UX item hangs off

---

## 1. SwiftUI behaviour spec (8fce56c6)

### 1.1 Constants (`Models/FaceRecognitionDefaults.swift`)

All distances are cosine distances on L2-normalised 512-d embeddings: `d = 1 - dot(a,b)`, range 0...2, lower is closer.

| Constant | Value | Line | Use |
|---|---|---|---|
| `clusteringThreshold` | **0.65** (was 0.70; PR #177, 58def45a) | 47 | auto-grouping, doubt "closerTo"/"couldBe" acceptance |
| `uncertainMatchDistance` | 0.60 | 52 | doubt `weakResemblance` if own-group avg distance >= this; curator outlier cut |
| `qualityGateThreshold` | 0.50 | 55 | high-quality pass of clustering |
| `minFaceQuality` / `minFaceQualityMax` | 0.15 / 0.5 | 62/64 | sharpness slider range (visibility filter) |
| `knownPeopleMatchThreshold` | 0.68 | 69 | KP policy threshold (confident match, "agreeing" faces) |
| `knownPeopleMinConfidence` | 0.32 (user-overridable, key `knownPeopleMinConfidence`) | 72 | KP confident: `1-distance >= 0.32` |
| `knownPeopleMinConfidenceGap` | 0.04 | 75 | KP best vs runner-up confidence gap |
| `knownPeopleSuggestionThreshold` | 0.74 | 80 | KP: below this the person is at least a suggestion |
| `knownPeopleAlternativeMargin` | 0.06 | 84 | KP runner-ups within this of best become alternatives |
| `knownPeopleMaxNewExamplesPerAdd` | 12 | 89 | curator cap per "Add to Known People" |
| `knownPeopleGalleryOutlierDistance` | 0.62 | 93 | gallery outlier flag |
| `knownPeopleMaxNegativeExamples` | 40 | 96 | negatives cap per person (newest kept) |
| `knownPeopleNegativeExamplesPerGroupRejection` | 3 | 101 | best N faces stored when rejecting a whole group |
| `ambiguousAssignmentMargin` | 0.03 | 108 | near-tie rule in incremental assignment |
| `embeddingVersion` | 3 | 13 | |
| merge-suggestion margin | `threshold * 0.15` | `Services/FaceDetectionService.swift:761,785` | "possible merge" band above threshold |
| refinement threshold | `threshold * 1.15` for user-named groups, `threshold` for KP-auto-named | `FaceDetectionService.swift:840` | |
| KP matcher | `maxSampledFaces 7`, `galleryNeighbors 3`, `maxAlternatives 2` | `Services/KnownPeopleGroupMatcher.swift` | |
| Face review undo depth | 50 | `ViewModels/FaceRecognitionViewModel.swift:6922` | |
| Sports review undo depth | 100 | VM ~523-560 | |

### 1.2 Data model and persistence

**Per-folder face data** is `FolderFaceData`, stored in the folder's face data. Fields: `folderURL, faces, groups, lastScanDate, scanComplete, scannedFiles, embeddingVersion, numberDetections, activeLens, lensStates`.

`DetectedFace` (`Models/FaceData.swift:126-253`) has these new fields:
- `confirmedGroupID: UUID?` (142). The user vouched for the face in that group. It suppresses doubt while `confirmedGroupID == groupID`.
- `rejectedGroupIDs: [UUID]?` (145). Groups the face was taken out of. Stored as nil when empty, so the JSON key is absent.
- `hasRejected(_:)` (233), `noteRejected(_:)` (238, append if missing), `clearRejection(of:)` (246, nil when empty).
- `photoKey` (253) = standardized file path. Used for the "once per photo" rule and the review scope.

`FaceGroup` (256-336):
- existing fields: `id, name, representativeFaceID, faceIDs, userCreated: Bool?` (262), `manualNumber, knownPersonID, excludedFromPersonShown, appliedPersonShownNames, declinedPersonShownName`
- new: `autoNamedFromKnownPeople: Bool?` (285). True when Known People named the group by itself and it is not confirmed yet. Cleared to nil on confirm or rename.
- new: `rejectedKnownPersonIDs: [UUID]?` (287). People the user said this group is not.
- new: `notSamePersonAsGroupIDs: [UUID]?` (289). Written on both groups.
- `isMarkedDistinct(from:)` (295) checks both sides.

"Unmatched Faces" is a synthetic group with id `00000000-0000-0000-0000-000000000001` (`FaceRecognitionViewModel.unmatchedGroupID`). Its members are every singleton group that is unnamed and has `userCreated != true`. `moveToUnmatched` of a face from a multi-face group creates such a singleton. `createNewGroup` sets `userCreated: true`, so the face shows as its own card (VM 5707-5760).

`KnownPersonSuggestion` (`FaceData.swift:438-468`), in memory only:
- `id = "<groupID>-<personID>"`
- `groupID, personID, personName, confidence (=1-distance), sampledFaceCount, matchedFaceCount`
- `targetGroupID?`: the group in this folder that already carries the person, which a Yes merges into
- `alternatives: [Alternative{personID, personName, confidence, targetGroupID?}]`
- `suggestion(for: alternative)` builds the same question about a runner-up, with `matchedFaceCount 0`

`MergeSuggestion{group1ID, group2ID, similarity}`, in memory.

**Known People** (`Models/KnownPerson.swift`):
- `KnownPerson.embeddings: [PersonEmbedding]` (44). This is a **multi-sample gallery**. Each sample has `id, featurePrintData, sourceDescription, addedAt, recognitionMode, provenance` (123-140), plus a thumbnail, with `representativeThumbnailID`.
- `negativeExamples: [KnownPersonNegativeExample]?` (55). Nil when empty, so the key is absent.
- `KnownPersonNegativeExample` (173-200): `id, featurePrintData, thumbnailData (~80 px JPEG, inline), sourceDescription (file name), addedAt, provenance`.
- `merged(lists, excludingGalleryData:, limit: 40)` (203-221):
  - union of lists; the first occurrence by id wins
  - drops duplicates by embedding bytes
  - drops entries whose bytes are also in the gallery
  - keeps the newest `limit`, sorted by `(addedAt, id)` descending
- `personNamesLink` (PR #173) is adjacent and not in scope.

`Services/KnownPeopleService.swift`:
- `MatchPolicy{threshold, minConfidence, minConfidenceGap}`; `currentAutoMatchPolicy()` (3174-3188)
- `groupMatchesAsync` (3391): runs the matcher off-main with provenance-matched `comparableVectors` (3413). For `comparableNegativeVectors` (3428), a negative without provenance is never trusted.
- `recordNegativeExamples(_:forPersonID:)` (3442): merges, excluding gallery bytes.
- `removeNegativeExamples(_:fromPersonID:)` (3455).
- Adding gallery embeddings removes negatives with matching bytes.
- `mergePeople` unions the negatives.

**UI state** is held in `@AppStorage`:
- `faceReviewSidebarWidth` = 340
- `reviewQueueExpandedWidth` = 760 (shared with the jersey queue)
- `reviewQueueExpandedKey` (shared)
- `faceReviewSidebarCollapsed`
- `sportsReviewSidebarWidth` = 340

### 1.3 Clustering rules (PR #177 / #178)

`Utilities/HierarchicalClusterer.swift:1-80`, `Services/FaceDetectionService.swift:499-860`.

1. **Same photo never shares a cluster.** `HierarchicalClusterer.cluster(..., conflictKey: \.photoKey)`. Each cluster has a key set. A conflicting pair never gets a distance, and merged clusters union their key sets (HC 6-80; call at FDS 502).
2. **Quality-gated two-pass clustering** (`clusterFacesQualityGated`, FDS 526-640):
   - Faces with quality >= 0.50 are clustered by average linkage.
   - Low-quality faces are then assigned to the nearest group. A group is skipped if it already contains the photo (`groupPhotos`) or if the face `hasRejected` it (FDS 579).
3. **Incremental assignment** of newly scanned faces (`clusterFacesWithAlgorithm`, FDS 644-733):
   - Use the average cosine distance to members (not distance to a normalised centroid). Keep the best and runner-up below `clusteringThreshold`.
   - Skip groups that already contain the photo, or that the face rejected (693).
   - **Ambiguous tie:** if `runnerUp - best < 0.03` and the two groups `areKnownDistinct`, the face is left out of both and goes to the agglomerative pass / Unmatched (706-712). Known-distinct means marked not-same, or different non-empty normalised names (lowercased, trimmed).
4. `mergeIsRuledOut(a,b)` (750-757) is true when either holds:
   - the groups are marked distinct
   - any face in one group has rejected the other group
5. `computeMergeSuggestions` (761-800):
   - skips knownDistinct or ruled-out pairs
   - suggests pairs with distance in `(threshold, threshold*1.15]`, using the margin of 15%
6. `computeRefinementSuggestions` (805-860):
   - unnamed groups against named ones; skips ruled-out pairs
   - threshold is `threshold*1.15` for user-named groups and `threshold` for auto-named ones
7. Edit semantics feeding these rules (VM 5592-5760):
   - `moveToUnmatched`: for a multi-face group, `noteRejected(old)` and a new singleton. For an existing singleton, only `userCreated = nil`.
   - `moveFace(s)`: `noteRejected(old)` only if the old group had more than one face; target gets `confirmedGroupID = target` and `clearRejection(target)`.
   - `createNewGroup` returns the new id and sets `userCreated: true`. It is inserted after the last source group.
8. `mergeGroups` (VM 5433) carries `rejectedKnownPersonIDs` into the target, except the target's own knownPersonID. It also carries `notSamePersonAsGroupIDs`, except the target's id.
9. `commitFaceEdit(_, isUserEdit:)` (VM 5200): automatic scan edits do not bump `userEditRevision`. Revisions guard async KP matching and undo.
10. Known People **never merges** groups: neither at scan time, nor in matching, nor when applying auto-names (see 1.5).

### 1.4 Face match doubt ("?" markers)

`Services/FaceMatchDoubtEvaluator.swift` (138 lines), called by VM `updateMatchDoubts()` (1324-1348):
- only when `activeLens` is `.face` or `.sports`
- off-main, with a **250 ms debounce**
- applied only if `faceDataRevision` is unchanged

`FaceMatchDoubt` cases and their `explanation` text (used as tooltips):
- `.weakResemblance` → "Uncertain match: this face only loosely resembles the others in the group."
- `.closerTo(name, groupID)` → "Uncertain match: this face looks more like \(name)."
- `.couldBe([Candidate{name, groupID}])` → "Unmatched face that looks like A." or "...looks like A or B."

Algorithm:
1. **Entries.**
   - For each group, collect members with vectors of a consistent dimension, plus `sum` and `photos`.
   - `nameKey` = lowercased, trimmed name.
   - A group with exactly 1 face, unnamed, and `userCreated != true` is a "single".
   - Groups with 1 member are entries only if named; a named single face is still a candidate target.
2. **Members of multi-face groups.** Skip members whose `confirmedGroupID == group.id`.
   - `own = 1 - (dot(v,sum) - dot(v,v)) / (n-1)` (the average over the other members).
   - If the group is named, look at other named entries with a different nameKey where `mayJoin` holds. `mayJoin` means the face has not rejected that group and the face's photo is not already in it.
   - For those entries, `dist = 1 - dot(v, other.sum)/other.n`. Keep the smallest with `dist < own`.
   - If that closest exists and is `< clusteringThreshold (0.65)`, the doubt is `.closerTo`.
   - Else if `own >= 0.60`, the doubt is `.weakResemblance`.
3. **Singles** (not confirmed).
   - Score every `mayJoin` named entry with `dist < 0.65`, ascending.
   - Dedupe by nameKey and keep at most 2. The result is `.couldBe(candidates)`.

`confirmMatches(faceIDs)` (VM 1350) sets `confirmedGroupID = current groupID`.

### 1.5 Known People group matcher (labels only, never merges)

`Services/KnownPeopleGroupMatcher.swift` (239 lines). Header comment: "Known People only **labels** groups. It never merges groups."

`bestMatches(groups, people, policy, suggestionThreshold 0.74, alternativeMargin 0.06)`:
- People with no comparable vectors are dropped.
- Per group: sample at most 7 of its best faces.
- Per person, skipping the group's `rejectedPersonIDs`:
  - per face: `neighborDistance` = mean distance to the 3 nearest gallery vectors of the same dimension
  - a face is **vetoed** if `nearest(negatives) <= nearest(gallery)`
  - drop the person if `vetoed*2 > count`
  - `distance = median(perFace)`; require `distance < 0.74`
  - `agreeing` = faces with perFace `< policy.threshold (0.68)`
- Sort by `(distance, name)`.
- `confident` requires all of:
  - `best.distance < 0.68`
  - `1-distance >= minConfidence (0.32)`
  - `agreeing*2 > sampled`
  - confidence gap to the runner-up `>= 0.04`
  - `vetoed == 0`
- Alternatives: runner-ups with `distance - best.distance <= 0.06`, at most 2.
- `Match{groupID, personID, personName, distance, sampledFaceCount, agreeingFaceCount, vetoedFaceCount, isConfident, alternatives}`, with `confidence = max(0, 1-distance)`.

`plan(matches, existingGroupByPerson)`:
- For every person without an existing group, auto-name that person's best (lowest distance, then groupID) **confident** match. That group becomes the person's target.
- Every other match, including non-confident ones and second groups of the same person, becomes a `KnownPersonSuggestion` with `targetGroupID = targetByPerson[person]`. Alternatives get their person's target too.
- Suggestions are sorted by confidence, descending.

VM flow (`ViewModels/FaceRecognitionViewModel.swift`):
1. `applyKnownPeopleMatches` → `matchKnownPeopleIntegrated` (3262-3285). Async. It aborts if the folder changed or `userEditRevision` changed meanwhile.
2. Inputs (3288-3303): groups with `name == nil` and not excluded. For each, take the quality-visible faces (all faces if none are visible), sorted by quality, first 7, plus `rejectedKnownPersonIDs`.
3. `existingGroupByKnownPerson` (3306-3321): a named group with `knownPersonID`, else the first group whose name matches the person's name.
4. `applyKnownPeopleMatchResults` (3323-3348):
   - Only confident matches populate `knownPersonMatchByGroup`.
   - `knownPersonSuggestions = plan.suggestions`.
   - Auto-names set `name`, `knownPersonID` and `autoNamedFromKnownPeople = true`, only if the group is still unnamed. **No merge.** The edit is committed as non-refusing.
5. `acceptKnownPersonSuggestion` (3356-3388):
   - If `targetGroupID` exists, differs, and that group still `carries` the person (link or name), merge into it and drop the other suggestions for the source group.
   - Otherwise `nameGroup(group, personName, knownPersonID:)` and set the match map. Then repoint other suggestions and alternatives for the same person that have no target at this group.
6. `dismissKnownPersonSuggestion` (3390-3396): record negatives (the best 3 visible faces) and `rejectKnownPerson`, which appends to `rejectedKnownPersonIDs`.
7. `confirmAutoName` (3512) clears the flag. `rejectAutoName` (3521) records negatives (best 3) when there is a knownPersonID, rejects the person, and clears the name, knownPersonID and flag.
8. `nameGroup(_:name:knownPersonID:)` (3926-3948):
   - The auto flag is cleared if the name changed or knownPersonID was given.
   - knownPersonID is set if given. Otherwise it is cleared when the name changed (a typed rename is a new identity claim).
   - **No merge with same-named groups.** The card rename `commitName` calls `nameGroup` (`Views/Faces/FaceGroupCardView.swift:1519-1529`).

### 1.6 Negative examples ("Not this person", "not the same person")

- `knownPersonID(forGroup:)` (VM 3410): the group's link if the linked person's name matches the group name, else a Known People person found by the group's name.
- `rejectFaces(faceIDs, fromGroup)` (VM 3424-3447) is "Not this person":
  - If the group is a known person, record the faces as negatives.
  - If **all** faces of a **named** group are rejected, the group keeps its faces and loses `name/knownPersonID/autoNamed`. The person goes into `rejectedKnownPersonIDs`.
  - Otherwise `moveToUnmatched(members)`, which runs `noteRejected`.
- `recordNegativeExamples` (3465-3496):
  - Pre-assigns ids (refs are appended to the in-progress review step for undo).
  - Asynchronously builds an ~80 px thumbnail per face and skips ids that were already "forgotten". The source is the file name; provenance comes from the face.
  - Then `KnownPeopleService.recordNegativeExamples`.
- `forgetNegativeExamples` (3498) is called by undo.
- `markNotSamePerson(a,b)` (6822-6836) appends to both groups' `notSamePersonAsGroupIDs` and drops the merge suggestion.
- `rejectCandidates(groupIDs, forFace)` (6876-6886): `noteRejected` for each candidate, plus a negative for each candidate that is a known person.

### 1.7 Gallery curator and outliers

`Services/KnownPeopleGalleryCurator.swift`:
- `selectForEnrollment(candidates{id, vector, quality, isConfirmed, isDoubtful}, existing, maxNew 12, outlierDistance 0.60)` (25-78):
  1. Drop doubtful faces unless confirmed.
  2. If 3 or more remain, drop non-confirmed faces whose average distance to the others is >= 0.60.
  3. If none remain, keep the single best-quality face.
  4. If there are at most `maxNew`, return them sorted by quality.
  5. Otherwise use farthest-point selection seeded by the existing gallery (or by the best-quality face when the gallery is empty). Score = `nearestDistanceToSelected * (0.5 + clamp01(quality))`.
- Called by VM `enrollmentFaces` (3682-3700) on "Add to Known People". `isConfirmed = face.confirmedGroupID == group.id`; `isDoubtful = matchDoubts[face] != nil`.
- `outlierEmbeddingIDs(person, 0.62)` (84-108): needs 4 or more comparable samples. Flags samples whose average distance to the others is >= 0.62.
- UI (`Views/Faces/EmbeddingGridView.swift`):
  - an orange triangle on the sample cell
  - a warning label ("1 sample may be someone else…") with detail text

### 1.8 Face review queue (model)

VM 6433-6928.

`FaceReviewItem.Kind`:
- `uncertainFace(faceID, groupID, doubt)`
- `autoNamed(groupID, name)`
- `knownPerson(suggestion)`
- `possibleMerge(groupID /*source*/, otherGroupID /*target*/, similarity)`

Ids are `face:<id>`, `named:<id>`, `person:<suggestion.id>` and `merge:<a>-<b>`.

Derived values:
- `focusFaceID`: for a face item, the face itself. For a group, its best-quality quality-visible face, preferring faces in the review scope, falling back to representativeFaceID.
- `alternatives`:
  - `closerTo` → `[group(other)]`
  - `couldBe` → candidates after the first
  - `knownPerson` → its alternatives
  - others → none
- `targetGroupID`:
  - `couldBe` → the first candidate's group
  - other face doubts → the face's group
  - `autoNamed` → its group
  - `knownPerson` → `targetGroupID ?? groupID`
  - merge → `otherGroupID`
- `isAboutOneFace`: true for `uncertainFace`.

`allFaceReviewItems` (6558-6607) requires `activeLens.isPeopleLens`. A group is "shown" if it is not excluded and has at least one quality-visible face. Order:
1. `autoNamed` items for shown auto-named groups, sorted by grid order (`sortedGroups` index).
2. `knownPersonSuggestions` whose group is shown, in confidence order.
3. Doubts for quality-visible faces in non-excluded groups. Ranked by kind (`closerTo` 0, `couldBe` 1, `weakResemblance` 2), then grid order, then `-quality`.
4. **Face lens only:** `mergeSuggestions` where both groups are shown. If exactly one group is named, the named one is the target.

`faceReviewItems` (6549) is filtered by `reviewPhotoScope`:
- A face item counts if its face's photo is in scope.
- A group item counts if any quality-visible face of the group is in scope.
- The face-id set is cached per `(faceDataRevision, reviewScopeVersion)`.

`setReviewPhotoScope(urls?)` (6841) is nil when the browser has no active filter.

Actions (6610-6688). All go through `recordingFaceReviewStep(summary)`:

| Action | uncertainFace | autoNamed | knownPerson | possibleMerge |
|---|---|---|---|---|
| **accept** (Yes) | couldBe: move to first candidate ("Moved face to X"); else `confirmMatches` ("Kept face in its group") | `confirmAutoName` ("Confirmed X") | `acceptKnownPersonSuggestion` ("Confirmed X") | merge source→target, drop the suggestion ("Merged groups") |
| **reject** | couldBe: `rejectCandidates(all)` ("Left face unmatched"); else `rejectFaces([face], fromGroup)` ("Moved face to Unmatched") | `rejectAutoName` ("Removed X") | `dismissKnownPersonSuggestion` ("Not X") | `markNotSamePerson` ("Kept groups apart") |
| **newPerson** (face only) | `rejectCandidates` for the couldBe candidates or the closerTo group, then `createNewGroup([face])` ("Made a new group for the face") | – | – | – |
| **alternative** | move the face to the alt group ("Moved face to X") | – | drop the suggestion, then accept `suggestion(for: alt)` ("Confirmed X") | – |

`FaceReviewNaming` (6690-6718) is what "Name…" means:
- weak doubt in an unnamed group → `.nameGroup`
- other face doubts → `.nameFace`
- autoNamed / knownPerson → `.otherName`
- merge with both groups unnamed → `.mergeAndName`
- merge with an unnamed source and a named target → `.otherName`
- merge with a named source → nil (no Name button)

`nameFaceReviewItem(item, name)` (6737-6811). The name is trimmed with newlines removed. `existing` = the folder group whose normalised name (`ApprovedListService.normalize`) equals it.
- Face item:
  - `existing == own group` → `confirmMatches`
  - existing and `.nameGroup` → confirm, then `nameOrMerge(group → existing)`
  - existing → move the face there
  - `.nameGroup` → confirm, then `nameGroup`
  - else → `rejectCandidates` (couldBe candidates / closerTo group), then `createNewGroup([face])` and name it
- autoNamed: the same name counts as accept. Otherwise `rejectAutoName`, then `nameOrMerge`.
- knownPerson: the same name counts as accept. A name equal to an alternative chooses that alternative. Otherwise `dismiss`, then `nameOrMerge`.
- merge:
  - `.mergeAndName` → merge, then `nameOrMerge(target)`
  - the target's name typed → accept
  - else → `markNotSamePerson`, then `nameOrMerge(source)`
- `nameOrMerge` merges into `existing` when one exists, else calls `nameGroup`.

Undo (6889-6927):
- `FaceReviewStep{summary, before: FolderFaceData snapshot, suggestionsBefore, mergeSuggestionsBefore, knownPersonMatchesBefore, revisionAfter, faceDataRevisionAfter, negativeExamples}`.
- A step is recorded only if `userEditRevision` changed. The stack is capped at 50.
- `lastFaceReviewStep` is valid only when all of these hold:
  - `revisionAfter == userEditRevision`
  - `faceDataRevisionAfter == faceDataRevision`
  - that folder is not scanning
  - the same folder is open
- Undo restores the snapshot, suggestions, merges and the match map, and forgets the negatives.

### 1.9 Review sidebar shell (face queue)

`Views/Faces/FaceReviewSidebar.swift` (1225 lines). Shared look with the jersey queue.

- **Visibility** (42-104):
  - If `isCollapsed` and items exist: a **collapsed strip**, 30 pt wide (218), with the `person.crop.square.badge.camera` icon and a count capsule. Clicking it un-collapses.
  - Else it shows if any of these hold: items exist, `lastFaceReviewStep != nil`, or `hiddenByFilter > 0` (`allItems.count - items.count` when a scope is set).
- **Layout:**
  - Left-edge `ReviewQueueResizeHandle` (1178). Width range 280...540 normally and 560...1400 when expanded (40). Widths persist separately (`faceReviewSidebarWidth` 340, `reviewQueueExpandedWidth` 760).
  - Background `UndoShortcutView` for ⌘Z. It is enabled only if `acceptsUndoShortcut && lastFaceReviewStep != nil && not naming`.
  - **Last-step bar**: green `checkmark.circle.fill`, the step summary, and an `Undo` button with help "Undo this decision (⌘Z)".
  - **Header**:
    - icon, "Face review", and the tertiary text "names and groups to check"
    - `ReviewQueueFilterBadge` (1142) when a scope is set, with hidden-count text "N questions about other photos."
    - the count capsule
    - `ReviewQueueExpandButton` (1161)
    - a hide button (`sidebar.trailing`, sets collapsed)
  - **Empty states** (135-136):
    - "Nothing left to review."
    - "Nothing to review in the photos the browser's filters show. N questions are about other photos."
  - **List of cards.** The active card scrolls into view: centred, or top-anchored when taller than the list, with a 0.15 s ease (`scrollToActiveCard`).
  - **Legend** (FlowLayout with `KeyCap`s): `↑↓ move`, `⏎ yes`, `⌫ no / new person`, `2 3 others`, `E name`, `U unmatched`, `X expand`.
- **Keys** (`handleKey` 355-394). Every key is ignored while a name is being typed.

  | Key | Action |
  |---|---|
  | ↑ / k, ↓ / j | move focus |
  | Return, y, 1 | accept |
  | Backspace (U+7F), forward-delete, n | **decline**: a face item becomes `newPerson`, a group item is rejected |
  | Space, o | open the focus face's photo full screen |
  | u | reject (face items only: leave unmatched / move to Unmatched) |
  | 2, 3 | alternatives[0], alternatives[1] |
  | e | start naming (if `faceReviewNaming != nil`) |
  | x | toggle expanded |

  `decide()` runs the action, then focuses the item now at the same index (clamped), and keeps keyboard focus.
- **Focus side effects** (79-104):
  - When focus changes: close naming, and `selectionState.revealGroup(target)` **unless** `keyboardArea == .faces`.
  - `selectionState.reviewTarget = .group(targetGroupID)` (the yellow outline).
  - Gaining keyboard focus calls `keyboardAreaDidChange(.queue)` and reveals.
  - `queueFocusRequestToken` refocuses the queue.
  - The clean feed gets `setReviewPreview(focusFace.imageURL, owner: "faceReview")`. It is cleared on disappear, which also calls `queueDidClose()`.
- **Row** (`FaceReviewRow`, 397-892). Compact rows are not active; the active card is larger. The active background is accent 0.15 (0.05 without keyboard), with an accent stroke of 1.5 at opacity 1 (0.35 without keyboard), corner radius 8.
  - Titles (431-444):
    - "Is this X?" (autoNamed, knownPerson, single couldBe)
    - "Is this also <target>?" / "Same person?" (merge)
    - "Does this face belong in <group or 'this unnamed group'>?" (weak)
    - "<Group> or X?" (closerTo)
    - "X or Y?" (couldBe with 2 candidates)
  - Explanations (446-463):
    - autoNamed: "Named automatically from Known People. Confirm it, or say no and the name is removed."
    - knownPerson without a target: "Looks like this person in Known People (m of n faces agree)."
    - knownPerson with a target: "...who already has a group here. Yes merges the groups."
    - knownPerson with alternatives: add " Could also be A or B."
    - merge: "These groups look alike, but not enough to group them automatically."
    - weak / closerTo / couldBe each have their own sentence.
  - Thumbnails and strips:
    - Subject faces: the face itself, or for a group the focus face plus up to 3 more ("More from this group").
    - Comparison strips use up to 4 best faces per compared group, labelled by group name, or "<target> in this folder" for knownPerson with a target.
    - Known People pictures: the suggested person at `size*0.45`, and "Or <alt>" at `size*0.32`.
  - Accept labels: "Yes" / "Yes, name it" (no target) / "Yes, merge" / the first candidate's name (couldBe) / "Keep here" (closerTo) / "Belongs here" (weak).
  - Decline labels: "Different people" (merge) / "New person" (face) / "Someone else" (named).
  - Unmatched labels: "Leave unmatched" (couldBe) / "Unmatched".
  - Name buttons: "Name it…" / "Merge and name…" / "Name…" / "Other name…".
  - Naming prompts: "Keep the face here and name the group:" / "Merge the groups and name the person:" / "Who is this?" / "Who is this instead?".
  - Every active button shows its `KeyCap`: size 9, or 13 in the large layout; dimmed when the keyboard is elsewhere.
  - **Large layout** (active and expanded): the zoomed face at 150 pt next to `FacePhotoContext` (maxHeight 420, text column 300). The compact active card shows a 96 pt face with a hover popover of `FacePhotoContext` (width 480).
- `FaceReviewNameField` (893), an NSTextField:
  - `commitsOnEndEditing = false`. Return answers; Escape or a click elsewhere cancels.
  - Suggestions, in order:
    1. prioritized slots with codes (an exact code hit highlights row 0)
    2. dimmed already-assigned names
    3. other names: the Person Shown list, structured names, Known People names and folder group names
- `FaceContextHoverPreview` (1021): at most 300×380, the photo cropped around the face with a yellow face box (`NumberCropCache.faceContext`).
- `FacePhotoContext` (1066): the whole photo with a yellow box on the subject face. Other faces get dashed white boxes with name capsules.

### 1.10 Jersey review queue UI (shares the shell)

`Views/Faces/ExpandedFaceManagementView.swift:1038-1528` (`SportsReviewSidebar`). The engine and data belong to the teams analyst.

- Width key `sportsReviewSidebarWidth` = 340. Shares `reviewQueueExpandedKey` and `reviewQueueExpandedWidth` with the face queue.
- Visible when any of these hold: review items, lastStep, `needsMatch`, `isScanning`, or `hiddenByFilter`. It follows the top of the list after Match Setup.
- Empty states:
  - "Set up the match to start reviewing", with a "Set Up Match…" button
  - the filter message
  - "Numbers appear here while the photos are scanned."
- Header "Review queue" / "nothing written until confirmed". `LastReviewStepBar`. The clean feed owner is `"jerseyReview"`.
- Legend: `↑↓ move, ⏎ confirm, ⌫ reject, E edit #, H/A side, X expand`.
- Keys:
  - ↑↓ / j k move.
  - Return confirms, or edits the number for `notOnTeamSheet` items.
  - Backspace / n rejects. Shift+Backspace on `notOnTeamSheet` rejects every reading of that number.
  - Space / o opens; y confirms.
  - h / a assign the side; t switches team.
  - e / c edit the number. A digit starts the edit seeded with that digit.
  - x expands.
- `reviewTarget` is mapped from `jerseyGroupPlan`:
  - existing → `.group(id)`
  - moveFace → `.group(id, note: "+ this face")`
  - nameGroup → `.group(id, note: "→ name")`
  - newGroup → `.newGroup(name, faceID)`
  - newPlayer → `.newPlayer(name)`
- `SportsReviewPhotoGroupCard` shows "N numbers" when several numbers share a photo.
- `SportsReviewSidebarRow`:
  - The large layout has a 34 pt number badge and `NumberContextPreview` (maxWidth expandedWidth-380, maxHeight 440). `ActiveNumberContextImage` is 176 pt.
  - The team row has a kit colour dot and the T switch. `NumberCorrectionButton` opens a 0–99 popover. `UncertainReadingMark` is an orange "?".
  - The row is draggable as `number:<uuid>`.
- Undo (`SportsReviewStep`, at most 100) and `canUndoReviewStepWithKeyboard` (VM 523-560).

### 1.11 Expanded Face Management view (toolbar, top bar, strips)

`Views/Faces/ExpandedFaceManagementView.swift`:
- **Body** (209-433), top to bottom:
  1. toolbar
  2. model banner
  3. scan progress line (243): "Scanning faces (x/y) — you can name, merge, and organize groups while it runs." with Stop
  4. lens assist strip (sports: confirmed players and `NewPlayerPlaceholderCard`, dashed yellow)
  5. sharpness slider row, with the hint "Hover a face for more of the photo · double-click or Space to open it" (301)
  6. priority strip
  7. the collection, with `countOverlay` bottom-left
  8. on the right, `FaceReviewSidebar` (people lenses) or `SportsReviewSidebar` (sports)
  9. alerts: "Delete All Face Data" (381-386: "This permanently removes all detected faces, group names, and jersey scans for this folder. Photos are not deleted."), and "Delete Group & Photos" ("Delete Faces Only" / "Move Photos to Trash")
- **Compact toolbar** (9df067e3; 680-793), in order:
  1. lens segmented picker (only if more than one lens), divider
  2. people lenses: **New Group** (`plus`, icon only, disabled without a selection; help "New group from the selected faces")
  3. **Sort** menu (`arrow.up.arrow.down`, `FaceGroupSortMode`, with a check on the active mode)
  4. `SelectionActionsView`: trash `Delete N` (2805-2832). Confirmation "Delete N Face(s)?" with the text "This permanently removes the selected face detections from this folder's face data. Photos are not deleted."
  5. Spacer
  6. sports: `matchSetupButton` (795-810). Either a roster label with the `sportscourt` icon, or a prominent "Match Setup…"
  7. **More** (`ellipsis.circle`): "Resolve Names" (sports, ready roster), "Rescan Faces (Force Full)", "Scan Jerseys Only", "Scan Faces + Jerseys" (with confirmation), "Delete Face Data" (destructive)
  8. **Close** (`xmark`)
- **Count overlay** (812-835): "N faces in M groups" plus "Jersey #n selected" or "k face(s) selected". Caption, `.ultraThinMaterial`, bottom-left.
- **Main app toolbar in face mode** (ContentView diff): shows `compactFilterControls + editFilterMenu` (browser star / label / filter menu). `FaceReviewScopeKey(browser, visibleMembershipVersion, isFilteringActive)` drives `setReviewPhotoScope(isFilteringActive ? visibleImages.urls : nil)`.
- **Priority strip** (06c837f7 plus "priority names show their target group, with Undo"; 435-562):
  - Target = the group of `selectionState.previewTargetFaceID` (never Unmatched).
  - Left of the strip:
    - a 22 pt rounded thumbnail of the target
    - unnamed target: "Name this person (N faces):"
    - named target: the name, plus an `Undo` button if the last quick naming hit this group with this name (calls `resetGroupName`; help "Make this group unnamed again"), else "already named"
    - no selection: "Select a face to name its group:"
  - Slots are `FolderPrioritizedSlot.visible(slots, limit: 20)`:
    - each shows a monospaced slot-number badge, the name, `@rosterTag`, and a check when the name is already assigned (dimmed)
    - disabled at 0.45 opacity unless the target is unnamed
    - help text: "Name the selected group X" / "Select a face in an unnamed group first" / "The selected group already has a name. Press Return to edit it."
  - Trailing hint: "1–9 names it, then moves on · ↵ edits name".

### 1.12 Group cards and collection

`Views/Faces/FaceGroupCardView.swift`, `FaceGroupCollectionController.swift`, `FaceGroupCollectionView.swift`, `NewGroupCardItem.swift`, `FaceGroupWaterfallLayout.swift`.

- **Layout.** A waterfall of cards. Each card has a header of 40 pt (name, count badge, number badge, review-note badge), a grid of 90 pt face tiles with 6 pt spacing, and up to `maxVisibleFaces = 12` tiles (431). The rest are behind "Show all". Unmatched is always expanded. `computeHeight` is at 968-986.
- **Number tiles** (sports): confirmed jersey numbers for photos with no face of that player are listed after the faces with a `#n` tag (`confirmedNumbersByGroup`, display only). Keyboard navigation steps through them too (`allVisibleTiles`, controller 651-665).
- **Doubt marker.** An orange `question.circle`, 13 pt, at the bottom-right of the tile. Tooltip: "<explanation>\nRight-click if it's right.\n<hint>" (175).
- **Selection and marking** (`updateVisuals`, ~930-960):
  - When `keyboardArea == .queue`, the selection border drops to alpha 0.35.
  - The card of the selected face gets the "active group" border: accent 0.8 (0.35 dimmed), width 2.
  - The **review target** card gets a `systemYellow` border of width 3 (953). The dashed border turns yellow (947, dash [6,4]). A yellow note badge appears in the header for notes like "+ this face" (611).
  - The Unmatched card is marked when it contains the target group's face.
- **New-group placeholder** (`NewGroupCardItem.swift`, 78 lines): shown for `ReviewTarget.newGroup(name, faceID)`. A dashed yellow card (lineWidth 3, dash [8,5]) with the name, a yellow "New group" capsule and a 90×90 face. It is inserted among the named groups at its alphabetical position. Id `...0002`.
- **Reveal** (controller 679-711):
  - A group not displayed (singleton) maps to the card that contains its first face (Unmatched).
  - Scroll only if the card is not fully visible, leaving a 36 pt bottom margin for the count overlay.
  - A card taller than the view is top-anchored at `minY - 8`; otherwise use the least scrolling that shows it all. 0.2 s animation.
  - `revealRequestToken` makes it re-reveal within 1.5 s after data updates.
- **Hover surroundings** (~1040-1080):
  - A tracking area on tiles, using mouseMoved.
  - After a **450 ms** delay, or immediately when moving from one open preview to another tile, show an NSPopover at the tile's maxX with `FaceContextHoverPreview`.
  - It closes on mouseDown, scroll, mouse exit, or name editing.
- **Drag**: faces, groups and numbers. The drag image is **64×64 centred on the cursor**. Drop onto a card moves faces / merges groups.
- **Face context menu** (1255-1335):
  - Doubtful faces: "This Match Is Right" / "These N Matches Are Right" → `confirmMatches`.
  - Named group: "Not <name>" / "These N Are Not <name>". Unnamed group, doubtful faces only: "Not This Person" / "These N Are Someone Else". Both call `rejectFaces`.
  - "Set as Key Art" (exactly one face, real group).
  - "Move to New Group" / "Move N to New Group".
  - **"Move to New Group and Name…" / "Move N to New Group and Name…"** (PR #177): `createNewGroup`, then `pendingNameEditGroupID = newID`. The new card starts name editing once it exists (`beginPendingNameEditIfReady`).
  - "Add N to Separate Groups".
  - "Ungroup" (→ Unmatched).
  - "Delete Face Data".
- **Number tile menu**: Preview Photo, Correct Number…, Move to ▸ (named groups), Remove #n from G.
- **Group header menu**:
  - Rename, Reset to Unnamed
  - Name from Team Sheet…, Name as Coach / Staff, Assign Number…, Exclude Referee / Non-player, Remember Player for Future Matches (sports; ported, `src/app/jersey_workspace/remember_player.rs`)
  - Apply Name to Metadata, Add to Known People (uses the curator)
  - Ungroup All, Delete Group Faces, Delete Group & Photos
  - Unmatched has only "Add All Faces to Separate Groups" (1690).
- **Keyboard** (`FaceGroupCollectionView` keyDown). When focused it reports `keyboardArea = .faces`.

  | Key | Action |
  |---|---|
  | Return / Enter (36/76), no modifiers | edit the name of the focused face's group (`beginEditingFocusedGroupName`) |
  | Delete / Forward-delete (51/117) | **ask before deleting** the selected faces (`isConfirmingFaceDeletion = true`); a selected number tile is rejected instead |
  | ⌘G | new group from the selection |
  | ⇧⌘G | new group from the selection **and name it** |
  | 1–9, no modifiers, not key-repeat | `assignPrioritySlotToFocusedUnnamedGroup(n)` (controller 611-647): only if the focused group is unnamed and not Unmatched. Names it, then scrolls to the next unnamed group in `sortedGroups` order, wrapping to the first. `scrollToGroup` selects that group's first face and takes first responder (714-736) |
  | Space | preview the photo (full screen) |
  | Arrows | navigate tiles across cards |

### 1.13 FaceSelectionState (shared by grid and queues)

`ExpandedFaceManagementView.swift:8-178`:
- `selectedFaceIDs`, plus `selectedNumberID`, which is exclusive with the face selection.
- `previewTargetFaceID`, `scrollToGroupID`, `pendingNameEditGroupID`.
- `revealGroup(id)` bumps `revealRequestToken` (58).
- `ReviewTarget` (65-108): `.group(id, note?)`, `.newGroup(name, faceID)`, `.newPlayer(name)`. `newGroupCardID = ...0002`.
- `focusRequestToken` (grid) and `queueFocusRequestToken`.
- `KeyboardArea {faces, queue}` (109). `keyboardAreaDidChange(area, isActive)`, `queueDidClose()`, `requestKeyboardFocus`.
- `isConfirmingFaceDeletion` (148).

### 1.14 Clean feed and full screen

- **Clean feed** (622a36b8): `CleanFeedController.setReviewPreview(url, owner)`. `CleanFeedView.feedSourceImage = reviewPreviewImage ?? firstSelectedImage`. The face queue uses owner "faceReview"; the jersey queue uses "jerseyReview". Clearing is owner-checked.
- **Full screen** (`FullScreenImageView`):
  - A number opened from its tile is highlighted in every lens.
  - While naming, only the face being named is highlighted, and the name popover anchors at that face (arrowEdge .trailing).
  - Full-screen navigation steps through `fullScreenNavigationItems`.

### 1.15 Known People UI

- `ExpandedKnownPeopleView`:
  - Face samples are always shown (no disclosure group), max width 400, with outlier markers.
  - Then `NegativeExamplesGridView`, then the Person Names status line (PR #173).
- `NegativeExamplesGridView.swift` (96 lines):
  - Header "Not <name>" with a "Remove All" link and the confirmation "Forget all N faces marked as not X?" ("Look-alikes may then be named X automatically again.").
  - An explanation text.
  - A 44 pt adaptive grid, newest first. Each cell has an xmark remove button; its help shows the source and date.
- `PersonEditSidebar`: duplicate samples removed (PR #173).

### 1.16 Tests worth porting

`Aagedal Photo Agent Tests/FaceMatchDoubtTests.swift` uses planar unit vectors and encodes all the edge cases. Suites:
- `FaceMatchDoubtTests`
- `KnownPeopleGroupMatcherTests` (policy 0.68 / 0.32 / 0.04)
- `FaceClusteringRulesTests`
- `KnownPeopleGalleryCuratorTests`
- `FaceReviewQueueTests` (test names at lines 24-814)

`KnownPeopleServiceTests` covers negatives merge / store / forget, "Backspace asks before deleting the selected faces", and "The card of the selected face is marked as the active group". Port these as Rust unit tests next to the pure functions.

---

## 2. What exists in Rust today

| Area | Rust location | Fidelity |
|---|---|---|
| Face data model | `src/faces.rs:96-176`: `FaceDetection{id u64, photo_name, bbox, confidence, quality_score, landmarks, embedding, cluster_id}`, `FaceCluster{id, name, face_ids, ignored, representative_face_id}`, `FaceDatabase{version, embedding_version, next_id, detections, clusters, scanned_photos, failed_photos}` → `<folder>/.face_data/faces.json` | Missing `confirmed_cluster_id`, `rejected_cluster_ids`, `user_created`, `known_person_id`, `auto_named_from_known_people`, `rejected_known_person_ids`, `not_same_person_as_cluster_ids`. `FaceCluster` lacks `#[serde(default)]` on the struct. `ignored` ≈ Swift `excludedFromPersonShown`. |
| Thresholds | `faces.rs:19` `AURAFACE_DEFAULT_SIMILARITY_THRESHOLD = 0.30` (documented as Swift 0.70, now **stale**); user default `face_similarity_threshold 0.80` (`src/templates.rs:2638`) maps via `effective_similarity_threshold` (`faces.rs:29`) to ≈0.31 similarity (distance 0.69) | Should be distance 0.65 = similarity 0.35. Recluster `QUALITY_GATE 0.45` (`faces.rs:1050`) vs Swift 0.50. |
| Incremental clustering | `merge_photo_candidates` (`faces.rs:253-425`), called per photo from `src/app/faces_teams.rs:112,145` | Compares cosine to the cluster **sum/centroid** (`cosine_similarity(v, sum)`), which is more permissive than Swift's average member distance `dot(v,sum)/n`. **No** same-photo rule, rejected-group rule or tie margin. On no match, it consults Known People per face and **joins an existing same-named cluster**. That is an implicit merge Swift no longer does. |
| Recluster / refine | `recluster_unnamed` (`faces.rs:1020`), called at scan end (`faces_teams.rs:170`) and from `mod.rs:2147` | Two-pass average linkage, but deletes and rebuilds **all unnamed clusters**. That would destroy `user_created` / rejected / not-same metadata once it exists. No conflict key. |
| Merge suggestions | `suggest_similar_clusters(cluster, 0.66, n)` (`faces.rs:982`), shown as "Similar Groups — click to merge" in the detail view (`src/app/ui_faces.rs` Mode A) | Centroid cosine. No 15% band, no distinct / ruled-out exclusions, not a queue. |
| Known People matching | `match_against_known_people` (`faces.rs:1302-1336`) at scan end (`faces_teams.rs:173`) and `mod.rs:2132`; `KnownPeopleDatabase::find_best_match` (`faces.rs:1612`, gap 0.04) | Centroid-vs-centroid. Calls `rename_cluster` (`faces.rs:429`), which **merges into any same-named cluster**. No suggestions, no auto-name flag, no rejected people, no negatives, no alternatives. |
| Known People model | `KnownPerson{id u64, name, aliases, embedding: Vec<f32> (one centroid), sample_count, notes}` (`faces.rs:1342`); `KnownPeopleDatabase` → `app_config_dir()/known_people.json` (`faces.rs:1373-1400`); `upsert_from_cluster` averages into the centroid (`faces.rs:1403`) | **No gallery, sample thumbnails or provenance per sample, and no negatives.** This blocks the matcher's 3-nearest-neighbour scoring, the curator, outlier flags and the negatives veto. Archive export/import uses SwiftUI's People Library and Legacy ZIP formats (`src/known_people_package.rs`). |
| Known People UI | `src/app/known_people_window.rs` (693 lines: search, rename, merge, migration summary, archive, purge); `render_known_people_center` (`ui_faces.rs:2336`, 3 columns) | No samples grid, outlier flags or negatives grid. |
| Face workspace UI | `render_faces_center` (`ui_faces.rs:5`). **Mode A** (expanded single cluster): master list of groups, rename with prioritized suggestions and roster codes, "Quick Name:" chips (`ui_faces.rs:762`), face tiles with Split / Move / Delete batch, Key Face, Loupe. **Mode B** (overview, ~1442+): 172 px cards with **one 112 px avatar each** (no per-face tiles), a select checkbox, count pill, ★ Known badge, inline rename, Inspect / Filter / Hide. | Structurally different from Swift's waterfall of tile cards. No cross-card face selection, drag and drop, per-face context menu, doubt markers, review-target marking or hover preview. |
| Header / toolbar | `ui_faces.rs:1548-1698`: Scan / Refine, Auto-Match Known, Jerseys & Clothing, Known Window, Known People (n), Apply All (L→R), Teams, Browser (G); filter tabs All / Named / Unnamed / Singletons / Hidden (`FaceGroupFilter` in `src/app/mod.rs` ~575-617), quality pills, search, multi-group batch bar (Merge N / Save to Known / Hide / Delete / Clear, ~1983) | Text-button header, not the compact icon toolbar. No lens picker, Sort menu, More menu, count overlay, scan progress line with "you can name…" or Stop. |
| Priority naming | `prioritized_folder_people()` (`src/app/browser.rs:514`) feeds the rename suggestions and Quick Name chips in Mode A | Chips exist, but there are no numbered slots, 1–9 keys, "moves on to next unnamed", target display, Undo, or "already named" state. |
| Keyboard | `src/app/input.rs:1726-1731` (Escape closes picker/detail), `:2173` (toggle expanded view) | No face-grid navigation, Return-to-rename, Delete, ⌘G / ⇧⌘G or digits. |
| Delete confirmation | Delete buttons act immediately (`ui_faces.rs:601-661, 990, 1983`) | Missing "Delete N Faces?". |
| Undo | none for faces | Missing. |
| Review queue (face or jersey) | none | Missing entirely. No lenses either. |
| Clean feed | `src/app/clean_feed.rs:56-110` shows `primary_index` / `editing_path` | No review-preview override. |
| Browser filters in face mode | Filter capsule in `src/app/ui_chrome.rs:531-720`, gated by `show_shared_detail_filters` (`ui_chrome.rs:231`: Browser / Edit / Caption / Deliver only); `visible_indices()` (`browser.rs:1100`); `has_active_filters()` (`browser.rs:1504`) | Not shown in `ViewMode::Faces`. No review scope. |
| Loupe face overlays | `src/app/ui_viewports.rs:115-500` (face boxes with names, manual draw) | Usable as the base for "name popover anchored at face". |

Summary: the Rust model and UI cover scanning, naming, merging, splitting, hiding, Known People save/match, and apply-to-metadata. Everything SwiftUI added for review and doubt handling is missing. Two behaviours also contradict the reference: Known People merges groups, and the clustering threshold is stale.

---

## 3. Prioritized work items

Sizes: S ≤ 1 day, M 2–4 days, L 1–2 weeks. All new pure logic should live in `src/faces.rs`, or better new modules `src/face_review.rs` / `src/face_doubt.rs` / `src/known_people_match.rs`, so it can be unit-tested without GPUI.

### F1. Face data model extensions (S) — foundation
- **Build.**
  - `FaceDetection`:
    - `confirmed_cluster_id: Option<u64>`
    - `rejected_cluster_ids: Vec<u64>` (`#[serde(default, skip_serializing_if = "Vec::is_empty")]`)
    - helpers `has_rejected`, `note_rejected`, `clear_rejection`
    - `photo_key()` = `photo_name`, which is already folder-local
  - `FaceCluster`:
    - add `#[serde(default)]` on the struct
    - `user_created: bool`
    - `known_person_id: Option<u64>`
    - `auto_named_from_known_people: bool`
    - `rejected_known_person_ids: Vec<u64>`
    - `not_same_person_as_cluster_ids: Vec<u64>`
    - `is_marked_distinct(&other)`
  - Bump `FaceDatabase.version`. Old files load with the defaults.
  - Fix id remapping wherever clusters are rebuilt or merged (`merge_clusters` 683, `merge_multiple_clusters` 970, `split_detection(s)_to_new_cluster` 567/572, `move_detections_to_cluster` 625, `delete_cluster` 545). Stale ids in `rejected_*` / `not_same_*` are harmless but should be pruned on delete.
- **SwiftUI refs.** `Models/FaceData.swift:142-145, 233-253, 262, 285-297`.
- **Rust insertion.** `src/faces.rs:96-176`.
- **Deps.** None.

### F2. Clustering parity (M)
- **Build.**
  1. **Threshold.** New default distance 0.65 (similarity 0.35). Update `AURAFACE_DEFAULT_SIMILARITY_THRESHOLD` and its doc comment. Migrate the workspace default `face_similarity_threshold` from 0.80 to 0.35: 0.35 passes through `effective_similarity_threshold` unchanged; the legacy mapping equivalent is ≈0.846. Use a one-time settings migration only when the user never changed it.
  2. Quality gate 0.50.
  3. **Average-linkage incremental assignment** in `merge_photo_candidates`. With unit vectors, `avg_sim = dot(v, sum)/n`; keep the per-cluster count alongside `cluster_sums`. Track best and runner-up below the threshold.
  4. **Same-photo rule.** Keep `cluster_photos: HashMap<u64, HashSet<String>>` and skip clusters that already contain `photo_name`. Add a conflict-key set to the agglomerative pass in `recluster_unnamed` / `build_from_candidates`: clusters carry `HashSet<photo_name>`, and conflicting pairs never merge.
  5. Skip clusters the face has rejected.
  6. **Tie rule.** If `runner_up_dist - best_dist < 0.03` and the clusters are known-distinct (marked distinct, or different non-empty lowercased trimmed names), leave the face out. It becomes a new singleton, i.e. Unmatched.
  7. **Remove the Known People per-face "join same-named cluster" path** from `merge_photo_candidates` (`faces.rs:342-385`). Known People labelling happens in F5 at group level.
  8. `recluster_unnamed` must keep `user_created` clusters and must not lose rejection / not-same metadata. Faces keep `rejected_cluster_ids`, but cluster ids change on recluster, so either keep the ids of surviving clusters or skip reclustering unnamed clusters that have user metadata. Recommended: recluster only unnamed, non-user-created clusters, and re-use old ids where a new cluster is a superset of a single old cluster.
  9. **Merge suggestions** `compute_merge_suggestions()` → `Vec<MergeSuggestion{a, b, similarity}>`:
     - average-linkage distance in `(t, t*1.15]`
     - skip known-distinct and `merge_is_ruled_out` pairs
     - plus refinement suggestions for unnamed→named, with `t*1.15` for user-named and `t` for auto-named clusters
- **SwiftUI refs.** `Services/FaceDetectionService.swift:499-860`, `Utilities/HierarchicalClusterer.swift:1-80`, `FaceRecognitionDefaults.swift:47,55,108`.
- **Rust insertion.** `src/faces.rs:253-425` (`merge_photo_candidates`), `816` (`build_from_candidates`), `1020` (`recluster_unnamed`), `982` (`suggest_similar_clusters` → replace or keep for the detail view), `src/app/faces_teams.rs:100-180` (scan-end sequence: recluster → merge suggestions → KP match).
- **Data model.** F1 fields.
- **Deps.** F1.
- Note: `faces_teams.rs` is shared with the teams work. Touch only the scan-end block.

### F3. Group edit semantics (S–M)
- **Build.** Make the `FaceDatabase` mutators follow Swift:
  - `move_to_unmatched(ids)`: for a multi-face cluster, `note_rejected(old)` and a new non-user-created singleton. For an existing singleton, clear `user_created`.
  - `move_detections_to_cluster`: `note_rejected(old)` only if the old cluster had more than one face; set `confirmed_cluster_id = target` and `clear_rejection(target)`.
  - `create_cluster_from(ids) -> u64`: `user_created = true`, inserted after the last source cluster.
  - `set_cluster_name(id, name, known_person_id: Option<u64>)`, **never merges**:
    - clears the auto flag if the name changed or a person was given
    - sets `known_person_id` if given
    - clears it if a typed name changed
  - `merge_clusters` carries `rejected_known_person_ids` (minus the target's person) and `not_same_*` (minus the target).
  - `confirm_matches(ids)`, `reject_faces(ids, cluster)`, `mark_not_same_person(a,b)`, `reset_name`.
  - Add `user_edit_revision` and `face_data_revision` counters on `PhotoApp`. Scan writes bump only `face_data_revision`.
- **Product decision.** Rust's `rename_cluster` (`faces.rs:429-459`) auto-merges on a typed duplicate name. SwiftUI's card rename does **not** merge (`FaceGroupCardView.swift:1519-1529` → VM `nameGroup` 3926). Recommendation:
  - Use `set_cluster_name` for Known People, priority slots and review naming. Review naming uses explicit `name_or_merge`.
  - Switch typed renames to no-merge for parity, or keep the Rust merge behind an explicit toast or confirmation. Flag this to the user.
- **SwiftUI refs.** VM 3926-3955, 5433, 5592-5760, 1350, 3424-3447, 6822.
- **Rust insertion.** `src/faces.rs` mutators (429-711), plus the call sites in `ui_faces.rs` / `mod.rs:2087-2160`.
- **Deps.** F1.

### F4. Known People multi-sample gallery (L) — foundation for F5–F8
- **Build.**
  - `KnownPerson.samples: Vec<PersonSample{id: u64|uuid, embedding: Vec<f32>, embedding_version: u32, thumbnail_jpeg_b64: Option<String> (~96 px), source: Option<String>, added_at: String (RFC3339), provenance: Option<String>}>`
  - `representative_sample_id`
  - `negative_examples: Vec<NegativeExample{id, embedding, embedding_version, thumbnail_jpeg_b64 (~80 px), source, added_at, provenance}>`, skipped when empty
  - **Migration:** an existing centroid `embedding` becomes one sample with `provenance = "centroid-migrated"`. Keep `embedding` as a derived, cached centroid for legacy callers (`find_best_match`).
  - Comparable-vector filter: same length and same `embedding_version`. A negative without provenance is untrusted, as in Swift.
  - `upsert_from_cluster` → `add_samples(person, faces)`. It uses the curator (F7), generates thumbnails from the photo crop (reuse the avatar crop code in `faces_teams.rs` / `face_detection_avatars`), and removes negatives with identical embeddings.
  - `merge_people` unions samples and negatives (`merged(limit 40)`).
  - Archive export/import: **done** in SwiftUI's two formats (`src/known_people_package.rs`): the People Library package/ZIP (FTP Sync interchange; carries samples and thumbnails, not negatives, exactly like SwiftUI) and the Legacy ZIP (full records, including negatives). The earlier Rust `.apa-people.json` is still read by the legacy import.
  - Known People window: a samples grid (44–64 px cells, max width ~400) with outlier triangles and the "N samples may be someone else" label, plus remove-sample. Also the negatives grid (F6).
- **SwiftUI refs.** `Models/KnownPerson.swift:44-78, 123-221`; `KnownPeopleService.swift:3174-3460`; `Views/Faces/EmbeddingGridView.swift`; `ExpandedKnownPeopleView`.
- **Rust insertion.** `src/faces.rs:1342-1700` (`KnownPerson`, `KnownPeopleDatabase`, archive), `src/app/known_people_window.rs`, `ui_faces.rs:2336` (`render_known_people_center`), `src/app/mod.rs:2087-2130` (save-to-known helpers).
- **Deps.** None, so it can start immediately in parallel with F1–F3.

### F5. Known People group matcher and plan (M)
- **Build.** A pure port of `KnownPeopleGroupMatcher.bestMatches` and `plan` (section 1.5):
  - 7 sampled faces, 3-NN mean, median, veto, 0.74 / 0.68 / 0.32 / 0.04 / 0.06, at most 2 alternatives
  - existing group per person: by `known_person_id`, then by name
- App state:
  - `known_person_suggestions: Vec<KnownPersonSuggestion>`
  - `known_person_match_by_cluster: HashMap<u64,(u64,f32)>`
  - `merge_suggestions`
- Run matching on a background executor after scan completion and after edits; debounce it. Abort the result if the folder or `user_edit_revision` changed.
- Apply auto-names with `set_cluster_name(.., Some(person))` and set `auto_named_from_known_people = true`. **Never merge.**
- `accept_suggestion`:
  - Merge only if the target still carries the person; otherwise name the group.
  - Repoint other suggestions and alternatives at the new group.
- `dismiss_suggestion`: negatives for the best 3 faces, then reject the person.
- `confirm_auto_name` and `reject_auto_name`.
- Replace `match_against_known_people` and the "Auto-Match Known" button handler with this.
- Keep the user `knownPeopleMinConfidence` override if Rust has an equivalent setting (`src/settings_window/keywords_faces.rs`).
- **SwiftUI refs.** `Services/KnownPeopleGroupMatcher.swift`; VM 3262-3400, 3512-3535; `FaceData.swift:438-468`.
- **Rust insertion.** New `src/known_people_match.rs`; `src/faces.rs:1302` (remove or redirect); `src/app/mod.rs:2132` (`match_folder_against_known_people`); `src/app/faces_teams.rs:170-175`.
- **Deps.** F1, F3, F4 (gallery vectors; it works with migrated single-sample people). Negatives (F6) are optional at first.

### F6. Negative examples (M)
- **Build.**
  - `known_person_id_for_cluster` (link if the name matches, else by name).
  - `record_negative_examples(face_ids, person)`:
    - pre-assign ids and return refs for undo
    - build thumbnails on a background task
    - skip "forgotten" ids
  - `forget_negative_examples(refs)`.
  - `reject_faces` ("Not this person"): whole named group → unname and reject the person; partial → move to Unmatched with `note_rejected`.
  - `reject_candidates`.
  - Known People window: the `NegativeExamplesGridView` port. Header "Not <name>", "Remove All" with confirmation "Forget all N faces marked as not X?" / "Look-alikes may then be named X automatically again.", a 44 px grid, newest first, an × per cell, and a tooltip with source and date.
  - The matcher veto (F5).
- **SwiftUI refs.** VM 3410-3510, 6876-6886; `KnownPerson.swift:173-221`; `Views/Faces/NegativeExamplesGridView.swift`.
- **Rust insertion.** `src/faces.rs` (`KnownPeopleDatabase`), `src/app/mod.rs` (app-level ops), `src/app/known_people_window.rs`.
- **Deps.** F4, F3.

### F7. Gallery curator and outlier flags (S)
- **Build.** A pure port of `selectForEnrollment` (doubtful/confirmed filter, 0.60 outlier cut, farthest-point selection, at most 12) and `outlierEmbeddingIDs` (at least 4 samples, 0.62).
  - Use it in "Save to Known" / "Add to Known People", with `is_confirmed = face.confirmed_cluster_id == cluster` and `is_doubtful = doubts.contains(face)`.
  - Show outlier flags in the Known People window.
- **SwiftUI refs.** `Services/KnownPeopleGalleryCurator.swift:25-108`; VM 3682-3700.
- **Rust insertion.** New fns in `src/known_people_match.rs`; `src/app/mod.rs:2087-2130`.
- **Deps.** F4 (and F8 for `is_doubtful`; pass an empty set until then).

### F8. Match doubt evaluator (M, logic S)
- **Build.**
  - A pure port of `FaceMatchDoubtEvaluator.evaluate` (section 1.4), with `enum FaceMatchDoubt { WeakResemblance, CloserTo{name, cluster}, CouldBe(Vec<Candidate>) }` and `explanation()` strings verbatim.
  - App: `match_doubts: HashMap<u64, FaceMatchDoubt>`, recomputed on a background executor with a 250 ms debounce after `face_data_revision` changes. Discard if the revision changed.
  - UI: the orange "?" (13 px) at the bottom-right of each face tile, with tooltip "<explanation>\nRight-click if it's right." The tile grid comes from F9; until then, show it on Mode A tiles.
  - Context actions "This Match Is Right" / "These N Matches Are Right" → `confirm_matches`.
- **SwiftUI refs.** `Services/FaceMatchDoubtEvaluator.swift`; VM 1324-1362; `FaceGroupCardView.swift:175, 1255-1280`.
- **Rust insertion.** New `src/face_doubt.rs`; `src/app/mod.rs` (state + debounce task); `src/app/ui_faces.rs` (tile overlay).
- **Deps.** F1, F3.

### F9. Tile-based group card grid with focus model (L) — UX foundation
- **Build.** Replace or augment overview Mode B (`ui_faces.rs` ~1442-2330) with a Swift-like grid:
  - **Cards.** A waterfall (or column-balanced flex) of cards: a 40 px header (name / inline editor, count, number badge, yellow note badge) and up to 12 face tiles of 90 px with 6 px spacing, plus "Show all N". Unmatched is a synthetic card holding all unnamed, non-user-created singletons, always expanded.
  - **Selection.** Cross-card face selection (click, ⌘-click, ⇧-click) and arrow-key navigation across cards. The `preview_target_face` drives the priority strip.
  - **Active group border.** Accent 0.8, width 2, on the card of the selected face. Selection borders dim to 0.35 when the keyboard area is the queue.
  - **Context menus** per tile, exactly as in section 1.12. This includes **"Move to New Group and Name…"** (create, then open the new card's name editor; `pending_name_edit_cluster`) and "Not <name>" / "Not This Person".
  - **Group header menu**: Rename, Reset to Unnamed, Apply Name to Metadata, Add to Known People, Ungroup All, Delete Group Faces, Delete Group & Photos. The sports items come from the teams work.
  - **Keyboard** while the grid has focus (`face_keyboard_area = Faces`):
    - Return: rename the focused face's group
    - Delete / Backspace: **confirmation dialog** "Delete N Face(s)?" with the Swift text
    - ⌘G: new group
    - ⇧⌘G: new group and name it
    - 1–9 (no modifiers, not repeat): F13
    - Space: open the photo in the loupe
    - arrows: navigate
  - **Drag and drop** of faces and groups onto cards (move / merge). GPUI `on_drag` gets the cursor offset, so render the 64×64 drag preview translated so its centre sits on the cursor.
  - Keep the Rust extras: filter tabs, quality slider (map to Swift's sharpness slider 0.15–0.5 visibility), search, Hide.
- **SwiftUI refs.** `Views/Faces/FaceGroupCardView.swift`, `FaceGroupCollectionController.swift`, `FaceGroupCollectionView.swift`, `FaceGroupWaterfallLayout.swift`, `ExpandedFaceManagementView.swift:8-178, 2805-2832`.
- **Rust insertion.** `src/app/ui_faces.rs` (new `render_face_group_grid`, possibly a new file `src/app/ui_face_grid.rs` to keep `ui_faces.rs` manageable); `src/app/input.rs` (face-grid key routing near 1726 and 2173); `src/app/mod.rs` (new state: `face_keyboard_area`, `preview_target_face`, `pending_name_edit_cluster`, `confirming_face_deletion`, `expanded_cards`).
- **Deps.** F1 and F3. It can start in parallel with F2 and F4–F8.

### F10. Face review queue model and undo (L)
- **Build.**
  - Port `FaceReviewItem` (kinds, ids, `focus_face`, `alternatives`, `target_cluster`, `is_about_one_face`) and `all_face_review_items()` (ordering in section 1.8).
  - Port `face_review_items()` with the scope filter and its cached face set.
  - Port accept / reject / new person / alternative / naming (`FaceReviewNaming`, `name_face_review_item`, `name_or_merge`) exactly per the tables in 1.8.
  - Undo: `FaceReviewStep{summary, before: FaceDatabase clone, suggestions, merges, match map, revision_after, face_data_revision_after, negative_refs}`. Cap at 50. Valid only under the 4 guards. Undo restores state and forgets negatives.
  - "Lens": Rust has no lens model. Treat the face workspace as the "face" lens (merges included). The sports lens comes from the teams work and should then hide merges.
- **SwiftUI refs.** VM 6433-6928.
- **Rust insertion.** New `src/face_review.rs` (pure logic over `FaceDatabase`, doubts, suggestions and merges); `src/app/mod.rs` (state + step stack).
- **Deps.** F3, F5, F6, F8 (F2 for merge suggestions).

### F11. Review sidebar shell, shared with the jersey queue (M)
- **Build.** A reusable GPUI component (`render_review_queue_shell`), parameterised by title, subtitle, legend items and visibility:
  - Left-edge resize handle. Width 280–540 normally and 560–1400 expanded. Persist `face_review_sidebar_width` (340), the shared `review_queue_expanded_width` (760) and `review_queue_expanded`, plus `face_review_sidebar_collapsed` in workspace settings (`src/templates.rs` WorkspaceSettings ~2549).
  - Collapsed 30 px strip with icon and count.
  - Header: icon, title, subtitle, filter badge with hidden count, count capsule, expand button (X), hide button.
  - Last-step bar with green check, summary and **Undo**.
  - Empty texts.
  - List with active-card auto-scroll (centre, or top if taller).
  - Legend with `KeyCap` component (9 px; 13 px in the large layout).
  - ⌘Z handling (not while naming).
  - Keyboard-area tracking: focus in the queue sets `face_keyboard_area = Queue`; closing it calls `queue_did_close`.
  - The jersey queue reuses it with title "Review queue" / "nothing written until confirmed", its own width key (340) and its own legend.
- **SwiftUI refs.** `Views/Faces/FaceReviewSidebar.swift:13-396, 1142-1225`; `ExpandedFaceManagementView.swift:1038-1200`.
- **Rust insertion.** New `src/app/ui_review_queue.rs`; `src/app/ui_faces.rs` (right column); `src/app/input.rs` (queue key routing); `src/templates.rs` (settings keys).
- **Deps.** F10 for content. The shell itself can be built against a stub.
- **Coordinate with the teams work.** The jersey queue content and Match Setup button belong there; agree the shell API first.

### F12. Face review rows, naming field and keys (L)
- **Build.**
  - Compact and active cards with the exact titles, explanations, button labels and naming prompts (section 1.9).
  - Subject face (96 px compact active; 150 px large) and the `FacePhotoContext` image: the whole photo with a yellow subject box, dashed white boxes and name capsules on other faces, max height 420, in the large layout.
  - Face strips ("More from this group" plus comparison labels, at 0.32 scale), and Known People thumbnails from F4 samples (0.45 / 0.32).
  - Keys per the table in 1.9, including the 2/3 alternatives, `u`, `e`, `x`, and decide-and-advance to the same index.
  - Inline name field: Return commits, Escape or click-away cancels, no commit on blur. Suggestions: prioritized slots with codes (exact code hit on row 0), then dimmed assigned names, then other names (Person Shown list, structured names, Known People, folder groups). Reuse the Rust rename-suggestion code from Mode A (`ui_faces.rs` around 59-120) and `prioritized_folder_people()`.
  - Space / o opens the focus face in the loupe (`open_photo_by_filename_in_loupe`, `faces_teams.rs:741`).
- **SwiftUI refs.** `FaceReviewSidebar.swift:397-1140`.
- **Rust insertion.** `src/app/ui_review_queue.rs`, `src/app/ui_faces.rs`.
- **Deps.** F10, F11, F4 (thumbnails).

### F13. Priority strip and keyboard numbered naming (M)
- **Build.** The strip above the grid, per section 1.11:
  - 22 px target thumbnail
  - "Name this person (N faces):" / name + **Undo** (`last_quick_naming` → reset name) / "already named" / "Select a face to name its group:"
  - up to 20 slots with number badges, `@rosterTag`, an assigned check and dimming; disabled (0.45) unless the target is unnamed; help texts
  - "1–9 names it, then moves on · ↵ edits name"
  - Keys 1–9 in the grid: name the focused unnamed group (not Unmatched) with slot n, then scroll to and select the first face of the next unnamed group in sort order (wrapping). Return opens the name editor.
- Replace or augment the Mode A "Quick Name:" chips (`ui_faces.rs:762`). Slot numbering and `visible(limit:20)` must match `FolderPrioritizedSlot`. Check whether Rust's `merge_mission_and_roster_people` already numbers slots the Swift way; the teams/mission analyst may own `FolderPrioritizedSlot`.
- **SwiftUI refs.** `ExpandedFaceManagementView.swift:435-562`; `FaceGroupCollectionController.swift:611-647, 714-736`.
- **Rust insertion.** `src/app/ui_faces.rs`, `src/app/input.rs`, `src/app/browser.rs:514`.
- **Deps.** F9 (focus model), F3.

### F14. Reveal, scroll-to and review-target marking (M)
- **Build.**
  - `review_target: Option<ReviewTarget{Group{id, note}, NewGroup{name, face}, NewPlayer{name}}>` in app state, set by the focused queue item.
  - In the grid:
    - yellow 3 px border on the target card, plus a yellow note badge in the header
    - mark the Unmatched card when it holds the target face
    - a dashed yellow **NewGroup placeholder card** (dash ≈8/5, "New group" capsule, 90 px face) inserted alphabetically among named groups; `NewPlayer` comes from the teams work
  - `reveal_cluster(id)`:
    - scroll only if not fully visible (36 px bottom margin)
    - top-anchor tall cards
    - map singletons to Unmatched
    - 0.2 s animation if feasible
    - re-reveal within 1.5 s after data changes
    - skip the reveal while the grid has the keyboard
  - This needs a GPUI `ScrollHandle` on the grid with measured card bounds.
- **SwiftUI refs.** `ExpandedFaceManagementView.swift:58-108`; `FaceGroupCollectionController.swift:679-711`; `FaceGroupCardView.swift:600-615, 940-960`; `NewGroupCardItem.swift`.
- **Rust insertion.** `src/app/ui_faces.rs` / `ui_face_grid.rs`, `src/app/mod.rs`.
- **Deps.** F9, F11.
- **Coordinate.** The jersey plan feeds `NewGroup` / `NewPlayer` / notes.

### F15. Hover to show a face's surroundings (S–M)
- **Build.** On face-tile hover, show a popover to the right of the tile with `FaceContextHoverPreview`: the photo crop around the face (max 300×380) with a yellow face box. Timing:
  - 450 ms delay
  - immediate when moving from an open preview to another tile
  - closes on mouse-down, scroll, exit or edit

  Use GPUI `on_hover` plus a timer task, and `deferred(anchored())` for the popover. Cache the crops; reuse the preview/thumbnail caches and the avatar crop helper.
- Add the hint row text "Hover a face for more of the photo · double-click or Space to open it".
- The same image component serves the compact active review card's hover (width 480, `FacePhotoContext`).
- **SwiftUI refs.** `FaceGroupCardView.swift:~1040-1080`; `FaceReviewSidebar.swift:1021-1140`; `ExpandedFaceManagementView.swift:301`.
- **Rust insertion.** `src/app/ui_faces.rs`, `src/app/faces_teams.rs` (avatar crop helpers; read-only reuse).
- **Deps.** F9 for tiles. It can ship on Mode A tiles earlier.

### F16. Browser filters in the face toolbar and review scope (S–M)
- **Build.**
  - Show the star / colour-label capsule and the meta-filter menu in `ViewMode::Faces`: extend `show_shared_detail_filters` (`ui_chrome.rs:231`), or add a compact variant.
  - On any filter change, compute `review_photo_scope: Option<HashSet<String>>`. Set it to `has_active_filters()` (`browser.rs:1504`) ? the file names of `visible_indices()` (`browser.rs:1100`) : None. Bump `review_scope_version`.
  - Caveat: `filter_face_cluster` is itself a browser filter and is used as the initial cluster for `open_expanded_face_view`. Decide whether to exclude it from the scope.
  - The queue shows the filter badge and "N questions about other photos". `focus_face` prefers in-scope faces.
- **SwiftUI refs.** ContentView diff (`FaceReviewScopeKey`, compactFilterControls + editFilterMenu); VM 6841-6872; `FaceReviewSidebar.swift:1142-1160`.
- **Rust insertion.** `src/app/ui_chrome.rs:231, 531-720`; `src/app/browser.rs:1100, 1504`; `src/app/mod.rs` (scope state).
- **Deps.** F10 (consumer). The toolbar part is independent.

### F17. Clean feed shows the review queue's photo (S)
- **Build.**
  - `review_preview: Option<(PathBuf, &'static str /*owner*/)>` on `PhotoApp`, with `set_review_preview(path, owner)` (clearing is owner-checked).
  - `CleanFeedView::render` (`clean_feed.rs:56-110`) uses it before `primary_index`.
  - The face queue sets it on focus change ("faceReview") and clears it on close. The jersey queue uses "jerseyReview".
- **SwiftUI refs.** 622a36b8; `FaceReviewSidebar.swift:96-110`; `CleanFeedController.setReviewPreview`.
- **Rust insertion.** `src/app/clean_feed.rs`, `src/app/mod.rs`.
- **Deps.** None for the plumbing; F11 for the caller.

### F18. Compact face toolbar, count overlay, scan line and alerts (S–M)
- **Build.** Replace the text-button header (`ui_faces.rs:1548-1698`) with:
  - [lens picker if more than one lens] | **New Group** (+, disabled without selection) | **Sort** menu | **trash Delete N** (with the confirmation from F9) | spacer | **Match Setup** button (sports; owned by teams) | **More** (…): Rescan Faces (Force Full), Scan Jerseys Only, Scan Faces + Jerseys, Delete Face Data (confirmation with the Swift text), plus the Rust-only entries Auto-Match Known, Known People window, Apply All, Teams, Browser | **Close** (×).
  - Count overlay at the bottom-left of the grid: "N faces in M groups" plus "k faces selected".
  - Scan progress line: "Scanning faces (x/y) — you can name, merge, and organize groups while it runs." with Stop.
  - "Delete Group & Photos" alert with "Delete Faces Only" / "Move Photos to Trash".
- **SwiftUI refs.** `ExpandedFaceManagementView.swift:209-433, 680-835`.
- **Rust insertion.** `src/app/ui_faces.rs`.
- **Deps.** F9 (selection count).
- **Coordinate.** The Match Setup button and the jersey scan entries are with the teams work.

### F19. Full-screen / loupe naming polish (S)
- **Build.**
  - While naming from the review queue or the grid in the loupe, highlight only the face being named.
  - Anchor the name popover at the face box (trailing).
  - A number opened from its tile is highlighted (teams).
- **SwiftUI refs.** `FullScreenImageView` diff.
- **Rust insertion.** `src/app/ui_viewports.rs:115-500`.
- **Deps.** F12.

### F20. Tests (S, continuous)
Port the suites in 1.16 as Rust unit tests next to each pure module (F2, F5, F6, F7, F8, F10). Use planar unit vectors as in Swift.

---

## 4. Suggested implementation order and file touch map

| Phase | Items | Main Rust files touched | Parallel with sports/teams/Match Setup? |
|---|---|---|---|
| 1 | **F1** data model; **F4** Known People gallery (start now; it is the longest pole) | `src/faces.rs` (structs), `src/app/known_people_window.rs`, `src/app/ui_faces.rs` (KP centre only), `src/app/mod.rs` (KP helpers) | **Yes.** No teams files. |
| 2 | **F3** edit semantics + revisions; **F2** clustering parity | `src/faces.rs`, `src/app/mod.rs`, `src/app/faces_teams.rs` (scan-end block ~100-180 only), `src/templates.rs` (threshold default migration) | **Mostly.** F2 touches `faces_teams.rs` scan code; coordinate a small, isolated diff in that block. |
| 3 | **F8** doubt; **F5** KP matcher/plan; **F6** negatives; **F7** curator; **F20** tests | new `src/face_doubt.rs`, `src/known_people_match.rs`; `src/faces.rs`; `src/app/mod.rs`; `src/app/known_people_window.rs`; `src/app/faces_teams.rs:170-175` (replace `match_against_known_people` call) | **Yes** (one-line call-site change in `faces_teams.rs`). |
| 3 (parallel) | **F9** tile grid + focus model; **F17** clean feed plumbing; **F16** toolbar filter capsule part | `src/app/ui_faces.rs` (or new `src/app/ui_face_grid.rs`), `src/app/input.rs`, `src/app/mod.rs`, `src/app/clean_feed.rs`, `src/app/ui_chrome.rs`, `src/app/browser.rs` | **Yes** for F17/F16. F9 should leave hook points for number tiles and sports group-menu items, which the teams work fills in. |
| 4 | **F10** review queue model + undo; **F11** shared queue shell | new `src/face_review.rs`, new `src/app/ui_review_queue.rs`, `src/app/mod.rs`, `src/app/input.rs`, `src/templates.rs` (persisted widths) | **Coordinate F11.** Agree the shell API with whoever builds the jersey queue (same component, shared expanded width key). F10 is independent. |
| 5 | **F12** rows + naming; **F13** priority strip + 1–9; **F14** reveal/yellow marking/NewGroup placeholder; **F15** hover surroundings | `src/app/ui_review_queue.rs`, `src/app/ui_faces.rs`/`ui_face_grid.rs`, `src/app/input.rs`, `src/app/browser.rs:514` (slots) | F12/F15 **yes**. F13 shares `FolderPrioritizedSlot`/roster tags with the mission/teams side. F14's `NewGroup/NewPlayer` targets and notes are fed by the jersey plan, so build the face side first and let the teams work plug in. |
| 6 | **F18** compact toolbar + overlay + alerts; **F16** scope wiring into queue; **F19** loupe polish | `src/app/ui_faces.rs`, `src/app/ui_viewports.rs`, `src/app/mod.rs` | **Coordinate F18.** The Match Setup button and jersey scan menu entries are owned by teams. |

Critical path: F1 → F3 → (F5, F6, F8) → F10 → F11 → F12. F4 and F9 run alongside it.

Items that never touch `src/teams.rs`, `src/app/drawers/teams.rs` or `src/app/faces_teams.rs`, and so are fully parallel-safe: F1, F3, F4, F6, F7, F8, F10, F12, F15, F16, F17, F19, F20.

Items that touch `faces_teams.rs` (small, localized edits): F2 (scan-end sequence, removing the per-face KP join in `faces.rs` is separate) and F5 (call-site swap).

Items needing an agreed interface with the teams work: F9 (number tiles / sports menu hooks), F11 (shared shell, expanded width key), F13 (prioritized slots / roster tags), F14 (jersey plan → review target), F18 (Match Setup button, jersey scan entries).

### Risk notes for implementers
- **Distances.** Swift's formulas assume unit vectors (AuraFace output is L2-normalised; `src/face_models.rs:1395-1413`). Never compare against a re-normalised centroid where Swift uses `dot(v,sum)/n` (average linkage). The two are not interchangeable, and centroid cosine is always more permissive.
- **IDs.** Rust uses u64 cluster and face ids; Swift uses UUIDs. Keep u64. Sentinel ids are needed only for UI cards (Unmatched, NewGroup placeholder). Use an enum `CardId { Cluster(u64), Unmatched, NewGroupPlaceholder }` instead of magic numbers.
- **Async guards.** Every background result (doubts, KP matches, negative thumbnails) must be dropped if `face_data_revision` / `user_edit_revision` / the folder changed, as in Swift. Otherwise review items will point at stale clusters.
- **Recluster.** The current `recluster_unnamed` deletes all unnamed clusters. Once F1 lands, this silently destroys user decisions unless it is fixed in F2.
