# Data compatibility audit: SwiftUI 8fce56c6 ↔ Rust (c5d481c)

**Goal:** a transparent upgrade. Rust opens the SwiftUI user's data and continues where
they left off. Both apps should then be able to work on the same data one after the other.
RAW decode and the colour model may differ. Metadata, structural metadata and work in
progress may not.

**Method:**
- Code read of both repos.
- A read-only look at this machine's real data: both App Support dirs, the iCloud
  container, `~/Library/Preferences/aagedal.Aagedal-Photo-Agent.plist`, and hidden
  per-folder files under `~/Pictures`. Nothing was written. No secret values, bookmark
  contents or keychain data were read.
- Counts quoted below come from that data. They show what a real user has today.

**Out of scope:** areas owned by parallel streams get short entries only:
- faces → [gap-faces.md](gap-faces.md) (F*)
- sports → [gap-sports.md](gap-sports.md) (S*)
- Person Names / Lists → [gap-person-names.md](gap-person-names.md) (P*)
- metadata panel, caption, dictation and mentions → [gap-metadata.md](gap-metadata.md) (M*)

**Status legend** (used in every table):

| Status | Meaning |
|---|---|
| **=** identical | Same path and same schema. Rust reads and writes it compatibly. |
| **R** Rust reads only | Rust parses it but never writes it, or writes a lossy subset. |
| **≠** different format | Rust persists the same concept somewhere else, or in another schema. |
| **✗** missing in Rust | Rust neither reads nor writes it. |
| **⚠** destructive | Rust actively overwrites, deletes or shadows SwiftUI data. Sits on top of any status. |

Work items are numbered **D1…D27** (§3). Sizes are S (≤1 day), M (2–5 days), L (>1 week).

---

## 0. Summary

**Data the SwiftUI user has today on this machine:**

| Data | Amount on this machine |
|---|---|
| `.photo_metadata/<file>.meta.json` sidecars | 401 |
| XMP sidecars | 453, of which 406 have `crs:` develop settings and 39 have masks |
| `.photo_versions` version catalogs | 5 |
| `.photo_analysis` cases | 58 |
| Missions | 11 |
| Teams in iCloud | 13 |
| Known people in iCloud | 7 |
| Develop templates | 4 |
| Watermark assets | 3 |
| GGML Whisper models | 1.0 GB |
| GGUF description models | 4.6 GB |
| UserDefaults keys | about 200, about 60 of them mirrored to iCloud KVS |

Mixed use has already started:
- `~/Pictures/TestImages` holds both Rust `.face_data/faces.json` / `.apa_trash/` and SwiftUI `face_data.json`.
- 18 sidecars carry Rust's `apa:` namespace.
- 15 sidecars carry Rust's `ProcessVersion="11.0"`.

**P0: Rust destroys or hides SwiftUI data today:**

1. **`.photo_metadata/<file>.meta.json` is clobbered (D1).**
   - Where: `src/variable_provenance.rs:1526-1548`.
   - What breaks:
     - Rust overwrites SwiftUI's `MetadataSidecar` with `{schema_version, variable_provenance}`. That throws away pending (unsaved) metadata, edit history, the image metadata snapshot, the orientation draft and voice memo transcripts.
     - When provenance normalizes to `None`, Rust **deletes the file**. That happens for any template apply without variables (`src/app/batch_ops.rs:610,634,752`, `src/app/mod.rs:2507`).
     - It also reads `variable_provenance` (snake_case). SwiftUI writes `variableProvenance`, so Rust never sees SwiftUI provenance.
2. **`mission_context.json` has the same path but a snake_case schema (D2).**
   - Where: `src/planning.rs:969-1100`.
   - What breaks: SwiftUI writes camelCase keys and ISO-8601 dates. Rust reads only defaults, because every field has `serde(default)`. A Rust save rewrites the file in a schema SwiftUI cannot decode, so the folder's mission link is lost in both apps.
3. **`apa:*` shadows `crs:*` (D3).**
   - Where: `src/metadata/xmp.rs:504-508`.
   - What breaks:
     - If an XMP packet has *any* `apa:` edit property, Rust ignores `crs:` entirely.
     - SwiftUI keeps unknown namespaces when it writes (`XMPSidecarService.swift:217`), so after Rust edit → SwiftUI edit, Rust shows the stale Rust edit.
     - The next Rust save writes those stale values back over SwiftUI's `crs:`, and SwiftUI's develop work is lost.
4. **RAW+JPEG develop ownership (D4).**
   - SwiftUI rule: the stem `.xmp` is shared for descriptive fields, but its `crs:` belongs to the RAW. The JPEG keeps its develop settings embedded (`PhotoSidecarOwnership`).
   - Rust: it has no such rule. A JPEG inherits the RAW's develop settings on read, and a JPEG develop save writes over the RAW's `crs:`.
5. **Preferences sync reverts Rust's writes (D6).**
   - SwiftUI's `PreferencesSyncService.start()` copies iCloud KVS values into local defaults on every launch.
   - Any synced key Rust writes into the plist is silently reverted the next time SwiftUI starts. Rust cannot write KVS without the app's team ID and entitlement.
   - Rule until D6 lands: **Rust reads synced keys but does not write them.**

**Recommended architecture (§4):**
- One typed **settings bridge** (`src/swift_settings.rs`) on top of `swift_defaults`. It covers every key in §2.4, with SwiftUI's defaults and raw values.
- Shared Swift-Codable file modules: MetadataSidecar, CameraRawSettings, AtomicJSONDocumentStore, reservation lock.
- A per-item policy: **live share** for anything both apps touch (per-folder files, XMP, shared libraries, models, credentials). **Import on first run** only for Rust-only legacy state.
- `app_config_dir()` becomes a migration source and a home for Rust-only state.

---

## 1. Inventory

Owner = the SwiftUI service, or the parity stream for owned areas. Risk = what happens
under alternate use today.

### 1.1 App Support: `~/Library/Application Support/Aagedal Photo Agent/` (`app_paths::swift_app_support_dir()`)

| ID | Item | SwiftUI owner and schema | Rust today | Status | Alt-use risk | Work |
|---|---|---|---|---|---|---|
| A1 | `Lists/` (local; iCloud copy when `keywordLists.iCloudEnabled`) | Person Names stream | `structured_keywords.json`, `keyword_tree.json` | ≠ | Lists diverge | P* |
| A2 | `ListBackups/<list-key>/<ISO8601>[-UUID].txt` | KeywordListsBackupService; retention | none | ✗ | Low | D27 / P* |
| A3 | `KnownPeople/` (local copy; iCloud on here) | Faces stream; `people/<UUID>.json`, thumbnails, `<UUID>.deleted` tombstones | `known_people.json` | ≠ | Known people diverge | F* |
| A4 | `KnownPeopleUpgradeSources/<sha256(root)>/<embeddingID>.jpg` | Faces stream (embedding upgrades) | none | ✗ | Low | F* |
| A5 | `Teams/teams/<UUID>.json` + `.deleted` | Sports stream | `teams.json` | ≠ | Teams diverge | S* |
| A6 | `Templates/<UUID>.json`, `Templates/Develop/<UUID>.json` (iCloud on here; `templatesFolderBookmark` override) | TemplateStorageService, DevelopTemplateStorageService; schemaVersion 1; unknown keys preserved; TemplateTombstone | `templates.json`, `develop_templates.json` (flat, snake_case) | ≠ | Templates invisible across apps | D12 |
| A7 | `Watermarks/items/<UUID>/{image.png, meta.json}` | WatermarkStore; refdate dates | Per-photo `WatermarkLayer.image_path`; no library | ✗ | SwiftUI watermarks don't render in Rust | D10c |
| A8 | `IPTC/MediaTopics.json` `{vocabulary{concepts,release,roots}, checkedAt}` | IPTCMediaTopicsUpdateService | No vocabulary cache | ✗ | None (regenerable) | D27 |
| A9 | `DeadlineProfiles/profiles.json` + `.backup` | AtomicJSONDocumentStore, schema 2 | `deadline_profiles.json` (flat, snake_case) | ≠ | Profiles diverge | D19 |
| A10 | `DeliveryReceipts/receipts.json`, `BatchRenameRecipes/recipes.json` (absent here) | AtomicJSONDocumentStore | `delivery_receipts.json`, `rename_recipes.json` | ≠ | Low | D19 |
| A11 | `DevelopVersions/catalogs/*.versions.json` + `index.versions.json` (fallback; absent here) | DevelopVersionCatalogRepository | none | ✗ | Versions lost (see F6) | D11 |
| A12 | `AnalysisCases/{cases,folder-maps}` + `index.analysis.json` (fallback; absent here) | AnalysisCaseRepository | `analysis_notes.json`, `analysis_annotations.json` | ≠ | Analysis work diverges | D23 |
| A13 | `Automation/` (`Operations/operations.json` `{payload, sha256}` + `operations.lock` / `owner-<UUID>.lock`, `TeamImports/<UUID>.json` + `.decision`, DevelopAdmissions, DevelopBatches, FaceScanReceipts, VoiceTranscriptionPlans, review-request dirs) | MCP helper and MCPServerCore | Own `operations.json`, `iptc_patch_plans.json`, `workflow_plans.json` (`src/mcp.rs`) | ≠ | Queues separate; no corruption | D25 |
| A14 | `C2PATrust/{official-c2pa-trust-anchors.pem, interim-*}` | C2PA trust store | Not read | ✗ | Low (verification only) | D14 |
| A15 | `Certificates/signing_cert.pem` (0600; empty here) + keychain key | C2PASigningConfigurationPersistence | `c2pa_signing.json` + `c2pa_credentials/` | ≠ | User re-imports certificate | D14 |
| A16 | `Cache/cie_background_WxH.png` | Regenerable | n/a | n/a | None | n/a |
| A17 | `Components/AuraFace/current/AuraFaceR100.mlmodelc` + `pinned-revision.json` | Faces (CoreML) | ONNX models in `app_config_dir()/models` | ✗ (format) | None; can't share CoreML | F* |
| A18 | `AIMaskModels/{BiRefNetLite,SkySeg}/Compiled/*.mlmodelc` (empty here) | AIMaskModelStore (CoreML, sha-pinned) | ONNX in `models/` | ✗ (format) | None | n/a |
| A19 | `SAM2Models/{Downloads,Compiled}` + `revision.txt` (absent here) | SAM2ModelStore (CoreML) | none | ✗ (format) | None | n/a |
| A20 | **`WhisperModels/ggml-<id>.bin`** (small, nb-small, base = 1.0 GB here) | WhisperModelDownloadService | Looks in `app_config_dir()/models` and 4 third-party dirs, **not here** | ✗ | Re-download of 1 GB; "no model" UX | **D8** |
| A21 | **`DescriptionModels/*.gguf`** (2 models, 4.6 GB here) | DescriptionAssistantDownloadModel | `shared_description_model_locations` omits it | ✗ | Re-download of 4.6 GB | **D8** |
| A22 | `Develop Backups/<folder> <hash>/<IMG>.xmp` + xattr source | PrimaryDevelopBackup (failed-save recovery) | none | ✗ | Low | D27 |
| A23 | `Delivery Workflows/<run>/plan.json` + manifest, `DeliveryStaging/` | DeadlineDeliveryExecutionModel | none | ✗ | Low (transient) | D27 |

### 1.2 Secondary dir: `~/Library/Application Support/AagedalPhotoAgent/` (`swift_secondary_support_dir()`)

| ID | Item | SwiftUI owner and schema | Rust today | Status | Alt-use risk | Work |
|---|---|---|---|---|---|---|
| B1 | `mission_plans.json` (11 missions, 3 quick presets here) | MissionPlanStore; `{schemaVersion 1, missions[PlannedMission], quickPresets[]}`; prettyPrinted, sortedKeys, iso8601; folder flock; unreadable file backed up | `missions.json` in `app_config_dir()` (`PlannedMission{id String, date, start_minute…}`) | ≠ | All missions missing in Rust; Rust missions invisible to SwiftUI | **D15** |
| B2 | `WebDownloads/` (Python bridge runtime; empty) | WebDownloadRuntimeService | `web_import_history.json` | n/a | None | n/a |

### 1.3 iCloud container: `~/Library/Mobile Documents/iCloud~aagedal~Aagedal-Photo-Agent/Documents/` (`icloud_documents_dir()`, `SharedLibrary::dir()`)

| ID | Item | Owner | Rust today | Status | Work |
|---|---|---|---|---|---|
| C1 | `KnownPeople/people/<UUID>.json` (7) + 2 `.deleted` + `KnownPeople.backup-embv2-<date>/` | Faces | `known_people.json` | ≠ | F* |
| C2 | `Lists/{approved/keywords.txt, structured/{keywords.txt, library.json, personShown.txt}}` | Person Names | Own files | ≠ | P* |
| C3 | `Teams/teams/<UUID>.json` (13) + 2 `.deleted` | Sports | `teams.json` | ≠ | S* |
| C4 | `Templates/<UUID>.json` (1), `Templates/Develop/<UUID>.json` (4) | Templates | Own files | ≠ | D12 |
| C5 | `Watermarks/items/…` | Watermarks | none | ✗ | D10c |

Conventions for all of C1–C5:
- Access goes through `NSFileCoordinator` (`CloudCoordinatedIO`).
- Files that are not downloaded yet show up as `.name.icloud` placeholders.
- A delete writes a tombstone `<UUID>.deleted` = `{"deletedAt": <refdate Double>, "id": "<UUID>"}`.

Rust's own iCloud sync (`src/device_sync.rs`, `~/Library/Mobile Documents/com~apple~CloudDocs/AagedalPhotoAgentSync`) does **not exist** on this machine. → D26.

### 1.4 Per-folder hidden files

| ID | Item | SwiftUI | Rust today | Status | Alt-use risk | Work |
|---|---|---|---|---|---|---|
| F1 | `.photo_metadata/<filename>.meta.json` (401 here) | MetadataSidecarService (schema below) | Overwrites with `{schema_version, variable_provenance}`, or deletes | ≠ **⚠** | **Loss of pending metadata, history, transcripts** | **D1** |
| F2 | `.photo_metadata/mission_context.json` | MissionPlanStore `FolderMissionContext` (camelCase, iso8601) | Same path, snake_case, i64 dates | ≠ **⚠** | Mission link lost in both apps | **D2** |
| F3 | Voice memo transcript: `voiceMemoTranscript` inside F1 (6 files here) | MetadataSidecar | Reads `.photo_metadata/<file>.metadata.json` (wrong name, `src/metadata/mod.rs:401-411`); writes `<file>.voice_memo.json` / `<stem>.transcript.txt` | ≠ | Transcripts invisible in Rust | D16 / M14 |
| F4 | `.face_data/face_data.json` + `thumbnails/<UUID>.jpg` | Faces (folder flock) | `.face_data/faces.json` (both exist in TestImages) | ≠ | Face work diverges | F* |
| F5 | `.face_data/match_roster.json` | Sports (MatchRosterService) | `.photo_metadata/match_setup.json` | ≠ | Roster diverges | S* |
| F6 | `.photo_versions/catalogs/<sha256>.versions.json` + `.backup` (5 here) | DevelopVersionCatalogRepository, AtomicJSONDocumentStore | Versions in `apa:VersionsJson` inside XMP | ✗ | Named versions invisible in Rust | **D11** |
| F7 | `.photo_analysis/cases/<UUID>.analysis.json` + `.backup` (58), `folder-map.analysis.json` | AnalysisCaseRepository | Config-dir notes and annotations | ≠ | Analysis invisible | D23 |
| F8 | `<import root>/.aagedal_import_ledger.jsonl` | ImportLedger (O_APPEND JSONL) | `.apa_ingest_fingerprints.json` (different hash) | ≠ | Re-import of already imported cards | D17 |
| F9 | `.Rejected/` (reject move) and system Trash (delete) | RejectMoveService (moves `.meta.json` and `.xmp` along) | `.apa_trash/` (moves `.xmp` and `.edits.json` only) | ≠ | Trashed files are invisible to SwiftUI; orphaned `.meta.json` | D18 |
| F10 | none (SwiftUI uses defaults `ftpUploadHistory`) | | `.apa_uploaded.json` (non-atomic) | ≠ | Low | D24 |
| F11 | none | | Legacy `<photo>.edits.json` (read fallback) | Rust-only | None | n/a |
| F12 | `.photo_metadata/*.meta.json.corrupt.<ISO>` (seen here) | Quarantine for unreadable sidecars | Ignored | n/a | None; Rust should copy the quarantine rule | D1 |

### 1.5 XMP (embedded and sidecar): details in §2.6

| ID | Item | Status | Alt-use risk | Work |
|---|---|---|---|---|
| X1 | Sidecar name `IMG.xmp` (Rust also reads `IMG.ARW.xmp`; 34 such here, all from darktable) | = (write); R (extra read) | Rust may pick up a darktable sidecar SwiftUI ignores | D4 |
| X2 | Read precedence: sidecar over embedded | = (descriptive) | none | n/a |
| X3 | RAW+JPEG develop ownership | ✗ **⚠** | JPEG inherits or overwrites RAW develop | **D4** |
| X4 | Write mode preset (simple / professional / custom / historyOnly) | ✗ (hard-coded ≈ professional) | Rust ignores the user's choice | D13 |
| X5 | Descriptive namespaces (dc, photoshop, Iptc4xmpCore/Ext, xmpRights, plus, exif, tiff) | = | none found | n/a |
| X6 | `apa:*` vs `crs:*` precedence | ≠ **⚠** | Stale Rust edit wins over newer SwiftUI edit | **D3** |
| X7 | `crs:` global scalars (exposure, tone, presence, sharpness) | = | none | n/a |
| X8 | White balance: Rust writes Incremental only; leaves `crs:Temperature`/`Tint`/`WhiteBalance` stale | ≠ | Rust RAW WB edits invisible to SwiftUI and ACR | D9 / M16 |
| X9 | Crop: ACR un-rotated corners vs upright rect, plus angle | ≠ | Rotated crops land wrong | D9 |
| X10 | HSL: SwiftUI 7 channels (incl. SkinTone), hue −25…25; Rust 8 channels, hue −100…100 | ≠ | Hue shifts 4× off; SkinTone dropped | D9 |
| X11 | Tone curves: SwiftUI full point list; Rust samples 5 points | R (lossy) | Curves flatten after a Rust save | D9 |
| X12 | `aaphoto:` density, film, highlight reconstruction | R (read) / ≠ (Rust writes `apa:`) | Stale `aaphoto:` values win in SwiftUI | D9 |
| X13 | `crs:MaskGroupBasedCorrections` (39 files here), incl. `aaphoto:AIMask*` | ✗ (kept as opaque bytes) | Masks not rendered or editable; go stale | D10 |
| X14 | `aaphoto:WatermarkLayers`, `LayerOrder`, `GlobalLayerIndex`, `Anonymizer*`, `EmbeddedRedactionsReviewed` | ✗ (kept as opaque bytes) | Watermarks and anonymizer missing in Rust | D10 |
| X15 | HDR: `HDREditMode`, `HDRMaxValue`, SDR* | R (partial) | SDR settings dropped | D9 |
| X16 | `crs:Version`/`ProcessVersion`: SwiftUI 15.4, Rust writes 16.0/11.0 | ≠ | PV 11 = Lightroom 2012-era rendering in ACR | D9 |

### 1.6 UserDefaults, keychain and other state: details in §2.4, §2.5 and §2.7

| ID | Item | Status | Work |
|---|---|---|---|
| U1–U17 | About 200 keys in 17 groups (§2.4) | Mostly ≠ or ✗; a few partial | D6, D7, D20–D22 |
| K1 | Keychain `Aagedal Photo Agent` / `ftpConnection-<UUID>` | ✗ (Rust stores plaintext passwords in `upload_destinations.json`) | D14 |
| K2 | Keychain `Aagedal Photo Agent` / `c2pa_private_key` | ✗ (Rust uses PEM paths) | D14 |
| O1 | Cross-process locks (`aagedal-photo-agent-reservations-<uid>/<sha256>.lock`) | ✗ (Rust lock is in-process only) | D5 |

---

## 2. Area details

### 2.1 App Support conventions (applies to §1.1–§1.3)

**Swift Codable on disk.** A Rust module `swift_codable.rs` should provide these helpers:
- **Dates.** Two encodings are in use:
  - **refdate**: a Double of seconds since 2001-01-01 (Unix = refdate + 978307200). Used by Watermarks `meta.json`, MediaTopics `checkedAt`, Teams, KnownPeople, `.deleted` tombstones, and defaults Data blobs (`activityHistory`, `inlineMentionMemory`, `ftpUploadHistory`).
  - **ISO-8601**: used by MetadataSidecar, `mission_plans.json`, `mission_context.json`, AtomicJSONDocumentStore files and template bundle exports.
  - Readers must accept both. Writers must emit whatever the owning store uses.
- **UUIDs** are uppercase strings. **Data** is base64. **URL** is an absolute `file://` string.
- **Enums with associated values** encode as `{"case":{"_0":…}}`.
- Most stores use `.prettyPrinted, .sortedKeys`. Rust writers should match, so diffs stay small and iCloud conflict copies stay readable.

**AtomicJSONDocumentStore.** Used by DeadlineProfiles, DeliveryReceipts, BatchRenameRecipes,
AnalysisCases and DevelopVersions.
- Envelope: a top-level `schemaVersion`. A file with a **newer** schema opens read-only.
- Write sequence:
  1. Write a staging file in the same directory.
  2. `fsync` it.
  3. Copy the current primary to `<file>.backup` (the last good primary).
  4. `replaceItemAt`.
  5. `fsync` the parent directory.
- If the primary is unreadable, read `<file>.backup`.
- Rust needs one generic `atomic_json_store.rs` that matches this protocol (D19). D11 and D23 reuse it.

**Libraries in iCloud** (KnownPeople, Lists, Teams, Templates, Watermarks):
- Each library's `<lib>.iCloudEnabled` key decides between the container and App Support. All five are `true` here.
- `app_paths::SharedLibrary::dir()` already does this selection.
- Rust must:
  1. Skip `.icloud` placeholders, or trigger their download with `NSFileManager startDownloadingUbiquitousItem`, through objc2.
  2. Write with atomic replace in the same directory.
  3. Write `<UUID>.deleted` tombstones on delete.
  4. Honour tombstones on read.

`NSFileCoordinator` isn't strictly needed for a non-sandboxed writer that uses atomic rename. A coordinated write through objc2 is the safer M-sized follow-up if conflict copies show up.

**Models (A17–A21).**
- Only GGML (Whisper) and GGUF (description) models can be shared. Rust should **discover and reuse** them, and **download new ones into the SwiftUI folders**, so neither app downloads twice (D8).
- CoreML `.mlmodelc` packages (AuraFace, BiRefNet, SkySeg, SAM2) cannot be used by Rust's ONNX runtime. Rust keeps its own ONNX models in `app_config_dir()/models`. That costs disk space but carries no data risk.

### 2.2 MetadataSidecar: `.photo_metadata/<filename>.meta.json` (F1, D1)

SwiftUI spec (`Models/MetadataSidecar.swift`, `Services/MetadataSidecarService.swift`):

- **Path:** `<folder>/.photo_metadata/<full filename>.meta.json`. The legacy name is `<basename>.meta.json` (read fallback only).
- **Keys** seen in the real data, all files:
  - `sourceFile` (an ownership check against the photo's file name)
  - `lastModified` (ISO-8601)
  - `pendingChanges` (Bool)
  - `metadata` (IPTCMetadata)
  - `imageMetadataSnapshot`
  - `history[]` (≤20)
  - optional `schemaVersion` and `version` (both 1; 107 legacy files have only `version`, 15 have only `schemaVersion`)
  - optional `orientationDraft`, `variableProvenance`, `voiceMemoTranscript`
- **`metadata`** uses IPTCMetadata camelCase keys: `title`, `description`, `keywords`, `personShown`, `creators`, `locationsShown`, `mediaTopics`, `rating`, `label`, `latitude`, `longitude`, `jobId`, `captureDate`, …
  - It may also hold `cameraRaw` (CameraRawSettings) and `exifOrientation`.
  - No real file had `cameraRaw` here, but the schema allows it.
- **`history[]`** entries: `{eventID?, timestamp, fieldID?, fieldName, oldValue?, newValue, valueStorage?}`. Legacy entries are just `{fieldName, newValue, timestamp}`.
- **`variableProvenance`** = `MetadataVariableProvenance{schemaVersion, fields{key: {lastResolvedText, spans[]}}, historySnapshots[]}`.
  - Span fields: `id`, `location`, `length` (NSRange **UTF-16** units), `variableToken`, `prefix`, `suffix`, `hasCustomAffixes`, `resolvedValue`, `renderedText`, `sourceCoordinate?`, `templateName?`, `resolvedAt` (ISO-8601).
- **Meaning of `pendingChanges = true`:** `metadata` holds edits not yet written to the image. Write mode `historyOnly` always works this way, and so does any save that was deferred or failed. **This file is the only copy of that work.**
- **Writes:** encoder `.prettyPrinted, .sortedKeys`, `.iso8601`; atomic write; taken under the photo reservation lock (§2.8).
- **Unreadable files** are renamed to `.meta.json.corrupt.<ISO>`. Several exist here.

Rust today (`src/variable_provenance.rs:1500-1548`):
- Envelope `PhotoMetaSidecarEnvelope{schema_version, variable_provenance}` with snake_case keys.
- The inner structs are also snake_case (`schema_version`, `history_snapshots`, `last_resolved_text`, `variable_token`, `resolved_at_unix`).
- Offsets are UTF-8 bytes.
- Writes go to `.json.tmp` + rename, but **replace the whole file**. `None` → `remove_file`.
- Readers: `load_photo_provenance` only. Nothing in Rust reads `metadata`, `pendingChanges` or `history`.

→ **D1** in §3.

### 2.3 Planning: `mission_plans.json` and `mission_context.json` (B1, F2; D2, D15)

**`FolderMissionContext`, as written by SwiftUI:**
- Real file keys: `schemaVersion`, `missionID`, `missionTitle`, `scheduledStart`, `scheduledEnd`, `prioritizedPeople`, `shootNotes`, `linkedAt`, `updatedAt`. Optional: `contact`, `contacts`.
- Dates are ISO-8601.

**Rust's version (`src/planning.rs:969`):**
- Keys: `schema_version`, `mission_id`, `mission_title`, `prioritized_people`, `shoot_notes`, `contact`, `contacts`, `linked_at` (i64), `updated_at` (i64).
- It has no `scheduledStart`/`End`.
- It writes to `.photo_metadata/mission_context.json`. Legacy read: `.face_data/mission_context.json`.

**`mission_plans.json`:**
- Shape: `{schemaVersion:1, missions:[…], quickPresets:[{colorHex, durationMinutes, id, keywords, matchMode, shootNotes, title}]}`.
- `PlannedMission` fields: `schemaVersion`, `id` (UUID), `title`, `startDate`, `endDate` (ISO-8601), `colorHex`, `metadata` (IPTCMetadata), `includeGPS`, `prioritizedPeople`, `matchConfiguration`, `shootNotes`, `contacts`, `linkedFolderPaths`, optional `linkedFolderBookmarks`, `createdAt`, `updatedAt`.
- Rust instead keeps `missions.json` in `app_config_dir()` in its own shape (`id` String, `date`, `start_minute`, …).

### 2.4 UserDefaults (`aagedal.Aagedal-Photo-Agent`; `swift_defaults.rs`)

**Sync column:**
- **P** = portable: in `PreferencesSyncService.syncedKeys`, mirrored to iCloud KVS while `preferences.iCloudEnabled` (true here).
- **L** = device-local by design.
- **C** = cloud bookkeeping only.

**Rust column:** the nearest existing Rust setting, where one exists.

**Status:** as defined in the legend. "none" means no Rust setting has that meaning (checked by grepping `src/`).

Data-typed keys hold JSON-encoded `Data` (`swift_defaults::json()`). Plist dict and array keys are native plist values.

#### U1. Browser and session

| Key | Type / shape | Default | Sync | Rust equivalent | Status |
|---|---|---|---|---|---|
| `favoriteFolders` | Data JSON `[{id, url, name, bookmarkData?}]` | `[]` | L | `favorites.json` | ≠ |
| `recentFolders` | Data JSON (same shape) | `[]` | L | sidebar recents (`ui_sidebars.rs`), not persisted the same way | ≠ |
| `browserPaneSession.v1` | Data JSON `{version 1, panes[{id, folderURL, bookmarkData}], primaryPaneID, activePaneID, root: group\|split{axis, children, fractions}}` | none | L | `WorkspaceSettings.open_tabs` / `active_tab_index` / `last_dir` | ≠ |
| `lastSessionImagePath.v1` | String path | none | L | `last_selected_photo_path` | ≠ |
| `thumbnailScale` | Double 0.5…2.0 | 1.0 | L | `thumb_card_width` (pixels) | ≠ (unit) |
| `thumbnailSortOrder` / `thumbnailSortReversed` | String enum `Name\|Date Created\|Date Modified\|Date Added\|Rating\|Label\|File Type\|Similarity\|Manual` / Bool | `Name` / false | P | `sort_field` / `sort_ascending` | ≠ |
| `browserFileVisibility` (legacy `showAllFiles`) | `photos\|media\|all` | `photos` | P | none | ✗ |
| `browserAlwaysShowSubfolders` | Bool | false | P | `browser_always_show_subfolders` | ≠ (same meaning, other store) |
| `showOriginalThumbnails` | Bool | false | P | none | ✗ |
| `previewMode` | still in `syncedKeys`, but no reader at 8fce56c6 (the caption preview is `@State`) | — | P | n/a | ignore |
| `browserGridLayoutMode` (`justified`), `browserColorLabelStyle` (`bar`), `browserStarRatingStyle` (`stars`) | enums | as shown | L | `browser_proportional_rows`, `thumb_color_border`, `thumb_compact_stars` | ≠ |
| `lastPrimaryWorkspaceTab` | `Planning\|Organize\|Develop\|Review\|Deliver\|Analysis` | `Organize` | L | `last_primary_workspace_tab` | ≠ |
| `metadataPanelWidth`, `faceReviewSidebarWidth` (340), `reviewQueueExpandedWidth` (760), `sportsReviewSidebarWidth`, `userResizableHeight.metadata.*`, `fullScreenHideOverlays`, `fullScreenShortcutsCollapsed`, `gpsLocationCollapsed`, `faceReviewSidebarCollapsed`, `teamsListGroupBySport`, `analysisNearestNeighborScaling`, `analysisRegionCloseUpsColumns` | UI geometry and state | various | L | partial (`show_inspector_*`, panel widths) | ≠; low value |
| `whatsNew.seenRelease` | String (`"3.0"` here) | none | L | `whats_new_seen_version` | ≠ |

#### U2. Develop UI and RAW

| Key | Type | Default | Sync | Rust | Status |
|---|---|---|---|---|---|
| `rawDecodeProfile` | `camera\|linear` | `camera` | P | `default_raw_decode_profile` | ≠ |
| `rawDecoderVersionPreference` | enum | `auto` | P | none (decoder differs by design) | n/a |
| `rawRenderAsHDR` | Bool | false | P | per-photo `hdr_enabled` only | ✗ |
| `defaultEditDestination` | `internalEditor\|…` | `internalEditor` | P | none | ✗ |
| `hiddenDevelopSliders` | `[DevelopSlider]` raw values (`saturation, vibrance, density, hsl, contrast, highlights, shadows, whites, blacks, toneCurve, sharpness, clarity, dehaze, filmGrain, filmGrainCoarseness, halation, bloom, vignette, edgeBlur, anonymizer`) | `[]` | P | `hidden_develop_sliders` | ≠ (store; names need mapping) |
| `developSectionOrder` | `[color, exposure, detail, toneCurve, hsl, anonymizer, filmEmulation]` | as listed | P | `develop_section_order` | ≠ |
| `developSidebarScopes` / `developSidebarScopeOrder` | CSV of `waveform, vectorscope, parade, chromaticity` | `"waveform,vectorscope"` / `"waveform,vectorscope,parade,chromaticity"` | L | `develop_expanded_scopes` / `develop_scope_order` | ≠ |
| `scopesExpanded` | Bool | true | L | none | ✗ |
| `develop.aiMaskEngine` | `vision\|sam21` | `vision` (`sam21` here) | L | n/a (Rust ONNX) | n/a |
| `cleanFeedComparisonLayout` (secondary-display feed), `cleanFeedDisplayID` | `sideBySide\|stacked\|wipe` / display ID | — | L | none | ✗ |

#### U3. Metadata write policy (D13)

| Key | Type | Default | Sync | Rust | Status |
|---|---|---|---|---|---|
| `metadataWritePreset` | `simple\|professional\|custom` | `professional` (when absent) | P | hard-coded ≈ professional | ✗ |
| `metadataWriteModeNonC2PA` | `historyOnly\|writeToFile\|writeToXMPSidecar\|writeToFileAndXMPSidecar` | `writeToFile` | P | none | ✗ |
| `metadataWriteModeC2PA` | same | `writeToXMPSidecar` | P | "force embed" toggle only | ✗ |
| `metadataWriteModeRaw` | same (never embeds) | `writeToXMPSidecar` | P | always sidecar | = (in effect) |
| `metadataWriteMode` | legacy single mode, read as fallback by `custom` | — | L | none | ✗ |

#### U4. Metadata panel, fields and validation

| Key | Type | Default | Sync | Rust | Status |
|---|---|---|---|---|---|
| `iptcMetadataFieldOrder` | `[fieldID]` (32 here) | built-in order | P | `metadata_field_order` | ≠ |
| `hiddenIPTCMetadataFields` | `[fieldID]` (22 here) | `[]` | P | `show_inspector_*` flags (partial) | ≠ |
| `metadataFields.absentHiddenFieldsPolicy` | enum | — | L | none | ✗ |
| `hiddenStructuredEditorialSections` | `[creatorContactInfo\|locationsCreated\|locationsShown]` | `[]` | P | none | ✗ |
| `metadataRequirementLevels` | Data JSON `{fieldID: optional\|warnOnEmpty\|require}` | `{}` | P | `metadata_field_requirements` | ≠ |
| `metadataMinimumLengths` | Data JSON `{description, title}` | `{}` | P | `headline_min_len` / `description_min_len` (headline ≠ title) | ≠ |
| `multiSelectKeywordsMode`, `multiSelectPersonShownMode` | `MultiSelectFieldMode` `overwrite\|add` | `add` | P | none (always add) | ✗ |
| `addJobIdToKeywords` | Bool | false | P | none | ✗ |
| `gpsCoordinateDisplayFormat` | `DD\|DMS…` | `DD` | L | GPS format setting (`app/types.rs`) | ≠ |
| `reverseGeocodeLanguage` | String (`nb` here) | system | L | none | ✗ |
| `showMetadataVariableProvenance` | Bool | false | L | none | ✗ |
| `iptcMediaTopicsAutomaticUpdates` | Bool | true | L | none | ✗ |

#### U5. Variables, captions and mentions (owner: metadata stream; brief)

`variableListSeparators` (Data JSON, P) ↔ `variable_list_separators.json`;
`variableAffixRules` (Data JSON `[{id, variableToken, prefix, suffix, isEnabled}]`, P) ↔
`variable_affix_rules.json`; `captionNameList.directionPhrase` / `.conjunction` (P);
`inlineMentionMemory` (Data JSON `[{normalizedValue, kind, count, lastUsed refdate, prefix}]`, L)
↔ `inline_mention_memory.json`; `caption.codeReplacement.configuration` /
`.sourceBookmark` (L) ↔ `code_replacements.json`; `creatorInitials` ↔ `user_initials`;
`importProcessVariables` / `ftpProcessVariablesBeforeUpload` (default true) ↔
`process_variables_on_import` / `process_variables_before_upload`;
`structuredPersonShown.categoriesAsKeywords` / `.categoryLanguage` /
`.sportCategoryPaths` (plist dict `{sport: [path]}`) (P) ↔
`structured_person_shown_categories_as_keywords` and `structured_person_shown.json`.
All are **≠**. Values carry across directly once the bridge exists (D7). See M5, M7 and M11.

#### U6. Faces and Known People (owner: faces stream; brief)

`faceMinConfidence` (0.7, P), `faceMinFaceSize` (50, P), `faceMinQuality` (P),
`faceTiledDetection` (false, P) ↔ `face_tiled_detection`, `faceCleanupPolicy`
(`never|7days|30days`, P), `knownPeopleMinConfidence` (P) ↔ `face_similarity_threshold`
(different scale), `knownPeople.embeddingVersion` (3), `.iCloudConsentVersion` (2, L),
`.disclosureAcknowledgedVersion` (3), `.retainUpgradeSources`, `.iCloudGenerationID`,
legacy `faceRecognitionMode`, `knownPeopleMode`, `visionClusteringThreshold`,
`face.thresholdCosineMigratedV2/V3`. Status ≠ / ✗. See F*.

#### U7. Export (D22)

| Keys | Values | Default | Sync | Rust |
|---|---|---|---|---|
| `exportFormatSDR` | `jpeg, png, tiff, heic, avif, avifFFmpeg, jxl` | `jpeg` | P | `ExportPreset.format` + `bit_depth` |
| `exportFormatHDR` | `jpegGainMap, heic10bit, avif10bit, avifFFmpeg10bit, jxl, tiff16bit, png16bit` | `jxl` | P | same; deadline delivery renders native HDR sources as `jpegGainMap` (macOS) or `tiff16bit` (`src/hdr_delivery.rs`) |
| `exportQuality{SDR,HDR}` | Double 0…1 | 0.92 (HDR 0.97 here) | P | `jpeg_quality` (60…100) |
| `exportResolutionLimit` | `original, pixels6000, pixels4000, pixels3000, pixels2048, pixels1600` | `original` | P | `max_long_edge` |
| `exportColorGamut{SDR,HDR}` | `sRGB, displayP3, rec2020, adobeRGB` | SDR sRGB, HDR displayP3 | P | `color_space` |
| `exportTIFFCompression` | e.g. `lzw` | `lzw` | P | none |
| `exportEditVersionsMode` | e.g. `allVersions` | `allVersions` | P | `edit_versions_mode` |
| `exportLocationMode` | `askOnSave, specificFolder, sameAsOriginal, customSubfolder, formatSubfolder` | `formatSubfolder` | L | `location_mode` (`AskEachTime, BesideOriginals, FormatSubfolder, …`) |
| `exportCustomSubfolderName` | String | `Exports` | L | `custom_subfolder_name` |
| export folder bookmark, `rawArchiveLocationMode` (`workFolderArchive`) and its bookmark | bookmark / enum | — | L | `specific_folder_path` / none |

Status: **≠** (one Rust preset object vs flat SwiftUI keys). Map them 1:1 with an "SwiftUI
defaults" pseudo-preset (D22).

#### U8. Import (D22)

`importVerificationMode`, `importBackupVerifyAfterWrite`, `importFileTypeFilter`
(`RAW Only|JPEG Only|Both`), `importConflictPolicy` (`skipExisting|renameWithSuffix|overwrite`),
`importCreateSubFolders`, `importSortByDate`, `importGroupByYear`, `importDateFolderGrouping`
(`none|year|month`), `importSkipPreviouslyImported`, `importSplitShootsIntoSubfolders`,
`importAutoDraftMode` (`off|fast|advanced`), `importAutoFaceScan`, `importProcessVariables`.
All are P. The source, destination and backup bookmarks are L.

Rust has `IngestConfig` (`src/ingest.rs:30`): `subfolder_pattern`, `skip_duplicates`,
`verify_checksum`, `scan_faces_after_import`, `auto_draft_after_import`, … Status **≠**.
The legacy `importedPhotoFingerprints` (1546 entries `name|size|mtime`) is no longer read by
SwiftUI. Ignore it (F8 covers the ledger).

#### U9. FTP / upload (D14, D24)

- `ftpConnections`: Data JSON `[FTPConnection{id, name, host, port, username, remotePath, useSFTP, useTLS, allowInsecureHostVerification, firstUploadAcknowledgedSecurity{protocolKind sftp|explicitFTPS|ftp, verificationEnabled}, serverRefusesRename, serverRefusesTemporaryName, renameRefusalCount, lastRenameRefusalFileName}]`. L. **No password; that lives in the keychain (K1).**
- `ftpUploadHistory`: Data JSON `{entries (max 3)[{id, serverName, startedAt, completedAt, fileCount, totalBytes, files[{fileName, filePath, fileSize, modifiedDate}], didRenderJPEG}]}`. L.
- `ftpAlwaysRenderRAW`: default true.
- Rust: `upload_destinations.json` with a **plaintext password** or a `$ENV` reference. Status **≠**.

#### U10. C2PA (D14)

`c2paDefaultAuthor` (P) is the only portable key. Certificate path and trust settings are L.
Rust uses `c2pa_signing.json` instead. Status **≠**.

#### U11. Voice memos and description assistant (owner: metadata stream for dictation)

- `voiceMemo.*`: provider `appleSpeech|…`, `whisper.downloadableModel` (`nb-small` here), language (`no`), `useGPU`; plus FFmpegWhisperSetupModel keys. Rust equivalents: `transcription_settings.json` / `whisper_*`. Status ≠. See M14.
- `descriptionAssistantProvider` (`localModel|appleFoundationModels`), `descriptionAssistantModelBookmark`, `descriptionAssistantPresets.v1` (Data JSON `{custom[{id, name, prompt}], selectedID}`), language `Bokmål|Nynorsk|English`. Rust equivalent: `vlm_settings.json`. Status ≠.
- The model *files* are covered by D8.

#### U12. Approved lists (owner: Person Names stream for list content)

`approvedList.<field>.{enabled, bookmark, mode (suggest|warn|strict), allowStructuredBypass,
remoteURL, refreshInterval, lastRefreshed}`, `approvedList.keywords.authorityHistory`,
`keywordLists.migratedVersion` (1), `keywordLists.migrationCompletedKeys`,
`keywordLists.deliberatelyCleared`, the quick-list and structured-keyword bookmarks (L).
Rust: `approved_keywords_mode` / `approved_keywords`. Status ≠. See P*.

#### U13. Keyboard shortcuts (D21)

- `keyboardShortcutProfile.v1`: Data JSON `{schemaVersion 3, activePresetName, current{command: [chord]}, presets}`. Legacy schemas 1 and 2 still decode. L.
- `captionAdvanceShortcuts.v1`.
- Rust: `shortcuts.json` with its own command IDs. Status **≠**. A command-ID map is needed.

#### U14. Sync and library flags (device-local by design)

`preferences.iCloudEnabled`, `keywordLists.iCloudEnabled`, `knownPeople.iCloudEnabled`,
`teams.iCloudEnabled`, `templates.iCloudEnabled`, `watermarks.iCloudEnabled` (all true here),
`preferencesSync.deviceID`, `preferencesSync.lastPushTime` (L), `preferencesSync.lastWriter`
(C, KVS only). Rust reads the library flags through `SharedLibrary::icloud_defaults_key()`.
That works today, but nothing consumes it yet.

#### U15. MCP automation (D25)

`automation.mcp.authorization.v1`: Data JSON `{schemaVersion, isEnabled, roots,
authorizationRevision, allowsTeamCreation, allowsPlanningMutations}`. L. Rust's MCP keeps
its own config. Status ≠.

#### U16. Activity history

`activityHistory`: Data JSON `[{id, title, kind, date refdate, totalCount, successCount,
files, verificationEnabled, verificationFailures, wasCancelled}]`. L. Rust: none. Status ✗.
Low value; import it read-only into an activity view if one exists.

#### U17. Legacy and ignore

- No longer used by SwiftUI: `faceRecognitionMode`, `knownPeopleMode`, `visionClusteringThreshold`, `browserPaneLayout`, `browserPaneSplitFraction`, `updateAvailable`, `updateLastChecked`, `updateLatestVersion`, `importedPhotoFingerprints`, `showAllFiles`.
- Owned by Apple or Sparkle: `NSWindow Frame *`, `SU*`, `NSNavPanel*`.
- **Rust must never write any of these.**

#### 2.4.1 The preferences-sync hazard (D6)

How `PreferencesSyncService` works:
- On launch, and on KVS change notifications, it writes cloud values into
  `UserDefaults.standard` for every synced key.
- It pushes to KVS only from its own `didChange` observation of SwiftUI writes.

What happens when Rust writes a synced key into the plist with CFPreferences:
1. SwiftUI is not running, so nothing pushes the value.
2. On SwiftUI's next launch, the KVS value overwrites Rust's value.
3. If SwiftUI *is* running, `UserDefaults` may observe the external change and push it. That behaviour is undefined and should not be relied on.

Rust cannot talk to KVS: `NSUbiquitousKeyValueStore` needs the app's team-prefixed
`com.apple.developer.ubiquity-kvstore-identifier` entitlement and the same signing team.

### 2.5 Keychain (K1, K2; D14)

SwiftUI (`Services/KeychainService.swift`):
- Generic-password items, `kSecAttrService = "Aagedal Photo Agent"`.
- Accessibility `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, in the legacy file-based login keychain (no access group).
- Accounts:
  - `ftpConnection-<UUID uppercase>`: the password for `ftpConnections[id]` (`FTPConnection.keychainKey`).
  - `c2pa_private_key`: the PEM text of the signing key. Its certificate is at `App Support/Certificates/signing_cert.pem` (0600).

Rust today:
- FTP: `UploadDestination.password` in plaintext in `upload_destinations.json`, or `$ENV`.
- C2PA: PEM file paths in `c2pa_signing.json`, plus copies in `c2pa_credentials/`.
- No keychain use. `security-framework` is already in `Cargo.lock`, through a transitive dependency.

**Recommendation (D14):**
- Make `security-framework` a direct dependency.
- Read and write the **same service and account names** with
  `security_framework::passwords::{get_generic_password, set_generic_password}`.
- The first Rust read of a SwiftUI-created item shows the macOS ACL prompt ("Rust app wants
  to use…"). The user picks *Always Allow* once per item. That's acceptable and needs no
  shared signing.
- Items Rust creates should get an ACL that trusts both apps, so SwiftUI isn't prompted.
  The simplest route is to create them with no explicit ACL and accept one prompt per app.
- Do not move to the data-protection keychain or an access group. SwiftUI would no longer
  find the items.
- Migration:
  1. On first run, move plaintext passwords from `upload_destinations.json` into the
     keychain under `ftpConnection-<UUID>`.
  2. Upsert the connection into `ftpConnections` (defaults), so both apps see one list.
  3. Strip `password` from the Rust JSON, but keep `$ENV` references.
- Linux and Windows builds keep the file or env fallback (the `keyring` crate is an option there).

### 2.6 XMP: namespaces, sidecars, precedence, write modes, develop mapping

**Namespaces:**
- Shared: `dc`, `photoshop`, `Iptc4xmpCore`, `Iptc4xmpExt`, `xmpRights`, `plus`, `xmp`, `xmpMM`,
  `exif`, `exifEX`, `tiff`, `aux`, `crs` (`http://ns.adobe.com/camera-raw-settings/1.0/`).
- SwiftUI app-private: `http://aagedal.me/ns/photo/1.0/`.
  - The code calls it `aaphoto`, but **real files serialize it as `ns1`** (ImageIO-chosen prefix).
  - Rust resolves by URI (`NS_AAPHOTO`, `src/metadata/xmp.rs:29`), which is correct. Never match on the prefix.
- Rust-only: `apa` = `https://aagedal.me/ns/photo-agent/1.0/`. SwiftUI keeps it on write (merge),
  but never updates it.

**Sidecar naming:**
- SwiftUI: only `IMG.xmp`.
- Rust writes `IMG.xmp`. It reads `IMG.xmp`, then falls back to `IMG.ARW.xmp`. All 34
  double-extension files here are darktable's.
- Keep the fallback read-only. Never write `IMG.ARW.xmp`.

**Read precedence:** sidecar over embedded for descriptive fields in both apps (**=**). Since
the 2026-12-31 follow-ups (§5) Rust also matches SwiftUI's details:
- A sidecar with a descriptive record replaces the embedded descriptive fields as a whole.
- A develop-only sidecar only fills gaps.
- A photo newer than its sidecar, with different descriptive fields, keeps the embedded
  record (`fileNewerConflict`).
- EXIF supplies only Artist, Copyright and GPS latitude/longitude.

**Develop ownership (D4):** `PhotoSidecarOwnership`:
- In a RAW+JPEG pair (same stem), `IMG.xmp` is shared for descriptive fields, but its
  `crs:` and `aaphoto:` develop block belongs to the RAW.
- The JPEG never reads develop settings from it. The JPEG stores develop settings in its
  embedded XMP.
- Develop Backups name the paired JPEG's backup `<fullname>.xmp`.
- Rust (`src/metadata/mod.rs:62-200`) reads `IMG.xmp` for any photo with that stem.

**Write modes (D13):**

| Preset | RAW | C2PA-signed file | Other |
|---|---|---|---|
| `simple` | sidecar | embedded | embedded |
| `professional` (default) | sidecar | sidecar | embedded |
| `custom` | `metadataWriteModeRaw` | `metadataWriteModeC2PA` | `metadataWriteModeNonC2PA` |

- `historyOnly` writes nothing to the image. It stores the metadata in F1 with `pendingChanges: true`.
- `writeToFileAndXMPSidecar` writes both.
- Rust hard-codes:
  - RAW → sidecar.
  - C2PA → sidecar unless force-embed is chosen.
  - JPEG, PNG, TIFF and WebP → embedded.
  - JXL, HEIC and AVIF → sidecar.
- Under `professional` that matches for JPEG, PNG and TIFF. JXL, HEIC and AVIF differ: SwiftUI's policy says embed, wherever its writer supports the format. Check the per-format writer support when porting.

**Develop parameter map:** SwiftUI `CameraRawSettings` (`Models/IPTCMetadata.swift`, encoded
by `XMPDataBuilder.applyCameraRaw`) → Rust `EditSettings` (`src/edits.rs:1627`):

| SwiftUI property | XMP | Rust field | Status / gap |
|---|---|---|---|
| version / processVersion | `crs:Version` / `ProcessVersion` = 15.4 | writes 16.0 / **11.0** | ≠: write 15.4 (D9) |
| exposure2012 | `crs:Exposure2012` (2 decimals) | `exposure` | = |
| contrast/highlights/shadows/whites/blacks 2012 | `crs:*2012` | same names | = |
| saturation, vibrance, sharpness, clarity2012, dehaze | `crs:*` | same | = |
| whiteBalance + temperature (K) + tint | `crs:WhiteBalance`, `Temperature`, `Tint` | read via mired → `temperature` | R. Rust never writes it and leaves stale values. SwiftUI and ACR use absolute values for RAW (D9 / M16) |
| incrementalTemperature / incrementalTint | `crs:Incremental*` | `temperature` / `tint` | = (non-RAW) |
| globalDensity | `aaphoto:GlobalDensity` | `density` | R. Rust writes `apa:Density` but leaves `aaphoto:` stale (D9) |
| highlightReconstruction | `aaphoto:HighlightReconstruction` | `highlight_recovery`? | ✗: not parsed (D9) |
| rawDecodeProfile | `aaphoto:RAWDecodeProfile` (`linear\|camera`; legacy `flat\|native`) | `raw_decode_profile` | = (managed both ways) |
| hsl[Red, Yellow, Green, Aqua, Blue, Magenta, SkinTone] × hue/sat/lum | `crs:{Hue,Saturation,Luminance}Adjustment<Color>`; **hue −25…25 (±7.5°)** | `hsl[8]` Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta; hue clamped −100…100 | ≠: SkinTone dropped; Orange/Purple unknown to SwiftUI; hue scale mismatch (D9) |
| toneCurve master/R/G/B | `crs:ToneCurvePV2012[Red\|Green\|Blue]` Seq `"x, y"` 0–255, `ToneCurveName2012=Custom` | `tone_curve[5]` (+r/g/b) | R (lossy): resampled to 5 points (D9) |
| crop {upright rect} + angle | `crs:CropTop/Left/Bottom/Right` in **ACR un-rotated corner convention** (aspect-aware `encodedForACR`) + `CropAngle`, `HasCrop`, `CropConstrainToWarp=0`, `CropConstrainToUnitSquare=1` | `crop{x,y,w,h}` + `straighten_degrees` | ≠: Rust reads and writes the edges as an axis-aligned rect. Right only when angle = 0 (D9) |
| hdrEditMode, hdrMaxValue | `crs:HDREditMode`, `HDRMaxValue` | `hdr_enabled`, `hdr_headroom_stops` | = |
| sdrBrightness/Contrast/Clarity/Highlights/Shadows/Whites/Blend | `crs:SDR*` | none | ✗: preserved; edits go stale (D9) |
| film: grain, coarseness, halation, bloom, vignette, edgeBlur | `aaphoto:Film*` ("%.1f") | `grain_*`, `halation`, `bloom`, `vignette_*`, `edge_blur` | R. Rust writes `apa:` + `crs:PostCropVignette*`/`Grain*`, so `aaphoto:` goes stale (D9) |
| masks: CircularGradient, Gradient, Paint (Aggregate/Dabs), AISelection | `crs:MaskGroupBasedCorrections` → `crs:CorrectionMasks`, `Local*`; `aaphoto:AIMask{PNG,Width,Height,Orientation,Target,BlackPoint,WhitePoint,BlurRadius,Prompts,Box,Size,Version}`, `ColorTransformMode`, `LUTName`, `LUTData`, `LinkedMaskID`, `LumRange*`, `FullFrame`; `AlreadyApplied=False`, `CompatibleVersion=234881024`; unknown corrections kept verbatim | `layers: Vec<MaskLayer{id u64, kind Brush\|Radial\|Linear\|Box\|AiMask\|Global\|Lut}>` in `apa:LayersJson` | ✗: kept as opaque bytes only (D10b) |
| watermark layers | `aaphoto:WatermarkLayers` struct array `{ID, Name, Enabled, AssetID, CenterX, CenterY, SizeDimension, SizeUnit, SizeValue, MarginUnit, MarginValue, Opacity}` → Watermarks library asset | `watermarks: Vec<WatermarkLayer{id u64, text, image_path, position, opacity, scale}>` in `apa:WatermarksJson` | ✗ (D10c) |
| anonymizer | `aaphoto:Anonymizer{Amount, BlackOut, Blur, BlurAfterMosaic, BlurRadius, CellNoise, ColorNoise, Desaturate, Distortion, DistortionAmount, DistortionScale, FrostAmount, FrostColor, FrostedGlass, Mosaic, MosaicShape, MosaicSize, Seed}` (global and per mask) | `redactions` (different model) | ✗ (D10d) |
| layer order | `aaphoto:LayerOrder` Seq `global \| mask:<UUID> \| watermark:<UUID>`, `GlobalLayerIndex` | Vec order | ✗ (D10e) |
| embeddedRedactionsReviewed | `aaphoto:EmbeddedRedactionsReviewed` | none | ✗ (preserved) |
| (Rust only) split toning, NR, B&W, flip, rotation quarter turns, versions | `crs:SplitToning*`, `LuminanceSmoothing`, `ColorNoiseReduction`, `ConvertToGrayscale`; `apa:FlipH/V`, `RotationQuarterTurns`, `VersionsJson`, `DefaultVersionId`, `Redactions` | Rust fields | SwiftUI ignores them. `crs:` keys survive SwiftUI merges, `apa:` survives but goes stale |

**Descriptive extras SwiftUI writes:** GPS as decimal `"%.6f"`, and Orientation in both `tiff:` and
`exif:`. Not audited in depth here. Add a fixture test when doing D9.

### 2.7 Other persisted state

- **Develop versions (F6, A11; D11).**
  - Path: `.photo_versions/catalogs/<SourceImageRevision.sha256>.versions.json`, where the sha256 is of the image bytes.
  - Shape: `{schemaVersion 1, source{byteCount, canonicalURL, contentModificationDate, exifOrientation, fileResourceIdentifier, filenameAtCreation, hashCompletedAt, sha256}, createdAt, updatedAt, activeVersionID?, defaultVersionID?, versions[{id, name, createdAt, updatedAt, createdByAppVersion, createdByAppBuild, snapshot{settingsSchemaVersion, settings: CameraRawSettings JSON (camelCase: exposure2012, globalDensity, crop, hdrEditMode, whiteBalance, …), dependencyManifest[{kind watermark|lut|aiMask|preservedCorrection, identifier, sha256, isEmbedded}]}, notes?}]}`.
  - Fallback store: `App Support/DevelopVersions/catalogs` + `index.versions.json`.
  - Rust keeps `apa:VersionsJson` inside the XMP instead.
- **Analysis (F7, A12; D23).**
  - Case file keys: `analyzerRuns`, `annotations`, `createdAt`, `createdByAppBuild`, `displayPreference`, `id`, `mapState`, `observations`, `schemaVersion`, `source`, `timestampEvidence`, `title`, `updatedAt`, `workspaceMode`.
  - Rust's analysis notes and annotations live in config-dir JSON instead.
- **Import ledger (F8; D17).**
  - Line format: `{v:1, name, size, captureDate?, quickHash, destination (relative), importedAt, destinationSize?, destinationQuickHash?, finished?}`, one line per copy, appended with O_APPEND.
  - `quickHash` = SHA-256 over `size` (u64 LE), then for each offset `offset` (u64 LE) + 64 KiB. Offsets are `[0, (size−64K)/2, size−64K]` when size > 192 KiB, else one read of the whole file at offset 0. Output is lowercase hex.
  - Rust: `.apa_ingest_fingerprints.json` with SHA-256 over `len_le` + first 64 KiB + last 64 KiB. The hash is different, so neither app recognises the other's imports.
- **Trash and reject (F9; D18).**
  - SwiftUI "Delete" uses the system Trash (`FileManager.trashItem`). "Reject" moves the file into `.Rejected/` together with its `.meta.json` and `.xmp`.
  - Rust's `.apa_trash/` is a private folder that SwiftUI shows nothing of. It also leaves `.photo_metadata/<file>.meta.json` orphaned.
- **Shortcuts, favorites and sessions:** U1 and U13.
- **Upload history:** U9 vs `.apa_uploaded.json` (F10).
- **Reverse-geocode cache:** Rust `reverse_geocode_cache.json`. SwiftUI caches lookups in memory only (`ImportPlaceLookupCache`). No conflict.

### 2.8 Locking and atomic writes (O1; D5)

SwiftUI's cross-process protocol is `MCPProcessReservation` in `MCPServerCore.swift`. Both the
app and the MCP helper use it.

- **Directory:** `$(confstr(_CS_DARWIN_USER_TEMP_DIR))/aagedal-photo-agent-reservations-<uid>/`, mode 0700.
- **Lock file:** `<lowercase sha256 hex of key>.lock`, held with `flock(LOCK_NB)` and retried.
- **Keys:**
  - `folder:<path>`
  - `photo:<path without extension>`, so RAW+JPEG share one lock
  - `managed-keyword-list:<path>`
  - `keyword-settings:<id>`
- **Path canonicalization:** resolve symlinks and standardize, then NFC precomposed, then POSIX lowercase.
- **`acquirePhoto`** takes the `folder:` lock `LOCK_SH` plus the `photo:` lock `LOCK_EX`. Folder-wide writers (`face_data.json`, `mission_context.json`, `mission_plans.json`) take `folder:` `LOCK_EX`.
- **Users:**
  - FaceDataStorageService
  - TemplateStorageService
  - MissionPlanStore
  - MetadataSidecarService
  - MCPTeamLibrary
  - BatchRename
  - PrimaryDevelopWriteService
  - VariableMetadataWriteService
  - DevelopTemplateViewModel
- **Other lock files:** `Automation/Operations/operations.lock` + `owner-<UUID>.lock`, `plans.lock` for patch plans, `review.owner.lock`.
- **Rust:** `with_photo_io_lock` (`src/metadata/mod.rs:38`) is an in-process mutex map, so it does not exclude SwiftUI or its MCP helper.

---

## 3. Work items (prioritized)

Each item lists its size, the Rust files to touch and a migration note.

### P0: stop destroying SwiftUI data

**D1. MetadataSidecar: merge, never clobber (P0, S/M)**
- Add `src/metadata_sidecar.rs`:
  - A serde model of SwiftUI's `MetadataSidecar` with `#[serde(rename_all = "camelCase")]`.
  - Known fields typed. Everything else in `#[serde(flatten)] extra: serde_json::Map`.
  - Both `schemaVersion` and `version` kept and written.
  - A `modify(photo, |sidecar| …)` helper that does read → mutate → atomic write (temp in the same dir + rename) under the D5 photo lock.
- Rewrite `load_photo_provenance` / `save_photo_provenance` on top of it:
  - Store `variableProvenance` in camelCase, matching Swift's `MetadataVariableProvenance`: offsets in **UTF-16 units** at the persistence boundary, `resolvedAt` as ISO-8601.
  - `None` removes only the key, and deletes the file only if Rust created it and it holds nothing else.
- Also read legacy Rust snake_case `variable_provenance` envelopes and rewrite them (TestImages may contain some).
- When the file is unreadable, copy SwiftUI's quarantine rule (`.meta.json.corrupt.<ISO>`) instead of overwriting.
- Files: `src/variable_provenance.rs` (:1500-1548, offset conversion), `src/app/batch_ops.rs`, `src/app/mod.rs` (call sites), new `src/metadata_sidecar.rs`.
- **Tests:**
  - Round-trip a fixture with `history`, `pendingChanges`, `imageMetadataSnapshot` and `voiceMemoTranscript`, and assert byte-equivalent JSON for untouched keys.
  - A template apply with no variables must not delete the file.

**D2. FolderMissionContext in camelCase (P0, S)**
- `#[serde(rename_all = "camelCase")]`, plus `missionID` / `missionTitle` renames (Swift's `ID` casing).
- Add `scheduledStart` / `scheduledEnd`. Dates as ISO-8601 (serde with `time` or `chrono` RFC 3339), with an alias reader for Rust's legacy i64 snake_case files.
- Preserve unknown keys (flatten). Take the `folder:` lock (D5).
- Files: `src/planning.rs:960-1100` and its callers.
- Migration: reading either schema and writing camelCase heals files Rust already wrote.

**D3. End `apa:` shadowing (P0, S/M)**
- Make `crs:` + `aaphoto:` the source of truth for every parameter both apps understand. `apa:` only fills Rust-only fields: split toning, NR, B&W, flip and rotation, redactions, versions until D11, layers and watermarks until D10.
- On read, apply `apa:` first and then overlay `crs:`/`aaphoto:` for shared fields. On write, stop emitting `apa:` for shared fields, or emit them only as a mirror.
- Also write `apa:CrsDigest`, a hash of the shared values Rust wrote. On read, a digest mismatch means another app edited the file, so Rust-only `apa:` fields that conflict (e.g. layers vs a new `MaskGroupBasedCorrections`) get flagged instead of silently winning.
- Files: `src/metadata/xmp.rs` (:504-508 precedence, `apply_apa_scalar` :1063, writer :2150-2360).

**D4. RAW+JPEG develop ownership (P0, M)**
- Port `PhotoSidecarOwnership`:
  - Descriptive fields: shared stem `.xmp`, as today.
  - Develop on a JPEG/HEIC/PNG/TIFF whose stem has a RAW sibling in the folder: read from embedded XMP only, and write to embedded XMP only (or to a backup `<fullname>.xmp` if embedding fails, as Develop Backups do).
  - Never touch the shared sidecar's `crs:`/`aaphoto:` from the JPEG.
- Use SwiftUI's RAW extension list.
- The decision must not depend on Rust's `pair_raw_jpeg` UI toggle. It is a file-ownership rule.
- Files: `src/metadata/mod.rs` (:62-340), `src/metadata/xmp.rs` (write with `manage_edits=false` for shared sidecar from JPEG), `src/edits.rs` (save path), `src/app/editor.rs`.

**D6. Preferences-sync policy (P0 rule now, S; M with the SwiftUI patch)**
- **Now:** the settings bridge (D7) treats every key in `syncedKeys` as **read-only in Rust** while `preferences.iCloudEnabled` is true. Rust-side changes go into Rust's own store, layered on top of the bridge, and the UI says "Synced from Photo Agent (SwiftUI); edit there or disable iCloud preference sync".
- **Later (cross-repo, S in SwiftUI):** add an external-writer handshake to `PreferencesSyncService.start()`:
  - Rust writes `preferencesSync.externalWrites` = `{key: refdate}` into the plist with the value.
  - Before pulling from KVS, SwiftUI pushes those keys if their stamp is newer than `lastPushTime`.
  - Then lift Rust's read-only rule.
- The alternative of signing the Rust app with the same team and the KVS entitlement (L) is only worth it if Rust ships as a notarized macOS app under the same team.
- Files: new `src/swift_settings.rs` (sync-class table), `src/swift_defaults.rs` (no change).

### P1: continue where the user left off

**D5. Cross-process reservation lock (P1, M)**
- Add `src/reservation_lock.rs`, a byte-for-byte port of `MCPProcessReservation`:
  - Temp dir from `libc::confstr(_CS_DARWIN_USER_TEMP_DIR)`.
  - Key canonicalization: `std::fs::canonicalize`, then `unicode-normalization` NFC, then lowercase.
  - sha256 file name, `flock` with LOCK_NB retry and timeout.
  - RAII guards for `photo`, `folder`, `keyword-settings`, `managed-keyword-list`.
- Back `with_photo_io_lock` with it, so it takes the process lock and keeps the in-process mutex.
- Use it in D1, D2, D15, face and team writers (tell F* / S*), template writes and batch rename.
- Non-macOS: same scheme under `std::env::temp_dir()`.
- Files: `src/metadata/mod.rs:31-48`, `src/planning.rs`, `src/faces.rs`, `src/teams.rs`, `src/templates.rs`, rename code.
- Test: a fixture key → expected file name, cross-checked against Swift's unit test vectors.

**D7. Settings bridge (P1, M)**
- Add `src/swift_settings.rs` with:
  - Typed accessors for every key in §2.4. Key strings come from `UserDefaultsKeys.swift`.
  - SwiftUI defaults, enum raw values, and sync class P / L / C.
  - JSON-Data decoding through `swift_defaults::json()`.
- `WorkspaceSettings` fields with a SwiftUI equivalent (U1–U8) become **live reads** from the bridge, falling back to `settings.json` when the key is absent or the app runs off-macOS.
- Writes:
  - L keys: written through.
  - P keys: follow D6.
- Rust-only UI state stays in `settings.json`.
- First-run import goes the other way: when a SwiftUI key is absent but Rust has a value, write it into defaults (L keys) or keep it Rust-local (P keys).
- Files: new `src/swift_settings.rs`, `src/templates.rs` (`WorkspaceSettings` load and save), settings windows.

**D8. Reuse downloaded models (P1, S)**
- Add `app_paths::swift_model_dir(kind)` → `swift_app_support_dir()/WhisperModels` or `/DescriptionModels`.
- Put these **first** in `shared_whisper_model_locations` (`src/voice_memo.rs:527`) and `shared_description_model_locations` (`src/ai_assist.rs:670-725`), labelled "Photo Agent (SwiftUI)".
- Default the Whisper model to the one named by `voiceMemo.whisper.downloadableModel` (`ggml-<id>.bin`).
- New downloads go into those SwiftUI folders. Keep `app_config_dir()/models` for ONNX only.
- Saves 5.6 GB of re-downloads on this machine.

**D9. Develop XMP write fidelity (P1, M)**
- **White balance:**
  - RAW: write absolute `crs:Temperature`/`Tint` + `WhiteBalance=Custom`, computed from as-shot Kelvin.
  - Until as-shot is available, **remove** stale absolute values when Rust changes WB on RAW.
  - Non-RAW: keep Incremental values.
  - Raises M16's interop part to P1.
- **ProcessVersion/Version:** write `15.4`. Keep reading 11.0 files.
- **Crop:**
  - Port `encodedForACR` / `decodedFromACR`: ACR edges are in the un-rotated frame, and the conversion needs the image aspect.
  - Write `CropConstrainToWarp=0` and `CropConstrainToUnitSquare=1`.
  - Until then, refuse to rewrite a crop with angle ≠ 0 that Rust didn't change.
- **HSL:**
  - Map SwiftUI's 7 channels to Rust's 8: Orange and Purple are Rust-only, SkinTone is SwiftUI-only. Add a SkinTone channel, or keep it as an opaque value to write back.
  - Convert hue with ×4 / ÷4 between SwiftUI's −25…25 scale and Rust's −100…100 at the XMP boundary. Check Rust's renderer degrees per unit against SwiftUI's ±7.5°.
- **Tone curve:** keep the full point list (Vec of points) and resample only for the UI.
- **`aaphoto:`:** manage `GlobalDensity`, `HighlightReconstruction` and `Film*` in `aaphoto:` (write the same keys) instead of only `apa:`.
- **SDR:** parse and keep `crs:SDR*` and write them back.
- Files: `src/metadata/xmp.rs` (:106-205 finalize, :794+ aaphoto, :1306-1570 crs, :1584-1800 managed sets, :2150-2360 writer), `src/edits.rs` (HSL, tone curve, crop).

**D10. SwiftUI-only develop features (P1 → P2; split)**

| Item | Size | Scope |
|---|---|---|
| **D10a** detect and protect | S | When a photo has `MaskGroupBasedCorrections`, `WatermarkLayers`, `Anonymizer*` or `LayerOrder`, show "Contains Photo Agent (SwiftUI) masks / watermarks / anonymizer that this app can't render yet". Keep them byte-identical on save (already done for non-export saves). Exports warn, or block, because Rust renders without them. |
| **D10b** masks | L | Parse `crs:MaskGroupBasedCorrections` (CircularGradient → Radial, Gradient → Linear, Paint/Aggregate dabs → Brush, AISelection + `aaphoto:AIMaskPNG` → AiMask with embedded PNG). `Local*` adjustments go to MaskLayer adjustments. LUT and LumRange too. Write back in the same encoding, with `PreservedMaskCorrection` pass-through for unknown corrections. Needs `MaskLayer.id` as a UUID string (today u64). |
| **D10c** watermarks | M | Read the Watermarks library (`SharedLibrary::Watermarks`, `items/<UUID>/meta.json` + `image.png`). Parse `aaphoto:WatermarkLayers`. Add `WatermarkLayer{asset_id, center, size{dimension, unit, value}, margin{unit, value}}`. Write back. |
| **D10d** anonymizer | M | Port the `Anonymizer*` parameter set, global and per mask, to Rust's redaction renderer, or keep it as preserved data with a "not rendered" badge. |
| **D10e** layer order | S | `aaphoto:LayerOrder` / `GlobalLayerIndex` ↔ Rust layer Vec order. |

**D11. Develop version catalogs (P1, M)**
- Read `.photo_versions/catalogs/<sha256>.versions.json` (+ `.backup`, + App Support fallback and `index.versions.json`). The catalog is named by the full-file SHA-256, and Rust already has `sha256_file` (`src/ingest.rs:926`). Cache the hash per (path, size, mtime), as SwiftUI's `SourceImageRevision` does.
- Convert `snapshot.settings` (CameraRawSettings JSON) to `EditSettings`, using the D12 `camera_raw_settings.rs` model.
- Write with the AtomicJSONDocumentStore protocol (D19 module).
- Stop treating `apa:VersionsJson` as primary. Keep reading it for Rust-made versions, and migrate them into a catalog the first time a photo opens.
- Files: new `src/develop_versions.rs`, `src/edits.rs` (versions), `src/metadata/xmp.rs`.

**D12. Templates: shared library (P1, M)**
- Metadata templates:
  - Read and write `SharedLibrary::Templates.dir()` (the `templatesFolderBookmark` override is L and needs bookmark resolution; when it is set, read the `url` stored next to it, or ignore it while iCloud is on, as SwiftUI does).
  - Format: `<UUID>.json` `{schemaVersion 1, id, name, templateType "Full"|"Per Field" (legacy presetType), fields[{id, fieldKey, templateValue, variableAffixes?}], shortcutSlot, processInstantly}`.
  - Preserve unknown keys (`TemplateJSONPreservation`). Delete with a tombstone.
- Develop templates: `Templates/Develop/<UUID>.json` `{schemaVersion, id, name, settings: CameraRawSettings (crop upright), shortcutSlot, includesCrop}`.
- Add `src/camera_raw_settings.rs`, a serde model of the CameraRawSettings JSON plus the converter to and from `EditSettings`. D11 and the F1 `metadata.cameraRaw` reuse it.
- Import and export `AagedalTemplates.json` / `AagedalDevelopTemplates.json` bundles.
- Migration: one-shot import of `templates.json` / `develop_templates.json` into the library, matching by name, then keep the old files as backup.
- Files: `src/templates.rs`, new `src/camera_raw_settings.rs`, the template UI.
- Field keys must use SwiftUI `MetadataFieldID` raw values (coordinate with M*).

**D13. Write-mode preset and pending changes (P1, M)**
- Honour `metadataWritePreset` and the per-category modes (§2.6) through the bridge. Implement `historyOnly` and `writeToFileAndXMPSidecar`.
- On load, if F1 has `pendingChanges: true`, show its `metadata` as unsaved edits, the way SwiftUI does. Write back via D1, and clear the flag after a successful file write.
- Fix the JXL, HEIC and AVIF routing to match the preset.
- Files: `src/metadata/mod.rs` (:200-340), D1 module, `src/app/browser.rs` (auto-save), settings UI.

**D14. Credentials and C2PA (P1, M)**
- §2.5. Add `security-framework` as a direct dependency.
- FTP:
  - `ftpConnections` (defaults) becomes the destination list, with Rust-only fields in a side map keyed by UUID.
  - Passwords come from the keychain account `ftpConnection-<UUID>`.
  - Migrate plaintext passwords.
- C2PA:
  - Certificate from `Certificates/signing_cert.pem`, key from the keychain account `c2pa_private_key`, author from `c2paDefaultAuthor`, trust anchors from `C2PATrust/`.
  - Rust's own PEM paths stay as an override.
- Files: `src/upload.rs`, `src/c2pa_signing.rs`, new `src/keychain.rs`, `Cargo.toml`.

**D15. Missions (P1, M)**
- `mission_plans.json` in `swift_secondary_support_dir()` becomes the mission store (§2.3 schema, with `metadata` as IPTCMetadata camelCase).
- Lock the folder and back up unreadable files, as SwiftUI does.
- Migrate Rust `missions.json` once, then retire it.
- Files: `src/planning.rs`.

**D16. Voice memo transcript location (P1, S; coordinate with M14)**
- Read `voiceMemoTranscript` from F1 through the D1 module, keeping `<file>.metadata.json` and `.transcript.txt` as legacy reads.
- Write transcripts into F1 the way SwiftUI's `VoiceMemoTranscriptRecord` does.
- Files: `src/metadata/mod.rs:234,401-411`, `src/voice_memo.rs`.

### P2: shared workflow state

**D17. Import ledger (P2, S/M)**
- Write `.aagedal_import_ledger.jsonl` at the import root with SwiftUI's `quickHash` (§2.7). Append with O_APPEND, so lines from both apps can interleave.
- Use it for "skip previously imported".
- Keep reading `.apa_ingest_fingerprints.json`.
- Files: `src/ingest.rs:797-860`.

**D18. Trash and reject (P2, S)**
- Delete → system Trash (NSFileManager `trashItem` through objc2, or the `trash` crate), moving `.xmp` and `.photo_metadata/<file>.meta.json` along.
- If Rust needs "reject", use `.Rejected/` with SwiftUI's sidecar rules.
- Offer to restore and empty the existing `.apa_trash/`.
- Files: `src/trash.rs`.

**D19. AtomicJSONDocumentStore + deadline, receipts and rename recipes (P2, M)**
- Add a generic `src/atomic_json_store.rs` (§2.1).
- Port `DeadlineProfiles/profiles.json` (schema 2: `validationProfile`, `captionFields`, `metadataTemplate`, `requiredLists`, `rename`, `export`, `destination`, `gpsPolicy`, `metadataWriteStrategy`, `voiceMemoDeliveryPolicy`; library `{profiles, schemaVersion, selectedProfileID}`), `DeliveryReceipts/receipts.json` and `BatchRenameRecipes/recipes.json`.
- Migrate Rust's flat files once.
- Files: `src/deadline.rs`, the rename and receipt modules.

**D20. Session continuity (P2, S)**
- Through the bridge, on launch: `browserPaneSession.v1` → tabs (use `folderURL`; bookmarks aren't needed because the app isn't sandboxed), `lastSessionImagePath.v1` → selection, `favoriteFolders` and `recentFolders` → sidebar.
- Write back L keys so SwiftUI also resumes where Rust stopped.

**D21. Keyboard shortcuts (P2, M)**
- Decode `keyboardShortcutProfile.v1` (schemas 1–3) and map SwiftUI command IDs to Rust actions with a table.
- Import custom bindings. Write back only bindings that map unambiguously.
- Files: `src/shortcuts.rs`.

**D22. Export and import preferences (P2, S/M)**
- Expose the U7 and U8 keys as a "Photo Agent defaults" export preset and the default ingest config. Map the enums from §2.4.
- Files: `src/export.rs`, `src/ingest.rs`, D7.

### P3: nice to have

| Item | Size | Scope |
|---|---|---|
| **D23** analysis cases | L | Read and write `.photo_analysis/cases` with D19. Migrate config-dir notes. |
| **D24** upload history | S | Append to `ftpUploadHistory` (max 3). Keep `.apa_uploaded.json` for Rust's per-folder "uploaded" badges, but write it atomically. |
| **D25** MCP state | M | Honour `automation.mcp.authorization.v1` roots and flags. Optionally use `Automation/Operations` with its lock protocol, so one queue serves both apps. |
| **D26** retire device_sync | S | Shared libraries live in SwiftUI's iCloud container (`SharedLibrary`). Deprecate `AagedalPhotoAgentSync` (not present here) and keep `app_config_dir()` for Rust-only state and migration input. |
| **D27** small stores | S each | MediaTopics cache (read the vocabulary if present), `ListBackups/` (P*), `Develop Backups/` (offer recovery), Delivery Workflows (ignore). |

### Owned by other streams (brief)

| Item | Owner | Notes for them |
|---|---|---|
| `face_data.json`, KnownPeople, AuraFace, face settings | Faces, F* | Use `SharedLibrary::KnownPeople`, refdate dates, tombstones, the D5 folder lock. TestImages already has both `faces.json` and `face_data.json`. |
| Teams, `match_roster.json`, number detections | Sports, S* | `SharedLibrary::Teams`, tombstones. Rust's `.photo_metadata/match_setup.json` ≠ `.face_data/match_roster.json`. |
| Lists, approved lists, ListBackups | Person Names, P* | `SharedLibrary::Lists`; `approvedList.*` keys (U12). |
| Caption, dictation, mention memory, affix rules | Metadata, M* | Bridge keys in U5 and U11. Provenance storage is fixed by D1 (UTF-16 offsets). |

---

## 4. Recommended order and architecture

### 4.1 Order

| Step | Items | Why |
|---|---|---|
| 1 | D1, D2, D3 | Small, and they stop active data loss. Ship before anyone uses both apps. |
| 2 | D5, D4 | Locking and ownership rules all later writers rely on. |
| 3 | D7 (read-only) + D6 rule, D8 | The bridge unlocks most U-keys. Model reuse is a cheap, big win. |
| 4 | D13, D16, D12, D15 | Pending metadata, transcripts, templates and missions: "continue where I left off". |
| 5 | D9, D10a, D11 | Develop round-trip fidelity and protection. |
| 6 | D14, D17, D18, D20 | Credentials, ingest, trash, session. |
| 7 | D10b–e, D19, D21, D22, then P3 | Larger feature ports. |

### 4.2 Architecture

- **Path layer:** `app_paths.rs`, the existing single source of locations. Add `swift_model_dir()`, `swift_certificates_dir()`, `swift_c2pa_trust_dir()` and `folder_sidecar_paths(photo)` (`.photo_metadata`, `.photo_versions`, `.photo_analysis`, `.face_data`).
- **Defaults layer:** `swift_defaults.rs` (raw), then `swift_settings.rs` (typed bridge: key table, defaults, enums, sync class). `WorkspaceSettings` keeps Rust-only state and reads shared values through the bridge.
- **Format layer:** shared modules in Rust. Each owns one SwiftUI file format, preserves unknown keys and writes atomically:
  - `swift_codable.rs`: refdate and ISO-8601 dates, uppercase UUIDs, Swift enum encoding.
  - `metadata_sidecar.rs`
  - `camera_raw_settings.rs`
  - `atomic_json_store.rs`
  - `reservation_lock.rs`
  - `keychain.rs`
- **Write discipline (all stores):**
  1. Take the reservation lock.
  2. Read the latest bytes.
  3. Mutate the typed model. Unknown keys go through untouched.
  4. Write atomically in the same directory.
  5. Never delete a file Rust didn't create.
  6. Open newer `schemaVersion` files read-only.
  7. Quarantine instead of overwriting unreadable files.
- **Share policy per item:**

| Policy | Items |
|---|---|
| **Live share** (both apps read and write the same file or key) | F1, F2, F6, F7, F8, XMP, A6/C4, A7/C5, A9/A10, B1, A20/A21 models, K1/K2, L-class defaults, D20 session keys |
| **Live read, Rust-local write** (until D6's handshake) | P-class synced defaults |
| **Import on first run, then retire** | Rust `templates.json`, `develop_templates.json`, `missions.json`, `deadline_profiles.json`, `rename_recipes.json`, `delivery_receipts.json`, plaintext passwords, `.apa_ingest_fingerprints.json`, `apa:VersionsJson`, `.apa_trash/` |
| **Rust-only, keep** | ONNX models, map tile cache, `reverse_geocode_cache.json`, Rust UI geometry, `<photo>.edits.json` legacy read |
| **Separate by design** | CoreML models, RAW decoder preferences, MCP operation queues (until D25) |

- **Migration marker:** keep `compat_migrations.json` in `app_config_dir()` with one entry per one-shot import (D12, D14, D15, D19, D17), so imports stay idempotent. Keep the old files as `.pre-swift-compat` backups.
- **Tests:**
  - A `tests/fixtures/swift_compat/` set with **synthetic** files in every SwiftUI shape listed here: no real user data.
  - Round-trip tests that assert unknown keys survive.
  - A lock-file-name test vector.
  - XMP fixtures for RAW+JPEG ownership, the crop with angle, HSL, `apa:` shadowing, and masks preserved.

---

## 5. Real-data verification follow-ups (2026-12-31)

The real-data round trip (`scripts/real-data/`, `src/real_data_tests*`) found six open
items. All six are now fixed on `t3/parity-verify-fixes`:

| # | Issue | Status | Fix |
|---|---|---|---|
| 1 | Medium: the structured `Iptc4xmpExt:LocationCreated` was conflated with the legacy `photoshop:City/State/Country` and `Iptc4xmpCore:Location/CountryCode` fields | **Fixed** (8e1f3c3) | `meta.location_created` holds only the legacy fields. The structured list is `meta.locations_created`. Both XMP location lists use SwiftUI's write rules: empty entries are skipped, an empty list removes the property, and items are written index by index, keeping each existing item's unmodeled fields (LocationId, LocationName, WorldRegion, GPS). Merges change the list only when it has a non-empty entry (`mergeNonEmptyOnly`). The read accepts a Bag or a single struct, and GPS inside a location no longer leaks into the top-level GPS. `.meta.json` has its own `locationsCreated` key, and `to_record` keeps each entry's unmodeled keys. The inspector has both editors, like SwiftUI: "Location" (legacy) and "Location Created" (first structured entry, single selection; extra entries are kept as written). |
| 2 | Low: sidecar saves copied embedded values into the sidecar | **Fixed** (fe95341) | See the read precedence in §2.6. A save leaves the sidecar's own record alone unless the descriptive fields changed. Rating, label and GPS are patched in place. A descriptive edit writes the full record, like SwiftUI's `saveSidecar`. The DateTimeOriginal fallback for date created was removed, and an `xmp:CreateDate` standing in for DateCreated is not copied. The rating, description and altitude EXIF fallbacks were removed too. |
| 3 | Low: `exif:GPSAltitude` was rounded to 2 decimals | **Fixed** (570fc84) | Altitude is written as the exact reduced rational of its shortest decimal (28.5 → `57/2`). An existing rational that parses to the same value is kept as written. |
| 4 | Low: `reconcile_opened_folder` pruned every missing linked folder | **Fixed** (b1f1b3b) | Only the link whose path, or failing that its SwiftUI `linkedFolderBookmarks` entry, resolves to the opened folder is dropped. A schedule change now counts as a content difference (`scheduleDiffers`). Rust still doesn't create or prune bookmarks; SwiftUI does that on its next reconcile. As a result, a folder linked by Rust and then renamed keeps its old path, just as a SwiftUI link without a bookmark does. |
| 5 | Low: a killed model download left `.<model>.download_*.tmp` behind | **Fixed** (f45b12a) | A partial download is stale when the process named in its file name is gone or it has been idle for 5 minutes. The whole models directory is swept at launch and before every face, AI mask and jersey OCR download. |
| 6 | Low: with `AAGEDAL_PHOTO_AGENT_DATA_DIR` set, `Registry::load_shared` looked for `shortcuts.json` outside the Rust state dir | **Fixed** (43b1d03) | It now uses `app_paths::rust_state_dir()`, like device sync. So does the `teams.json` migration source, which had its own `legacy-rust-config` stand-in. |

**Re-check on a fresh copy** (221 XMP sidecars, 395 `.meta.json` records):
- XMP no-op save: 161 `xmp:Rating` and 46 `xmptk` were left as before. These are gone:
  - added `LocationCreated` City/CountryName ×14 and CountryCode ×1
  - added `photoshop:DateCreated` ×74
  - added `dc:creator` ×34, `dc:rights` ×4, `dc:description` ×1, `dc:title` ×1
  - added alt text ×1, `PersonInImage` ×1, `GPSAltitude`/`Ref` ×1, `xmp:Rating` ×1
  - the model re-read difference in `gps_altitude`
- The model re-read now shows 12 differences, all in three TIFF exports that are newer than
  their copied sidecars. SwiftUI shows the embedded record for these too. After any save the
  sidecar is newer and becomes the master again, as with SwiftUI's develop-only save.
- `.meta.json`: 790/790 no-op modifies are byte-identical. The new `apply`/`to_record` check has
  0 problems. Its only additions are SwiftUI's always-encoded arrays on 107 legacy records.

**Still different (not part of these six), resolved 2026-12-31 to match Photo Mechanic:**
- `xmp:Rating` is now always written, `0` included. Photo Mechanic does the same (tested with
  PM 2026.6), so the 161 `Rating="0"` sidecars are left alone.
- `xmp:Label` now uses Photo Mechanic's colour names (Red, Yellow, Green, Blue, Purple, Cyan,
  Brown, Trash), which is what PM writes for colour classes 1–8. PM shows Bridge's `Select` as
  no label. Settings › Metadata › General › Color Label Names can switch writes to Bridge's names.
  Both sets are always read. This fixes the ×2 rewrite (`Blue`/`Green` → `Review`/`Approved`).
  PM trusts `xmp:Rating`/`xmp:Label` over its own `photomechanic:Prefs`/`ColorClass`, which are
  passed through unchanged.
- GPS latitude/longitude keep the packet's own text when they read as the same coordinate, so
  SwiftUI's decimal `%.6f` survives a no-op save. New values use the spec's `D,MM.mmmmmmN`.
- Kept as is: the "one-character" `photoshop:State` is a lone space, so trimming it loses nothing.
  The `DigitalSourceType` short form `digitalCapture` becomes the full IPTC URI, which the
  standard requires.
