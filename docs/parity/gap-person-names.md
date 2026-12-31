# Gap analysis: Person Names ↔ Known People / Teams, team import, Move to Category, Lists watcher

SwiftUI reference: the SwiftUI repo (`Aagedal-Photo-Agent`) @ `8fce56c6` (main).
Area: PR #173 `t3/person-names-team-import` (merge `84c3729a`, commits `380c7113..273f6ef3`), plus
the follow-up `b706a388` (team import refuses to overwrite an unreadable list) and related list
changes between `d5e409c9` and `8fce56c6`.
Rust port: this repo @ `d82ec72`.

Paths below: Swift paths are relative to `Aagedal Photo Agent/` unless they start with
`Aagedal Photo Agent Tests/` or `docs/`. Rust paths are relative to the worktree root.

## Summary

None of PR #173 is in Rust. There is no resolver, no link note, no vocabulary, no team import,
no Move to Category and no watcher. The Rust base it would build on is also thinner than the Swift
base, in ways that matter here:

- **Person Names is stored as JSON** (`app_config_dir()/structured_person_shown.json`). Swift uses a
  tab-indented text file in a Lists folder. Text format exists in Rust only for import and export.
- **A read failure looks like an empty list.** `load_structured_person_shown()` returns an empty
  list when it can't parse the file, and the next save overwrites the file. This is the Rust
  version of the b706a388 bug, and it is worse than the Swift one.
- **The Rust Person Names "editor" is a flat, read-only preview** (up to 200 rows) plus an "add
  entry" row. Rows can't be selected, renamed, reordered, given a context menu, saved or reverted.
  Move to Category first needs rows that can be selected.
- **Known People** (`faces::KnownPerson`) has a `u64` id, `name`, `aliases`, `embedding`,
  `sample_count` and `notes`. It has no `role`, no `updatedAt` and no link note.
- **Teams** (`teams::Team`) has free-text `category` (no `TeamSport` enum) and one `members`
  list with `number`, `name`, `role` and `code`. There is no separate staff list and members have
  no stable IDs.
- **List sync** is the manual folder sync in `device_sync.rs` (`DeviceSyncSettings.enabled` plus
  `sync_keywords`). There is no live iCloud path and no file watching anywhere. `notify` is not in
  `Cargo.lock`.
- **MCP:** SwiftUI added no Person Names tools in this range. The only MCP change nearby is team
  staff (6033b316), which belongs to the Teams analyst.

---

## 1. SwiftUI behaviour (spec)

### 1.1 Data models

**`PersonNamesLinkNote`** (`Services/PersonNamesLinkResolver.swift:9-17`). Codable, Equatable. It is
stored on the Known Person as `personNamesLink` (`Models/KnownPerson.swift:50`, optional, so older
records still decode). JSON:
```json
"personNamesLink": { "name": "Kari Nordmann", "path": ["Politikk", "Arbeiderpartiet"], "nameWasShared": false }
```
- `name`: the entry name matched last time.
- `path`: the category names above that entry, outermost first.
- `nameWasShared`: true if more than one entry had that exact name (by name only, not synonym) when the link was last confirmed.

**`PersonNamesEntry`** (`:20-31`). One person entry. It is never a category. Fields:
- `name` (trimmed)
- `synonyms`
- `title` (sanitized `@title`, or nil)
- `path` (ancestor names, outermost first)
- `order` (index in tree order)
- `pathLabel` = `path.joined(" › ")`

**Which nodes are entries:** every node with `kind == .keyword` and a non-empty trimmed name. This
includes keywords that have children, such as a "Family" keyword with people under it. `[Containers]`
are never entries.

**`PersonNamesLinkStatus`** (`:33-61`):

| case | meaning | `resolvedEntry` | `needsAttention` |
|---|---|---|---|
| `linked(entry)` | found by exact name, unambiguous | entry | false |
| `linkedViaSynonym(entry)` | found only as a `{synonym}` of entry | entry | true |
| `moved(entry)` | now in one other place, but the name was shared last time | nil | true |
| `ambiguous([entry])` | several matches, nothing tells them apart | nil | true |
| `notFound` | neither name nor synonym present | nil | true |

**`PersonNamesLinkResolution`** = `{ status, updatedNote: PersonNamesLinkNote? }`. When
`updatedNote` is nil, the stored note is left as it is.

**Navigation action** (`ViewModels/SettingsViewModel.swift:267-274`): `StructuredEditorNavigationRequest.Action`
has these cases:
- `.show(name:)`
- `.showEntry(name:path:)` (new): selects the namesake under exactly that path, and falls back to the name alone
- `.add(name:)`

**Settings keys** (`Models/UserDefaultsKeys.swift:267-272`). Both are synced by
`PreferencesSyncService.swift:68-69`:
- `structuredPersonShown.categoryLanguage`: `"automatic"` or a language code (`en nb sv es fr zh ko`). An unknown value means automatic.
- `structuredPersonShown.sportCategoryPaths`: a `[String: [String]]` dictionary. The key is the
  TeamSport raw value (`football handball basketball iceHockey volleyball rugby americanFootball
  athletics cycling other`) and the value is the category path that holds that sport's teams.

### 1.2 Normalisation keys

| name | Swift | definition | Rust equivalent today |
|---|---|---|---|
| resolver `key` | `PersonNamesLinkResolver.key` `:112-116` | trim, NFC, lowercase. **Accents kept** ("Støre" ≠ "Store") | `structured_import::canonical_keyword_key` (`src/structured_import.rs:158`). Same intent, but NFC only for a fixed table of Latin combining pairs |
| fold | `InlineMentionService.normalized` (`Services/InlineMentionService.swift:314-325`) | trim, NFC, fold case and diacritics, then ø→o, æ→ae, œ→oe, ß→ss, đ/ð→d, ł→l | `structured_import::search_fold_key` (`:185`). Covers a subset; missing œ, đ, ð, ł and any accent not in its table |
| vocabulary `matchKey` | `PersonNamesCategoryVocabulary.matchKey` `:150-153` | fold case, diacritics and width, then keep only letters and digits ("Basket-ball" = "basketball", "Futbol" = "Fútbol") | none. Use `search_fold_key(s).chars().filter(char::is_alphanumeric)` and map fullwidth ASCII (U+FF01–FF5E) |
| vocabulary `detectionKey` | `:157-159` | NFC, lowercase, keep only letters and digits. **Accents kept** ("Håndball" ≠ "Handball") | `canonical_keyword_key(s).chars().filter(char::is_alphanumeric)` |

### 1.3 Resolver: index and rules

**Index** (`PersonNamesLinkResolver.init(roots:)` `:75-108`). Walk the tree depth-first in tree
order. Each entry gets `order = entries.count`. The child path is `path + [trimmed node name]`, for
categories and keywords alike. The resolver builds two maps:
- `byName[key(entry.name)] → [entryIndex]`
- `bySynonym[key(syn)] → [entryIndex]`, using each entry's synonyms deduplicated by key, with empty ones skipped

**`resolve(name, note)`** is used for Known People (`:125-127`), with `remembers = true` and no preferred category.

**`resolve(name, teamName)`** is used for roster players and staff (`:131-133`). It sets
`preferredCategory = teamName` and `remembers = false`, and returns only the status.

**Algorithm** (`:135-193`):
```
needle = key(name); if empty → notFound
matches = byName[needle]          → choose(matches, viaSynonym=false)
else matches = bySynonym[needle]  → choose(matches, viaSynonym=true)
else → notFound (updatedNote nil)

choose(matches, viaSynonym):
  shared = matches.count > 1
  linked(e) = status (viaSynonym ? linkedViaSynonym(e) : linked(e));
              if remembers: fresh = Note(e.name, e.path, shared); updatedNote = (fresh == note ? nil : fresh)
  1. if note, and some match has path == note.path (component-wise key compare) → linked(that)      [Rule 1]
  2. if preferredCategory, and exactly one match has ANY path component == key(team) → linked(it)
  3. if matches.count == 1:
       if note?.nameWasShared == true → moved(only), updatedNote nil                               [Rule 2, ask]
       else → linked(only)   (first unique match, or an unshared move followed quietly)            [Rule 2]
  4. → ambiguous(matches), updatedNote nil                                                          [Rule 3]
```
Consequences to keep (each is covered by a test in `Aagedal Photo Agent Tests/PersonNamesLinkResolverTests.swift`):
- A first unique match writes a note.
- When a new namesake appears, the remembered place still wins, and the note becomes `nameWasShared: true`.
- A stale note plus several matches gives `ambiguous`.
- A synonym-only match is `linkedViaSynonym`. It writes a note whose name is the entry's name.
- A name of only spaces gives `notFound`.
- For a team, the team preference matches any path component, so `teamName: "brann"` picks
  `Sport › Fotball › Brann`. `nil`, or a team that matches none, gives ambiguous.

**`confirmedNote(for entry)`** (`:197-200`) builds `Note(entry.name, entry.path, nameWasShared: byName[key(entry.name)].count > 1)`.

**`suggestions(for name, note, title, limit = 3)`** ("Did you mean…", `:208-270`). It scores every entry:
```
folded = fold(name); tokens = split(folded, on: whitespace or "-")
for entry:
  score = 0; hasNameSignal = false
  if note && fold(entry.name) == fold(note.name): score += 4, signal
  sim = max(nameSimilarity(folded, fold(entry.name)), max over synonyms nameSimilarity(folded, fold(syn)))
  if sim >= 0.75: score += 3*sim, signal
  if first token equal: +1, signal
  if both have >1 token and last tokens equal: +1, signal
  if !signal: skip
  if note: same path → +2; else if last path component equal (key) → +1
  if title given (non-empty after fold) && fold(entry.title) == fold(title): +1
  keep if score >= 2
sort by score desc, then order asc; take limit
```
`nameSimilarity(a, b)` (`:280-284`): if both have the same token count and more than one token,
take the **minimum** of per-token `similarity`. Otherwise use whole-string `similarity`.

`similarity(a, b)` (`:287-303`) is `1 − levenshtein(chars) / max(len)`. Two empty strings give 1;
one empty string gives 0. Known People pass `title: person.role`.

### 1.4 App-wide link state: `PersonNamesLinks` (`Services/PersonNamesLinks.swift`)

- **`resolver`** is cached per `StructuredKeywordService.version` (`:22-28`).
- **`isActive`** (`:33-36`) is true when the list is not loading, has no read failure, is not in
  unavailable iCloud storage, **and `entries` is non-empty**. When it is false, no statuses are shown
  anywhere. This avoids marking everyone "Not in Person Names" when the list is unused or failed to read.
- **`canAddNames`** (`:40-42`) has the same conditions but allows an empty list, so the first team can fill it.
- **`resolution(for person)`** and **`status(forTeamMember:teamName:)`** return nil when inactive or when the name is blank.
- **`suggestions(for person)`** passes `title: person.role`.
- **`rememberQuietUpdates(for people)`** (`:63-72`) queues `updatedNote` for every person whose
  resolution produces one. It drains them one at a time in the background through
  `KnownPeopleService.updatePersonNamesLinkInBackground(note, for:, userConfirmed: false)`, which
  **does not touch `updatedAt`** (`Services/KnownPeopleService.swift:2292-2299, 2311-2326`). It is
  called after Known People loads and on every Person Names version change
  (`Views/Faces/ExpandedKnownPeopleView.swift:108-110, 389`).
- **`confirm(entry, for personID)`** (`:76-80`) writes `confirmedNote` with `userConfirmed: true`, which touches `updatedAt`.
- **Other places that keep the note:**
  - Merging people keeps `newest.personNamesLink ?? first non-nil` (`KnownPeopleService.swift:1702`).
  - The full-record update copies the note (`:2273`).

### 1.5 Known People UI

**List row** (`Views/Faces/ExpandedKnownPeopleView.swift:546-590`). When active, there is a
status line under the name, from `Views/Faces/PersonNamesLinkSection.swift:8-45`:

| status | text | style |
|---|---|---|
| linked | placeLabel = `path.isEmpty ? "Top level" : pathLabel` plus ` · <title>` when there is a title. Truncated at the head. Tooltip `In Person Names: <placeLabel>` | caption, secondary |
| linkedViaSynonym | `Listed as <entry.name>` | blue, icon arrow.triangle.swap |
| moved | `Moved?` | orange, questionmark.circle |
| ambiguous | `Which <person name>?` | orange, person.2 |
| notFound | `Not in Person Names` | secondary, list.bullet.indent |

**Edit sidebar** (`Views/Faces/PersonEditSidebar.swift:42-51`). After the Name/Role fields there is
a divider, a "Person Names" header and `PersonNamesLinkSection` (`PersonNamesLinkSection.swift:48-232`).
Per status:
- **linked:** place row (list.bullet.indent plus placeLabel), then the buttons **Show in Person Names**
  (sends `.showEntry(name, path)`) and **Change…** (opens the entry picker popover).
- **linkedViaSynonym:** the text `Listed as “<entry>” in Person Names, with “<person>” kept there as
  another name.`, the place row, then **Use “<entry>”** and **Show in Person Names**.
  - **Use…** puts the name into the sidebar's Name field and shows the hint `Press Save to rename
    this person to “<name>”.` Nothing is saved until the user presses Save.
- **moved:** the text `Now found under <pathLabel | the top level>. Another person with this name was
  listed when the link was made, so check that it's the same person.`, then **Same Person**
  (confirm(entry)) and **Choose Entry…**.
- **ambiguous:** the text `More than one person in Person Names is called <name>. Which one is
  this?`, then one bordered button per entry (name over placeLabel) that runs confirm, then **Choose Entry…**.
- **notFound:** the text `Not in Person Names.`, then **Add to Person Names…** (sends `.add(name)`) and
  **Choose Entry…**. If there are suggestions: `Did you mean:` and entry buttons that run confirm.
- **inactive** (list empty or failed): `Titles and keywords for this person come from Person Names
  once they're listed there.` plus **Add to Person Names…**.

**`choose(entry)`** (`:213-231`):
1. Calls `links.confirm`.
2. If `key(entry.name) != key(person.name)`, it also calls `useName(entry.name)`. The link works by
   name, so the person has to carry the entry's name. Until the rename is saved, the status stays
   notFound or ambiguous.
3. On error it shows `Couldn't save the link: …`.
4. Changing the selected person clears the hint, the error and the picker.

**Entry picker** (`:235-297`, 320×360):
- Search field, focused on open. The search is folded.
- Name or synonym matches come first, then path-only matches. The display limit is 200.
- Each row shows the name over its placeLabel.
- With no results it shows `No matching names`.

**Opening Settings:** `onShowInPersonNames` sets `settingsViewModel.requestedDestination =
.structuredPersonShown(request)` and opens Settings (`ExpandedKnownPeopleView.swift:287-292`).

**How the editor handles the request** (`Views/Settings/StructuredKeywordEditor.swift:1286-1323`):
- **`.showEntry`** finds the keyword with that name whose ancestors are exactly `path`
  (`findNode(named:under:)` `:1263-1277`). If there is none, it falls back to a name-or-synonym match.
  It then expands the ancestors, focuses the row and scrolls to it. If nothing is found it shows
  `"<name>" was not found in this list.`
- **`.add`**: if the name exists, it focuses that row and shows `"X" is already in this list.`.
  Otherwise it appends a top-level keyword as an **unsaved** draft and shows `Added "X" — review and Save to commit.`.

### 1.6 Team editor (`Views/Teams/TeamsLibraryView.swift`)

**Section header** (`:593-618`):
- It reads `Roster (N)`, or `Roster (N) · M not in Person Names` when M > 0. M counts **roster
  players only** (not staff) whose status is `.notFound` (`:804-806`).
- **Add to Person Names…** is a small borderless button, shown only when `canAddNames`.
- The button is disabled unless the team name is non-empty and `members(roster, staff)` is non-empty (`:808-811`).
- Help text: `Add this team's players and staff to Person Names, under the team's category`, or `Name the team and its players first` when disabled.
- The sheet width changed to `minWidth 820, idealWidth 900` (`:29`).

**Name badge** after every player name field (`:713`) and staff name field (`:784`) (`:817-855`).
It is drawn only when `isActive`, in an 18pt column:
- **notFound:** button with icon person.crop.circle.badge.questionmark (secondary). Tooltip
  `“X” is not in Person Names. Click to add.` Clicking opens the import with `preselectedMemberID = member`.
- **ambiguous:** button with icon person.2 (orange). Tooltip `More than one “X” in Person Names,
  and none under “<team>”. Click to add one under the team.`, with `this team` when the team name is empty.
  Clicking does the same as for notFound.
- **linkedViaSynonym:** static icon arrow.triangle.swap (blue). Tooltip `Listed as “<entry>” in Person Names`.
- **linked, moved or nil:** blank.
- The badge buttons are disabled when `!canAddToPersonNames`.

### 1.7 Category vocabulary (`Services/PersonNamesCategoryVocabulary.swift`), verbatim

Languages (`:10-55`). Code, then the native display name:
`en English`, `nb Norsk`, `sv Svenska`, `es Español`, `fr Français`, `zh 中文`, `ko 한국어`.

`init?(languageIdentifier:)` takes the first subtag (split on `-` or `_`, lowercased) and maps:
- en → English
- nb, no, nn → Norwegian
- sv → Swedish
- es → Spanish
- fr → French
- zh → Chinese
- ko → Korean
- anything else → nil

`interface` is the app's preferred localization mapped this way, or English. The app is not
translated yet, so this is effectively English.

Sports top level (`:91-99`). **The first name in each row is the one new categories get**; the
others are also recognised.

| lang | names |
|---|---|
| en | Sport, Sports |
| nb | Sport, Idrett |
| sv | Sport, Idrott |
| es | Deportes, Deporte |
| fr | Sport, Sports |
| zh | 体育, 體育, 运动 |
| ko | 스포츠, 체육 |

Sport names (`:102-138`). The first name in each cell is the one used for creation. `other` has no
names, so its teams go straight under the top level.

| sport | en | nb | sv | es | fr | zh | ko |
|---|---|---|---|---|---|---|---|
| football | Football, Soccer | Fotball | Fotboll | Fútbol | Football | 足球 | 축구 |
| handball | Handball | Håndball | Handboll | Balonmano | Handball | 手球 | 핸드볼 |
| basketball | Basketball | Basketball, Basket | Basket, Basketboll | Baloncesto | Basket-ball, Basket | 篮球, 籃球 | 농구 |
| iceHockey | Ice hockey | Ishockey | Ishockey | Hockey sobre hielo | Hockey sur glace | 冰球 | 아이스하키 |
| volleyball | Volleyball | Volleyball | Volleyboll | Voleibol | Volley-ball | 排球 | 배구 |
| rugby | Rugby | Rugby | Rugby | Rugby | Rugby | 橄榄球, 欖球 | 럭비 |
| americanFootball | American football | Amerikansk fotball | Amerikansk fotboll | Fútbol americano | Football américain | 美式足球 | 미식축구 |
| athletics | Athletics, Track and field | Friidrett | Friidrott | Atletismo | Athlétisme | 田径, 田徑 | 육상 |
| cycling | Cycling | Sykling | Cykling | Ciclismo | Cyclisme | 自行车, 自行車 | 사이클, 자전거 |
| other | none | | | | | | |

Helpers:
- `topLevelName(lang)` is the first top-level name, or `"Sport"`.
- `sportName(sport, lang)` is the first name in `lang`, else the first English name. It is nil for `other`.
- `isTopLevelName`, `isName(of: sport)` and `isSportsCategoryName` compare with `matchKey` against every language.

**`detectLanguage(roots, preferring)`** (`:178-204`):
1. Collect `detectionKey` of the name and synonyms of every category. A category here is a container, or any node with children.
2. Score each language as the size of the intersection of its full vocabulary (top level plus all
   sports, as detectionKeys) with that set.
3. If the best score is 0 or there are no categories, return nil.
4. Ties go to `preferring` when it is among the leaders, otherwise to the first leader in this order: en, nb, sv, es, fr, zh, ko.

Setting semantics (`:58-86`):
- `fixed(lang)` uses that language.
- `automatic` uses `detectLanguage(roots, preferring: interface) ?? interface`.
- Storage: `"automatic"` or the language code. An unknown value means automatic.

Tests:
- `[Idrett]/[Fotball]/[Håndball]` gives nb.
- `[Sport]/[Fotboll]` gives sv.
- `[Sport]` alone with preferring en gives en; with preferring fr it gives fr.
- `[Politikk]` gives nil, so a Korean interface gives ko.

**Picker** (`Views/Teams/PersonNamesTeamImportSheet.swift:401-422`): the label is `New categories in`.
The options are `Automatic (<resolved display name>)`, a divider, then the 7 languages. Help text: `Language
for categories the app creates in Person Names, such as a sport when a team is added. Automatic
follows the names already in your list.` It appears in the Person Names settings header next to "Add
category names as keywords" (`Views/Settings/SettingsView.swift:2401-2402`), and in the import sheet.

### 1.8 Team import (`Services/PersonNamesTeamImport.swift`, pure functions)

**`members(roster, staff)`** (`:72-89`):
1. Roster players come first, in editor order, then staff.
2. Names are trimmed. Blank names and repeated names (by resolver key) are dropped; the first one wins.
3. A player gets `title nil, detail "#<number>", isStaff false`.
4. A staff member gets `title = detail = displayRole` (the trimmed role, or `"Coach"` when blank) and `isStaff true`.
5. Jersey numbers are never written.

**`parsePath`** splits on `›`, `>` or `/`, trims each part and drops empty parts. **`formatPath`** joins with `" › "`.

**`proposedDestination(teamName, sport, roots, language, rememberedSportPath)`** (`:110-153`):
```
team = trim(teamName); cats = categoryPaths(roots)   // every container or node-with-children, with full path (untrimmed names)
1. if team non-empty: named = cats where key(node.name or any synonym) == key(team)
     best = first named whose ancestors (path minus last) contain a name of this sport (vocabulary isName)
         ?? first named whose ancestors contain any sports category name (top level or any sport)
         ?? (named.count == 1 ? named[0] : nil)
     if best → return best.path
teamLevel = team.isEmpty ? [] : [team]
2. if sport != other:
     a. if remembered non-empty && existingDepth(remembered) == remembered.count → resolvedNames(remembered) + teamLevel
        (resolvedNames = the path spelled as the existing categories spell it)
     b. sportCats = cats where node name or synonym isName(of: sport)
        best = first sportCat whose ancestors contain a top-level name ?? first sportCat
        if best → best.path + teamLevel
3. top = first ROOT that (isContainer || hasChildren) && name/synonym isTopLevelName → its name, else topLevelName(language)
   return [top] + (sportName(sport, language).map{[$0]} ?? []) + teamLevel
```
Expected results (tests):

| list | team, sport, language | result |
|---|---|---|
| empty | Brann, football, nb | `Sport/Fotball/Brann` |
| empty | Real Madrid, football, es | `Deportes/Fútbol/Real Madrid` |
| empty | Team, iceHockey, ko | `스포츠/아이스하키/Team` |
| empty | Mixed, other, en | `Sport/Mixed` |
| `[Sport]/[Fotball]/…` | Brann, football, **en** | `Sport/Fotball/Brann` (existing names win over the language setting) |
| `[Idrett]/[Politikk]` | handball, nb | `Idrett/Håndball/Brann` |
| `[Sports]/[Soccer]` | Arsenal, football, nb | `Sports/Soccer/Arsenal` |
| `[Deportes]/[Futbol]` | Betis, football | `Deportes/Futbol/Betis` |
| Brann exists under both Håndball and Fotball | brann, football | `Sport/Fotball/Brann` |
| `[Klubber]/[SK Brann]{Brann}` | Brann | `Klubber/SK Brann` |
| `[Sport]/[Eliteserien]/[Viking]`, `[Fotball]` | Brann, remembered `["sport","eliteserien"]` | `Sport/Eliteserien/Brann` |
| same list | remembered path no longer exists | `Sport/Fotball/Brann` |

**`existingDepth(path, roots)`** (`:156-163`) is the number of leading components that exist as
categories, where **`categoryIndex(named:in:)`** (`:191-198`) finds the first `[Container]` with an
equal key, or else the first keyword **with children** with an equal key. A plain leaf (a person)
is never a category.

**`rows(members, roots, destination)`** (`:202-218`):
1. Entries come from the resolver index.
2. `matches` are the entries whose name or any synonym key equals the member's key.
3. `alreadyHere` if any match's path **starts with** the destination, compared component-wise by key.
4. Otherwise `new` if there are no matches, else `elsewhere(matches)`.

Decisions (`:30-60`):

| state | available | default |
|---|---|---|
| new | add, skip | add |
| alreadyHere | none | skip |
| elsewhere, 1 match | skip, moveHere, add | skip |
| elsewhere, >1 match | skip, add | skip |

The labels are Skip, Move here, and Add here too (for add).

**`apply(rows, decisions, roots, destination)`** (`:225-283`):
1. If the destination is empty, return the roots unchanged.
2. For each row, the decision is `decisions[id] ?? default`. If it is not in `available`, it becomes skip.
3. Collect the moveHere rows that have exactly one elsewhere entry, keyed by `entry.order`.
4. **Prune:** walk the tree, counting entries in tree order (keyword plus non-empty trimmed name, as the
   resolver does). When the counter hits a move order, remove that node with its whole subtree and
   add `entryCount(subtree)` to the counter, so the numbering stays in step with the resolver.
5. Build `incoming` in row order:
   - **add** creates `StructuredKeyword(name, .keyword, title: member.title)`.
   - **moveHere** takes the removed node. If the node has no title and the member has one (staff), it gets the member's title.
6. If `incoming` is empty, return the original roots with counts 0.
7. **`insert`** (`:292-309`) descends the path using `categoryIndex`. Missing components are
   **appended** to their level as new `[Container]`s. `incoming` is appended after the existing
   children. Nothing is re-sorted, and nothing is ever deleted.
8. The result is `{roots, added, moved}` with `changesSomething = added > 0 || moved > 0`.

Golden outputs from `Aagedal Photo Agent Tests/PersonNamesTeamImportTests.swift:192-329` can be reused
verbatim as Rust fixtures. Rust's `parse_structured_keywords_text` and `export_structured_keywords_text`
use the same order (`@title`, `{syn}`, `#kw`, then children).

**Import sheet** (`Views/Teams/PersonNamesTeamImportSheet.swift`, 580×540):

- **Request** (`:5-8`): `{id, preselectedMemberID?}`. The sheet gets `teamName`, `sport`,
  `members(roster, staff)` and `preselectedMemberID`.

- **Header:** `Add “<team>” to Person Names`.

- **Destination row** (`:83-124`):
  - `Category` label, then a text field with placeholder `Sport › Football › Team` and help `Where
    the names go. Separate levels with › or >.` Typing sets `destinationEdited`.
  - **Choose…** opens a popover category picker (380×380, `:425-472`):
    - Title: `Put “<team>” inside`, or `Put the names inside` when there is no team name.
    - A search field, and a `Top level` row while the search is empty.
    - Up to 300 `categoryPaths` filtered by folded substring of the formatted path.
    - Picking calls `placingTeam`: it appends the team name unless the last component already equals it by key.
  - An **↩ revert** button (help `Back to the suggested category`) appears while `destinationEdited`.
    It re-proposes the destination.
  - Hint below the field:
    - `Type a category, or choose one.` when the destination is empty
    - `Existing category.` when existingDepth == count
    - otherwise `Will create <missing tail joined by ›>.`
  - The `New categories in` language picker appears only when the destination creates categories.
  - Changing the language re-proposes the destination unless it was edited.

- **Selection bar** (`:157-175`, added in 273f6ef3). Shown only when there are more than 1 `.new` rows:
  - A tri-state checkbox `All new names` (mixed shows a dash; clicking ticks or clears them all). Help `Tick or clear every new name`.
  - On the right: `<ticked> of <N> new names ticked`.

- **Rows** (`:192-240`):
  - The checkbox is shown only for `.new` rows (add ↔ skip).
  - Number column: the `detail` for players, blank for staff.
  - The name, with a caption underneath. The caption parts are:
    - for staff: `<title>, added as its @title` when the row is new, else `<title>`
    - for elsewhere rows: `Listed under <placeA>; <placeB>`, where an empty path reads `the top level`
    - parts are joined with ` · `
  - Trailing: `New`, `Already here`, or a decision picker for elsewhere rows.
  - With no rows: `This team has no named players or staff yet.`

- **Preselection** (`refreshRows` `:341-351`). On every rebuild:
  1. A row that already has a valid decision keeps it.
  2. Otherwise, if opened from a badge, every **new** row except the preselected member is set to skip.
  3. Everything else gets the default decision.

  An ambiguous member is an elsewhere row, so it starts as skip with `Add here too` available.

- **Footer** (`:278-312`):
  - Summary: `Nothing to add.`, `Adds 1 name.`, `Adds N names.`, `Moves 1 name.`, `Moves N names.`, or `Adds N and moves M.`.
  - **Cancel** (Esc), and **Add** (Return; reads `Adding…` while saving). Add is disabled if the
    sheet is not prepared, is saving, has an empty destination, or the counts are (0, 0).

- **Prepare** (`:316-326`): on open and on reload, `roots = service.roots` and `baselineText = service.loadedText`.
  Then it proposes the destination, or only refreshes the rows if the destination was edited.

- **Save** (`:353-383`):
  1. **b706a388:** if `baselineText == nil || service.hasReadFailure`, show the red error `Person Names
     couldn't be read, so nothing was added. Check the list in Settings and try again.` and stop.
     Do not save.
  2. Run `apply`. If it changes nothing, just close.
  3. Call `service.saveTree(result.roots, expectedText: baselineText)`:
     - **Returns false:** `Person Names wasn't saved. Try again.`
     - **Throws `KeywordListBaselineConflictError`:** reload the service, rebuild the preview, and
       show the orange notice `Person Names changed while this was open. The preview now shows the
       current list. Check it and press Add again.`
     - **Other error:** show `localizedDescription`.
     - **Success:** remember the sport category, then close.

- **Remember sport category** (`:392-398`). It applies only when `sport != .other`, the target has at
  least 2 components, and the last component equals the team name by key. Then
  `sportCategoryPaths[sport.rawValue] = target.dropLast()`.

### 1.9 Move to Category… (structured editor, Person Names and My Keywords)

**Model** (`Models/EditableStructuredKeyword.swift:101-174`):

`canMove(into target)` is false when any of these hold:
- the node is the synthetic root
- target is the node itself
- target is the node's current parent
- target is a descendant of the node (walk target's parents)

`move(into)` removes the node from its old parent and **appends** it to the target's children,
carrying the whole subtree.

`ancestorNames` lists the real ancestors, outermost first.

`root.moveDestinations(for node)` returns:
1. Top Level, if `canMove(into: root)`. A node already at the top level doesn't get it.
2. Then, in tree order, every child that is a container **or has children** and passes `canMove`.
   The node's own subtree is skipped entirely.

Each destination is `{node, isTopLevel, path (ancestor names), fullPath}`.

Test: moving Ole from `Sport/Fotball/Viking` offers `[Top, Sport, Fotball, Brann, Politikk,
Norway (keyword with children), Empty]`. Viking (the current parent) and the leaf Kari are not offered.

**Entry points** (`Views/Settings/StructuredKeywordEditor.swift`):
- A toolbar button **Move To…** (icon arrow.turn.up.right). Help `Move the selected row and
  everything under it to another category (⇧⌘T)`. **Shortcut Shift-Command-T**. Disabled with no
  focused row (`:261-270`).
- The row context menu has **Move to Category…** after Move Up/Move Down (`:728`).
- Opening the sheet (`presentMoveSheet` `:994-1008`):
  1. Ends any active rename. A rename of another row is cancelled; for this row, renaming just stops.
  2. Bails out if the node is gone.
  3. Closes popovers, focuses the row and shows the sheet.
- The sheet is dropped whenever the tree is reloaded or replaced (`:1336`, `:1446`).

**`performMove`** (`:1010-1021`):
1. Calls `node.move(into:)`.
2. Expands the ancestors, focuses the row, scrolls to it and marks the tree mutated.
3. Shows feedback `Moved “X” to the top level.` or `Moved “X” to “A › B”.`.

**New category** (`:1024-1030`): the name is sanitized to a single line. A new top-level
`[Container]` is appended to root, and the node is moved into it.

**Persistence:** as with every editor change, nothing reaches the file until **Save**, and
**Revert** discards it. There is no undo stack. Drag-and-drop now uses the same `move(into:)`.

**`MoveToCategorySheet`** (`:1528-1721`, 440×440):
- Title `Move “<row>”` (middle-truncated; `(empty)` for a blank name). Subtitle `Everything under it moves too.` when the row has children, else `Choose where it should go.`.
- A search field with a magnifier, focused on open.
- **Filter:** the query is trimmed with newlines turned into spaces, then normalized (trim, NFC, fold case and
  diacritics). Results come in four buckets:
  1. exact name
  2. name prefix
  3. name contains
  4. a match in any path component only

  Tree order is kept within each bucket. The top level matches as the text `"Top Level"`.
- **New category row:** `New top-level category “<query>”` (folder.badge.plus) is appended when the
  query is non-empty and no *container* destination has an equal normalized name.
- **Row display:**
  - Top Level is shown as arrow.up.to.line with `Top Level`.
  - Other rows show a folder icon (container) or tag icon (keyword), the name, and the grey path joined with ` › `, truncated at the head.
- **Selection:**
  - The first choice is auto-selected and re-selected as the search narrows.
  - ↑/↓ in the search field move the selection, clamped at the ends.
  - Return or double-click commits. A guard stops a double commit.
  - The selection is scrolled into view.
- **Empty state:** `There are no other categories yet.` or `No matching categories`.
- **Buttons:** Cancel (Esc), Move (Return; disabled with no selection).

### 1.10 Local Lists watcher (12230f65) and no-op reloads (380c7113)

- **`KeywordListsLocalFileWatcher`** (`Services/KeywordListsLocalFileWatcher.swift:14-73`):
  - `setActive(Bool)` is idempotent.
  - While active it watches `KeywordListsStore.currentRootURL` (the local Lists folder) with
    FSEvents (`FolderChangeMonitor`, 0.2 s latency, file events). The folder is created first if missing.
  - It uses **`ignoresOwnProcessChanges: true`** (`kFSEventStreamCreateFlagIgnoreSelf`,
    `Services/FolderChangeMonitor.swift:170-222`), because the app's own writes already announce themselves.
  - It never runs in the test process.
  - A batch that arrives after sync was turned on is dropped.
- **Coordinator** (`Services/KeywordListsCloudCoordinator.swift:29-66`). `refresh()` does:
  - sync off: stop the iCloud metadata query and **`setLocalWatchingActive(true)`**
  - sync on: `setLocalWatchingActive(false)` and resolve the container

  It is called at launch and when the sync toggle changes.
- **Mapping** (`Services/KeywordListsStore.swift:317-345`). `notifyLocalFileChanges(paths, requiresFullRescan)`
  turns paths into keys with `keysForLocalFileChanges`:
  - A full rescan returns every known list.
  - Otherwise a list matches only on an **exact** file path. Both sides are compared with the
    *folder* resolved through symlinks (FSEvents reports real paths) and the file name appended
    unresolved, because a deleted file can't be resolved.
  - Editor temp files (`personShown.txt.sb-xxxx`), `.DS_Store`, the folder itself and paths
    outside the root are all ignored.
  - Each key then gets `notifyChanged(key)`. The notification carries no contents; readers reload.
- **Lists folder layout:**
  - `quick/<type>.txt`
  - `approved/<field>.txt`
  - `structured/keywords.txt`
  - `structured/library.json`
  - `structured/personShown.txt`
- **Reload must be a no-op when nothing changed** (`Services/StructuredKeywordService.swift:935-962`).
  `install(text:)` returns early when there is no read failure, the text is unchanged and the source
  path is unchanged. `installMissing` and `installReadFailure` do the same for the same missing state
  or the same error. Without this, the embedded Settings editor and its host reloaded each other forever,
  leaving an empty, disabled list (the bug fixed in 380c7113).
- **Outside edit while the editor has unsaved changes:** Save still compares the file with the text
  it loaded, so the edit is caught rather than overwritten (`KeywordListBaselineConflictError`).

### 1.11 Persistence summary (SwiftUI)

| what | where |
|---|---|
| Person Names tree | `Lists/structured/personShown.txt` (tab text). Written only by the editor Save or the team import (`saveTree(expectedText:)` with a baseline check) |
| link note | `KnownPeople/people/<uuid>.json` → `personNamesLink`. Quiet updates don't bump `updatedAt` |
| category language | defaults key `structuredPersonShown.categoryLanguage` (synced prefs) |
| remembered sport categories | defaults key `structuredPersonShown.sportCategoryPaths` (synced prefs) |
| nothing | written to the text file by the resolver. The text syntax is unchanged |

### 1.12 Shortcuts and keys

| keys | where | action |
|---|---|---|
| ⇧⌘T | structured editor, row focused | Move To… |
| Return / Esc | import sheet | Add / Cancel |
| Return / Esc | move sheet | Move / Cancel |
| ↑ / ↓ | move sheet search field | move the selection |
| ⌘N | structured editor | Add keyword. 380c7113 only fixed the literal `\u2318N` text in the tooltip and empty-state hint |

### 1.13 Other items in scope

- **ApprovedListService** (66d21f4b, PR #171, not PR #173).
  - `prioritizedSuggestions(prefix:prioritizedWithCodes:…)` (`Services/ApprovedListService.swift:531-620`)
    gives each prioritized entry `codes` (slot numbers `"1"`, roster tags `"vg7"` / `"h7"`). The
    query may start with `@` (stripped) and is lowercased.
  - Ranking: exact code matches, then code-prefix matches, then the existing prefix, dimmed-prefix,
    substring and dimmed-substring buckets.
  - The old signature wraps it with `codes: []`.
  - This feeds face naming and priority slots (Faces analyst). It is not Person Names.
- **MCP:** no Person Names additions. `MCPServerCore` only gained team staff fields; the template preview change is white balance.
- **Not built yet (plan phases 2, 4, 5):**
  - Applying faces and jerseys writes the full entry.
  - Renames with an Undo chip.
  - Removing the Known Person role.
  - Offering the import right after a team sheet import.

  None of these is required for parity.

---

## 2. What exists in Rust today

| SwiftUI piece | Rust equivalent | fidelity |
|---|---|---|
| `StructuredKeyword` tree | `structured_import::StructuredKeywordNode` (`src/structured_import.rs:23-33`): `name`, `non_exportable` (= `[Container]`), `title`, `synonyms`, `related_keywords`, `children`. No node id. `StructuredKeywordList` (`:83-89`) wraps `nodes` | Equivalent for these purposes. `!non_exportable` = `isKeyword` |
| tab text parse / serialize | `parse_structured_keywords_text` (`:876`), `export_structured_keywords_text` (`:1085`) | Same line order as Swift, so the Swift golden strings can be used in Rust tests |
| tree walk with paths | `StructuredKeywordList::flatten()` (`:779-822`) gives `path` (all ancestor names, untrimmed), `title` (keywords only), `synonyms`, `depth`, tree order | Good basis for building `PersonNamesEntry` |
| name lookup | `activation_for_name` (`:529`), `person_titles_map` (`:585`), `contains_canonical_name` (`:646`), `add_root_entry` (`:672`). All return the **first** match by `canonical_keyword_key`, so namesakes aren't told apart | Partial |
| keys | `canonical_keyword_key` (`:158`), `search_fold_key` (`:185`) | Close; see §1.2 |
| Person Names store | `PhotoApp.structured_person_shown: StructuredKeywordList` (`src/app/mod.rs:479`), loaded at `:908` by `load_structured_person_shown()` (`src/structured_import.rs:1210-1224`) from `app_config_dir()/structured_person_shown.json`. Saved by `save_structured_person_shown` (`:1226-1232`), which is a **non-atomic `std::fs::write` that ignores errors**. Callers: Settings add row (`src/settings_window/mod.rs:1464-1553`), import (`:1655-1666`), clear (`src/settings_window/keywords_faces.rs:421-433`), inspector chip "+ List" (`src/app/ui_inspector.rs:2418-2433`) | **No read-failure state:** a parse error loads an empty list, and the next save overwrites the file. No baseline or conflict check. No version counter |
| My Keywords store | `structured_keyword_lists` → `app_config_dir()/structured_keywords.json` (`src/structured_import.rs:1185-1208`). A parse failure **falls back to the seeded default list**, and the next save overwrites the file | Same risk |
| "list sync" setting | `device_sync::DeviceSyncSettings { enabled, sync_keywords, … }` (`src/device_sync.rs:46-86`). Manual **Sync Now** (`src/settings_window/transcription.rs:1191-1197`) copies JSON envelopes between `app_config_dir()` and a shared folder. `sync_keywords` covers `structured_keywords.json` and `structured_person_shown.json` (`src/device_sync.rs:189-192`). **A pull writes the local file but does not reload `PhotoApp`'s copy in memory**, so the next in-app save overwrites the pulled data | Different model, and there is a latent stale-state bug that the watcher would fix |
| file watching | none. No `notify` in `Cargo.toml` or `Cargo.lock`. Periodic work uses `cx.spawn` plus `cx.background_executor().timer(..)` (e.g. `src/app/faces_teams.rs:236-255`, `src/app/mod.rs:2277-2288`) | Missing |
| Person Names settings tab | `render_structured_person_shown_tab` (`src/settings_window/keywords_faces.rs:309-667`): the "Add category names as keywords" toggle (`:338-353`), Import, Export, Clear, an add row (category / name / @title / #keywords), search, and a **flat, read-only list capped at 200** (`:572-664`) | No selection, context menu, reorder, rename, save/revert or Move. No language picker |
| My Keywords tab | `render_structured_keywords_subtab` (`:669+`): list picker, add node, read-only preview | Same gaps |
| navigation into Person Names | `PhotoApp::open_settings_structured_list(is_person, focus_name)` (`src/app/mod.rs:1718-1741`). **`focus_name` only sets a status message**; nothing is selected or scrolled to. "Show/+ List" in the inspector chip popover adds to the root at once and saves (`ui_inspector.rs:2418-2431`) | `.show`, `.showEntry` and `.add` semantics missing |
| `PersonNamesCategoryLanguage` setting | none. Workspace settings live in `templates::WorkspaceSettings` (`src/templates.rs:2513`; the Person Names toggle is at `:2587`, default `:2665`), mirrored on `PhotoApp` (`src/app/mod.rs:453`, import `:1162`, export `:1599/1661`), and saved to `settings.json` (which device sync includes) | Missing; add fields here |
| Known Person | `faces::KnownPerson { id: u64, name, aliases, embedding, sample_count, notes }` (`src/faces.rs:1340-1349`). The DB is `known_people.json`, saved whole (`:1370-1400`). Methods: `rename_person` `:1446`, `merge_people` `:1468-1510` (folds the source name into aliases), `import_archive_from` `:1549` | No `personNamesLink`, `role` or `updatedAt` |
| Known People UI | Two places. The workspace view `render_known_people_center` (`src/app/ui_faces.rs:2336+`): list rows `:2551-2620`, sidebar "MANAGE PERSON" `:2752-2900` with a Name field bound to `known_people_rename_buf` and **Save Name** `:2776`, Merge, Delete. The standalone window `ExpandedKnownPeopleWindow` (`src/app/known_people_window.rs`), rows at `:507-700` with inline rename, merge and delete | No status line, no Person Names section |
| Team model | `teams::Team { id, name, short_code, category: String (free-text sport), organization, default_keywords, kit_color_hex, members: Vec<TeamMember> }`, `TeamMember { number: String, name, role, code }` (`src/teams.rs:12-61`). Staff are members with an empty number (by the doc comment); players' `role` is a position | No TeamSport enum, no separate staff list, no member IDs |
| Team editor | the teams drawer `render_drawer_teams` (`src/app/drawers/teams.rs:4+`): the roster header `"<team> Roster (N)"` at `:838-848`, member rows at `:1093-1310` (number chip, name, role and code, "+ Person", "Face", ×) | No badges, count, import button or sheet |
| Move to Category | none | Missing |
| prioritized suggestions | `planning::prioritized_suggestions` (`src/planning.rs:567+`), used in `ui_faces.rs:80` and `ui_inspector.rs:213` | Missing the `codes` extension from 66d21f4b |
| MCP | `src/mcp.rs` has no Person Names tools, and Swift added none | Parity |
| Settings reload loop (380c7113) | not applicable: the Rust Settings window reads `PhotoApp` state directly | Becomes relevant once the watcher can reload (keep reloads that find no change as no-ops) |

---

## 3. Work items (prioritized)

Sizes: S = under half a day, M = 1–2 days, L = 3+ days. "KP" means a dependency on the Known
People / face management analyst's work. "Teams" means a dependency on the Teams / sports analyst's work.

### P0-1: Safe Person Names store (read-failure state, atomic writes, baseline check, revision counter)
- **What:**
  - Make `load_structured_person_shown()` return `Result<StructuredKeywordList, ListReadError>`,
    and treat "file missing" (an empty list) differently from "unreadable or invalid".
  - Add to `PhotoApp`:
    - `person_names_state: ListLoadState { Loaded, Missing, ReadFailed(String) }`
    - `person_names_disk_hash: Option<u64 or [u8;32]>`, the hash of the bytes last read or written
    - `person_names_revision: u64`
  - Route **every** mutation through one method, e.g.
    `PhotoApp::commit_person_names(new_list, expected_hash) -> Result<(), PersonNamesSaveError>`. It:
    1. refuses with `ReadFailed` while the state is ReadFailed
    2. refuses with `Conflict` if the hash of the bytes on disk ≠ `person_names_disk_hash` (the equivalent of `saveTree(expectedText:)`)
    3. writes with `crate::metadata::jpeg::atomic_write` (`src/metadata/jpeg.rs:655`)
    4. updates the hash and bumps the revision
  - In Settings, show the read error in the Person Names tab, with **Reload** and **Reveal file**.
    Block the add row, Import and Clear with the message from §1.8.
  - Do the same for `structured_keywords.json`: don't silently replace a bad file with the seed list.
- **SwiftUI refs:**
  - `Views/Teams/PersonNamesTeamImportSheet.swift:356-361` (b706a388)
  - `Services/StructuredKeywordService.swift:935-962`
  - `PersonNamesLinks.swift:33-42` (isActive / canAddNames)
- **Rust insertion points:**
  - `src/structured_import.rs:1185-1245`
  - `src/app/mod.rs:479, 908` (new fields next to them)
  - all four writers: `src/settings_window/mod.rs:1546, 1665`, `src/settings_window/keywords_faces.rs:421-433`, `src/app/ui_inspector.rs:2420-2425`
- **Data model:** the new `PhotoApp` fields above. No file format change.
- **Size:** M. **Dependencies:** none. **Blocks:** P1-*, P2-1, P2-2.

### P0-2: Lists watcher (outside edits show live)
- **What:** watch `app_config_dir()/structured_person_shown.json` and `structured_keywords.json`
  (optionally `settings.json` later, for approved keywords). On change:
  1. Read the bytes and hash them. If the hash equals `*_disk_hash` (the app's own write, or an
     unchanged save), do nothing. This covers both `IgnoreSelf` and the no-op reload rule from 380c7113.
  2. Otherwise parse:
     - **Success:** replace the in-memory list, set Loaded, store the hash, bump the revision, re-run link quiet updates (P1-2) and `cx.notify()`. The Settings window observes the app.
     - **Parse failure:** set `ReadFailed`. Never replace the list with an empty one.
     - **File missing:** set `Missing` with an empty list.
  3. Keep the Settings selection by (name, ancestor names) across reloads, as Swift's `findNode(named:under:)` does.
- **Recommended mechanism: mtime polling with no new dependency.**
  - Run a `cx.spawn` loop on `background_executor().timer(Duration::from_millis(750..1000))` that calls `stat` (mtime, len) on the watched files. Read and hash only when those change.
  - Only 2–3 known file paths are watched, so polling costs almost nothing.
  - It handles editors that save to a temp file and rename it (vim, VS Code "safe write", AI tools), symlinked config folders, network and cloud folders, and all three operating systems identically.
  - Temp files (`*.sb-xxxx`, `.DS_Store`) are ignored by construction.
- **Alternative: the `notify` crate** (current 8.x, with `notify-debouncer-mini` at about 200 ms to
  match Swift's 0.2 s FSEvents latency). Watch the config **directory** non-recursively and filter
  events to the exact file names. Compare paths after canonicalising the directory only, as Swift does.
  - On macOS this uses FSEvents, on Linux inotify, and on Windows ReadDirectoryChangesW.
  - notify has no cross-platform "ignore own writes" flag, so the hash check above is still needed.
  - Prefer it only if sub-second latency matters. Keep the watcher behind a small
    `ListFileWatcher` type so the mechanism can be swapped.
- **When to run:** Swift runs the watcher only while iCloud list sync is off, because
  `NSMetadataQuery` handles the on case. Rust has no live sync path, and `device_sync` only copies
  files on "Sync Now". **Recommendation: keep the watcher always on.** This also fixes the latent
  stale-state bug, because files pulled by Sync Now get loaded. For strict parity, gate it on
  `!(sync.enabled && sync.sync_keywords)`, but there is no real benefit.
- **SwiftUI refs:**
  - `Services/KeywordListsLocalFileWatcher.swift:14-73`
  - `Services/KeywordListsCloudCoordinator.swift:29-66`
  - `Services/KeywordListsStore.swift:317-345`
  - `Services/FolderChangeMonitor.swift:170-231`
  - tests `Aagedal Photo Agent Tests/KeywordListsLocalFileWatcherTests.swift`
- **Rust insertion points:**
  - new `src/list_watcher.rs` (pure: `fn classify(prev: &FileStamp, now: &FileStamp) -> Change`, plus hashing)
  - start it from `PhotoApp` init or after the first frame, like `schedule_face_model_auto_download` (`src/app/faces_teams.rs:233-255`)
  - reload helpers in `src/structured_import.rs`
- **Tests to port:**
  - an unrelated or temp path is ignored (trivially true with fixed paths)
  - several files changed in one tick → both reload
  - an own write doesn't reload
  - an unchanged rewrite (same bytes, new mtime) doesn't bump the revision
  - invalid JSON → ReadFailed, and the list is kept
- **Data model:** per-file `(mtime, len, hash)` state. Optional `WorkspaceSettings.watch_list_files: bool` (default true).
- **Size:** M. **Dependencies:** P0-1.
- **Storage note for the coordinator:** Swift's whole premise is a human- and AI-editable
  *tab-text* `personShown.txt`. Rust persists JSON, so outside edits are possible but much less
  friendly. A separate, larger decision is whether Rust should store Person Names as
  `structured/personShown.txt`. The parser and serializer already exist, and JSON could stay as a
  migration source. If that is adopted later, the watcher only needs a different path. It is out of
  scope for this item.

### P1-1: Person Names link resolver (pure logic plus tests)
- **What:** a new module `src/person_names_links.rs` that ports `PersonNamesLinkResolver` exactly
  (§1.3). It contains:
  - `PersonNamesLinkNote` (serde camelCase-compatible fields `name`, `path`, `nameWasShared`;
    use `#[serde(rename = "nameWasShared")]` so files could be exchanged with Swift interchange)
  - `PersonNamesEntry { name, synonyms, title, path, order }` with `path_label()`
  - `PersonNamesLinkStatus` (enum with the 5 cases), with `resolved_entry()` and `needs_attention()`
  - `PersonNamesLinkResolution`
  - `PersonNamesLinkResolver::new(&[StructuredKeywordNode])` and `from_entries`
  - `resolve_person(name, note)`, `resolve_team_member(name, team_name)`, `confirmed_note(entry)`
  - `suggestions(name, note, title, limit)`, `name_similarity`, `similarity`
- **Details:**
  - Use `canonical_keyword_key` as `key`.
  - Use `search_fold_key` as the fold, extended with œ→oe, đ/ð→d and ł→l. Alternatively add a direct
    `unicode-normalization` dependency to do NFD and strip combining marks, which covers every accent
    as Foundation does. `icu_normalizer` is already in `Cargo.lock` transitively and could be used instead.
  - Entries are the nodes where `!non_exportable && !name.trim().is_empty()`. The path holds **trimmed** ancestor names.
- **Tests:** port all 15 tests from `Aagedal Photo Agent Tests/PersonNamesLinkResolverTests.swift`. Build
  the trees with `parse_structured_keywords_text`. NFC case: `"Jose\u{0301} Mourinho"` must resolve to
  the precomposed name, and `canonical_keyword_key` already composes é.
- **Rust insertion points:** the new file, plus a `mod person_names_links;` line in `src/main.rs`.
  `src/bin/photo_agent_mcp.rs` only pulls in `mcp.rs` through `#[path]`, so it needs no change.
- **Size:** M. **Dependencies:** none (pure).

### P1-2: Link note on Known People, app-wide link state, quiet updates
- **What:**
  - Add `person_names_link: Option<PersonNamesLinkNote>` to `faces::KnownPerson`, with
    `#[serde(default, skip_serializing_if = "Option::is_none", rename = "personNamesLink")]`.
  - Add a `PhotoApp`-level cache `person_names_links: Option<(u64 revision, Arc<PersonNamesLinkResolver>)>`, plus:
    - `links_active()`: state Loaded and entries non-empty
    - `links_can_add()`: state Loaded or Missing, and not ReadFailed
    - `link_resolution(&KnownPerson)`
    - `team_member_status(name, team_name)`
    - `link_suggestions(&KnownPerson)`, with `title = None` because Rust has no role
  - `remember_quiet_link_updates()`:
    1. Do nothing unless active.
    2. For each person, set `person_names_link = updatedNote` where there is one.
    3. If any note changed, save `known_people.json` **once**. Rust has no `updatedAt`, so there is no timestamp concern.
    4. Call it after Known People loads or changes, and after every Person Names revision bump (P0-1 or P0-2).
  - `confirm_link(person_id, entry)` writes `confirmed_note` and saves.
  - `merge_people`: keep the target's note, else take the source's (Swift `KnownPeopleService.swift:1702`).
  - `import_archive_from`: keep the notes.
- **SwiftUI refs:**
  - `Services/PersonNamesLinks.swift`
  - `Models/KnownPerson.swift:48-50`
  - `Services/KnownPeopleService.swift:1702, 2273, 2292-2326`
- **Rust insertion points:**
  - `src/faces.rs:1340-1349` (struct), `:1468-1510` (merge), `:1549+` (archive import)
  - `src/app/mod.rs` (cache plus helpers next to `person_titles_map` `:2292-2295`)
- **Data model:** the `KnownPerson` field above, and the `PhotoApp` cache.
- **Size:** S–M. **Dependencies:** P1-1 and P0-1. **KP:** if the KP analyst adds `role` or
  `updated_at`, pass `role` as the suggestion title and keep quiet updates from touching `updated_at`.

### P1-3: Known People UI (status line plus Person Names section)
- **What:**
  - **Status line** under each name in both Known People lists, using the table in §1.5 with the
    same texts. Colours: secondary / blue / orange / orange / muted. Shown only when `links_active()`.
  - **"Person Names" section** in the MANAGE PERSON sidebar (`src/app/ui_faces.rs:2752+`, below the
    Name field). It has every status branch and the exact strings in §1.5:
    - **Show in Person Names** opens Settings and selects the entry (P2-3)
    - **Change… / Choose Entry…** opens a searchable entry picker overlay: name or synonym matches
      first, then path matches, a limit of 200, and `No matching names` when empty
    - **Use “X”** sets `known_people_rename_buf` and shows `Press Save to rename this person to “X”.`
    - **Same Person** and the entry buttons call confirm, then put the entry name into the rename
      buffer if the keys differ
    - **Add to Person Names…** opens Settings with an add request
    - **Did you mean:** up to 3 suggestion buttons, computed only for the selected person
    - **Inactive** state: the one-line explanation plus **Add to Person Names…**
  - Clear the hint and error when the selection changes.
- **SwiftUI refs:**
  - `Views/Faces/PersonNamesLinkSection.swift:8-297`
  - `Views/Faces/ExpandedKnownPeopleView.swift:283-292, 320-325, 546-590`
  - `Views/Faces/PersonEditSidebar.swift:42-51`
- **Rust insertion points:**
  - `src/app/ui_faces.rs:2551-2620` (rows) and `:2752-2900` (sidebar)
  - `src/app/known_people_window.rs:507-700` (rows)
  - new state on `PhotoApp`: `kp_link_picker_open: bool`, `kp_link_picker_search: TextFieldBuffer`, `kp_link_hint: Option<String>`, `kp_link_error: Option<String>`
- **Size:** M. **Dependencies:** P1-2, and P2-3 for the Show/Add navigation. **KP:** the KP analyst
  may restructure the sidebar or window. Coordinate so the section lands in whichever per-person
  detail panel survives.

### P1-4: Team editor badges and missing count
- **What:**
  - Next to each member name in the teams drawer, an 18 px badge column shown only when `links_active()`:
    - notFound: a question-person icon with a tooltip
    - ambiguous: an orange two-people icon
    - linkedViaSynonym: a blue swap icon, static
    - otherwise blank
  - Use the tooltip strings from §1.6. Clicking notFound or ambiguous opens the import (P2-1) with that member preselected.
  - Header: `Roster (N) · M not in Person Names`. M counts **players only** (Rust: members with a
    non-empty `number`) with status notFound.
  - An **Add to Person Names…** button in the header, shown when `links_can_add()`, disabled unless
    the team name and the member list are non-empty. Use the same help texts.
- **SwiftUI refs:** `Views/Teams/TeamsLibraryView.swift:593-618, 664-671, 713, 784, 802-855`.
- **Rust insertion points:** `src/app/drawers/teams.rs:838-848` (header) and `:1093-1230` (member rows; add the badge after the name column).
- **Size:** S. **Dependencies:** P1-2. **Teams:** the definition of staff vs player. Until the Teams
  analyst adds a staff list, use an empty `number` as staff.

### P2-1: Team import into Person Names (logic plus preview sheet)
- **What, part 1:** port `PersonNamesTeamImport` as pure functions in `src/person_names_team_import.rs`:
  `members`, `parse_path`, `format_path`, `proposed_destination`, `existing_depth`,
  `category_paths`, `rows`, `apply` (with the order-based prune) and `insert`, exactly as in §1.8.
  Port all 15 tests (the golden strings work through `export_structured_keywords_text`).
- **What, part 2:** the sheet as a modal overlay over the teams drawer, in the main window. State:
  `PersonNamesImportState { team_id, team_name, sport, members, preselected: Option<MemberKey>,
  roots_snapshot, baseline_hash, destination_buf: TextFieldBuffer, destination_edited,
  rows, decisions: HashMap<MemberKey, Decision>, picker_open, picker_search_buf, notice, error, saving }`.
  - **Member identity:** Rust members have no IDs, but `members()` deduplicates by key, so use
    `canonical_keyword_key(name)` as `MemberKey`.
  - Include the "All new names" tri-state checkbox, the "N of M new names ticked" text, the "Choose…" category picker, the revert button, the hint, and the conditional language picker (P2-2).
  - **Save:**
    1. Refuse while the store is ReadFailed (the exact b706a388 message).
    2. Call `commit_person_names(result, baseline_hash)`.
    3. On `Conflict`, reload, rebuild with the destination kept, and show the orange notice.
    4. On success, record the remembered sport path, then close.
  - Keyboard: Return = Add, Esc = Cancel.
- **SwiftUI refs:**
  - `Services/PersonNamesTeamImport.swift:1-322`
  - `Views/Teams/PersonNamesTeamImportSheet.swift:1-399, 424-472`
  - tests `Aagedal Photo Agent Tests/PersonNamesTeamImportTests.swift`
- **Rust insertion points:**
  - new module
  - `src/app/drawers/teams.rs` (render the overlay; add a `render_person_names_import_overlay` fn, or a new file `src/app/drawers/person_names_import.rs`)
  - `src/app/mod.rs` (state field)
- **Data model:**
  - `WorkspaceSettings.person_names_sport_category_paths: BTreeMap<String, Vec<String>>`, keyed by the Swift TeamSport raw values
  - the import state above
- **Size:** L. **Dependencies:** P0-1, P1-1, P2-2 (vocabulary), P1-4 (entry points).
- **Teams dependencies:**
  - **TeamSport:** this needs `TeamSport` with the Swift raw values. If the Teams analyst hasn't
    added it yet, map `Team.category` free text to a sport with the vocabulary itself (the first sport
    where `is_name(category, sport)`, else `Other`).
  - **Staff:** staff come from the staff list once it exists. Until then, use members with an empty
    `number`, with `role` as the title and `"Coach"` when blank. Players never get a title, even
    though Rust players carry a position in `role`.

### P2-2: Category vocabulary and the "New categories in" setting
- **What:**
  - Port `PersonNamesCategoryLanguage`, `PersonNamesCategoryLanguageSetting` and
    `PersonNamesCategoryVocabulary`, with the tables in §1.7 verbatim, `match_key`, `detection_key`
    and `detect_language`.
  - `interface` should map the OS locale through the language-identifier rules:
    - use `sys-locale` if it is added, or read `LANG` / `LC_ALL` on Unix and `AppleLanguages`
    - otherwise default to English, which matches Swift's behaviour today
  - Add `WorkspaceSettings.person_names_category_language: String` (`"automatic"` by default) and
    mirror it on `PhotoApp`.
  - A dropdown in the Person Names settings header next to the toggle: `New categories in`:
    `Automatic (<resolved>)` and the 7 native names. It is reused in the import sheet.
- **SwiftUI refs:**
  - `Services/PersonNamesCategoryVocabulary.swift:1-205`
  - `Views/Teams/PersonNamesTeamImportSheet.swift:401-422`
  - `Views/Settings/SettingsView.swift:2401-2402`
  - `Models/UserDefaultsKeys.swift:267-272`
- **Rust insertion points:**
  - `src/person_names_team_import.rs`, or a `src/person_names_vocabulary.rs`
  - `src/templates.rs:2587` (new fields after the Person Names toggle) and `:2665`
  - `src/app/mod.rs:453, 1162, 1661`
  - `src/settings_window/keywords_faces.rs:338-353`
- **Tests:** port the detect-language, storage round-trip and language-identifier tests.
- **Size:** S–M. **Dependencies:** a TeamSport enum (Teams), or a local definition in `src/teams.rs` with the Swift raw values.

### P2-3: Navigation requests into the Person Names editor (show / showEntry / add)
- **What:**
  - Replace the `focus_name: Option<String>` in `open_settings_structured_list` with an enum
    `PersonNamesNavigation { Show(String), ShowEntry { name, path }, Add(String) }`, handed to the
    Settings window as a pending request and consumed once.
  - **Show / ShowEntry:** clear the search, select the row (ShowEntry matches name plus exact ancestor
    path, then falls back to name or synonym), and scroll to it. If nothing matches, show the banner
    `"<name>" was not found in this list.`
  - **Add:**
    - If the name exists: select it and show `"X" is already in this list.`
    - If not: add it at the top level and select it. Rust saves immediately, so the message is
      something like `Added "X". Move it to a category with Move to Category…`.
  - Use it from:
    - the inspector chip popover (`src/app/ui_inspector.rs:2418-2431`)
    - Known People (P1-3)
    - the inline-mention missing-list hint (`src/app/mention_hint.rs:164-166`), which stays plain open-tab
- **SwiftUI refs:**
  - `ViewModels/SettingsViewModel.swift:267-274`
  - `Views/Settings/StructuredKeywordEditor.swift:1263-1323`
- **Rust insertion points:**
  - `src/app/mod.rs:1718-1741`
  - `src/settings_window/mod.rs` (pending request plus selection state)
  - `src/settings_window/keywords_faces.rs` (row selection and scroll)
- **Size:** S–M. **Dependencies:** P3-1 (selectable rows). It can land first with search-prefill as a stopgap.

### P3-1: Selectable rows and a row context menu in the structured list editors (prerequisite for Move)
- **What:**
  - Make the Person Names tree rows (`keywords_faces.rs:572-664`) and the My Keywords preview rows selectable.
  - Store the selection as an index path plus a (name, ancestor names) fallback that survives watcher reloads.
  - Add a right-click context menu (pattern: `MouseButton::Right` in `src/app/ui_browser.rs:838`). Minimum entries: **Move to Category…**, Delete.
  - The flat list is capped at 200 by `take(200)` after search filtering. Keep the selection valid
    when the selected row is filtered out.
  - Full editor parity (rename, Move Up/Down, indent, Convert, Save/Revert, drag-and-drop) is a much
    bigger, separate gap. Call it out to the coordinator; it is not required for PR #173 parity.
- **Size:** M. **Dependencies:** none (UI).

### P3-2: Move to Category… (model plus sheet plus ⇧⌘T)
- **What, model:** value-tree functions on `Vec<StructuredKeywordNode>` (in `src/structured_import.rs`, or a new `structured_edit.rs`):
  - `move_destinations(roots, node_path: &[usize]) -> Vec<MoveDestination { target: Option<Vec<usize>> /* None = top level */, name, ancestor_names, is_container }>`
    - Top level only if `node_path.len() > 1`.
    - Walk in tree order and skip the node's subtree.
    - Include a child if (`non_exportable || !children.is_empty()`) and `child_path != parent(node_path)`.
  - `move_node(roots, from, into: Option<&[usize]>) -> Option<Vec<usize>>`:
    1. Reject if `from` is empty, if `into` starts with `from` (itself or a descendant), or if `into == parent(from)`.
    2. Remove the node at `from`.
    3. **Adjust `into`:** if `into` passes through `from`'s parent at the sibling position where `from` was removed, decrement that index when it was greater than `from`'s index.
    4. Append the node to the target's children (or to the roots).
    5. Return the new path.
  - `move_into_new_top_level(roots, from, name)`: single-line sanitize, append a `[Container]` to the roots, then call `move_node`.
- **What, sheet:** a 440×440 overlay in the Settings window with exactly the features in §1.9:
  - the title and subtitle
  - the search with four ranked buckets (`search_fold_key` as the normaliser)
  - `New top-level category “…”`, offered when no *container* destination has an equal normalised name
  - auto-select of the first choice, ↑/↓, Return/double-click, Esc
  - the empty-state texts
  - after the move, the banner `Moved “X” to the top level.` or `Moved “X” to “A › B”.`, with the moved row reselected
- **Shortcut:** ⇧⌘T (Ctrl+Shift+T on Linux and Windows) in the Settings window's `handle_key_down`
  (`src/settings_window/mod.rs:1166+`) when a structured row is selected. Also add a "Move To…" button
  in the tab's toolbar area (help `Move the selected row and everything under it to another category (⇧⌘T)`).
- **Persistence:** Swift keeps the move in an unsaved draft until Save. The Rust editors write
  immediately, so commit through `commit_person_names` (P0-1) or `save_structured_keyword_lists`.
  Optionally keep a one-step undo snapshot in the banner. Document this difference.
- **Tests:** port the 4 tests from `Aagedal Photo Agent Tests/EditableStructuredKeywordMoveTests.swift`
  using parse/export text. Also cover the index-adjustment case, e.g. moving `roots[0].children[0]`
  into `roots[0].children[2]`.
- **SwiftUI refs:**
  - `Models/EditableStructuredKeyword.swift:101-174`
  - `Views/Settings/StructuredKeywordEditor.swift:50-53, 112-113, 187-198, 261-270, 728, 974-1030, 1336, 1446, 1528-1721`
- **Size:** M. **Dependencies:** P3-1 and P0-1. It applies to both Person Names and My Keywords.

### P3-3 (related, owned elsewhere): shortcut codes in prioritized suggestions
- **What:** extend `planning::prioritized_suggestions` with per-entry `codes: Vec<String>`:
  - lowercase the query and strip a leading `@`
  - rank exact code matches, then code-prefix matches, before the existing buckets
  - wire the slot numbers and roster tags into face naming
- **SwiftUI refs:** `Services/ApprovedListService.swift:513-620` (66d21f4b).
- **Rust insertion points:** `src/planning.rs:567+`, call sites `src/app/ui_faces.rs:80` and `src/app/ui_inspector.rs:213`.
- **Size:** S. **Ownership:** Faces / priority-slot analyst. Listed here only because the brief named ApprovedListService.

### Not needed or not applicable
- **380c7113's reload-loop fix:** Rust has no such loop. The "unchanged reload is a no-op" rule is folded into P0-2.
- **The ⌘N tooltip text fix:** Rust has no ⌘N in this editor.
- **MCP:** nothing in Swift to port for Person Names.
- **`docs/person-names-links-plan.md`:** the Rust repo has no `docs/`. Optionally copy the plan, with
  a Rust addendum on JSON storage and polling, if the team wants the design record.

---

## 4. Suggested implementation order

| # | item | Rust files touched |
|---|---|---|
| 1 | P0-1 safe store | `src/structured_import.rs`, `src/app/mod.rs`, `src/settings_window/mod.rs`, `src/settings_window/keywords_faces.rs`, `src/app/ui_inspector.rs` |
| 2 | P1-1 resolver (pure plus tests) | new `src/person_names_links.rs`, `src/main.rs` (mod), possibly `src/structured_import.rs` (extend `search_fold_key`) |
| 3 | P0-2 watcher | new `src/list_watcher.rs`, `src/app/mod.rs` (start loop, reload handler), `src/structured_import.rs`, `src/main.rs` |
| 4 | P1-2 link note and app link state | `src/faces.rs`, `src/app/mod.rs` |
| 5 | P2-3 navigation requests | `src/app/mod.rs`, `src/settings_window/mod.rs`, `src/settings_window/keywords_faces.rs`, `src/app/ui_inspector.rs` |
| 6 | P1-3 Known People UI | `src/app/ui_faces.rs`, `src/app/known_people_window.rs`, `src/app/mod.rs` |
| 7 | P1-4 team badges and count | `src/app/drawers/teams.rs` |
| 8 | P2-2 vocabulary and language setting | new `src/person_names_vocabulary.rs` (or inside the import module), `src/templates.rs`, `src/app/mod.rs`, `src/settings_window/keywords_faces.rs`, `src/teams.rs` (TeamSport, if Teams hasn't added it) |
| 9 | P2-1 team import (logic, then sheet) | new `src/person_names_team_import.rs`, `src/app/drawers/teams.rs` (or new `src/app/drawers/person_names_import.rs`), `src/app/mod.rs`, `src/templates.rs` |
| 10 | P3-1 selectable rows and context menu | `src/settings_window/keywords_faces.rs`, `src/settings_window/mod.rs` |
| 11 | P3-2 Move to Category | `src/structured_import.rs` (or new `src/structured_edit.rs`), `src/settings_window/keywords_faces.rs`, `src/settings_window/mod.rs` |
| 12 | P3-3 (coordinate with Faces) | `src/planning.rs`, `src/app/ui_faces.rs`, `src/app/ui_inspector.rs` |

Items 2, 8 and the pure half of 9 have no UI and no cross-team dependency, so they can run in
parallel with 1 and 3. Items 6 and 7 should wait for the KP and Teams analysts' model decisions
(KnownPerson `role` / sidebar, TeamSport / staff list / member IDs). Use the adapters noted in each
item so the work isn't blocked.
