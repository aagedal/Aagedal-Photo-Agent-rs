# Localization

The app ships in English (source and fallback), Norwegian Bokmål (`nb`), German (`de`),
French (`fr`), Spanish (`es`) and Simplified Chinese (`zh-Hans`), like the SwiftUI app
(SwiftUI PR #185).

- `src/l10n.rs`: language resolution, `tr!`, `tr()`, and the catalog tests.
- `l10n/swiftui.json`: SwiftUI's `Localizable.xcstrings`, imported by
  `scripts/l10n/import_swift_catalog.py`. **Never edit it by hand**; re-import when SwiftUI's
  catalog changes. Keys are the English text, so a Rust string worded exactly like SwiftUI's
  is already translated.
- `l10n/rust-*.json`: translations for Rust-only strings, `{english: {nb, de, fr, es, zh-Hans}}`.
  They override `swiftui.json`. Use one file per area (`rust-settings.json`, `rust-faces.json`…)
  so parallel branches don't conflict.
- `build.rs` merges all catalogs into one table per language. The app parses only the
  active language's table, once.
- **Language**: `AAGEDAL_PHOTO_AGENT_LANGUAGE` (development override, such as `nb` or `de`), then
  `AppleLanguages` in SwiftUI's preferences domain, then the system's preferred languages.
  Settings › General › Language writes `AppleLanguages` where SwiftUI's picker does, so both apps
  follow one choice. As in SwiftUI, a change takes effect after a restart (the card offers
  Restart Now).
- UI language only. Metadata written to photos, keyword lists, Person Names, saved names,
  file and folder names, persisted values, logs, MCP protocol text and AI prompts stay English
  (or in the user's data language).

## Writing localizable code

```rust
.child(tr!("Copy JSON"))                            // &'static str
.child(tr!("Exported %lld photos", count))          // String
.child(tr!("%1$@ is #%2$lld", name, number))        // positional specifiers
let label: &str = tr(kind.english_name());          // runtime key (an enum's English name)
```

- Use Swift-style specifiers in keys: `%@` for strings and other `Display` values, `%lld` for
  integers, `%.1f` for floats, `%%` for a literal percent. Arguments are any `Display`.
- **Reuse SwiftUI's wording.** Before adding a key, run
  `python3 scripts/l10n/find_key.py "Your text"`. If SwiftUI has the same UI string with
  slightly different wording, punctuation (`…`, `’`) or specifiers, use SwiftUI's key exactly,
  as long as the English shown still fits. Tests that compare English output must keep passing.
- Write a whole sentence for each plural variant (`"1 photo"` / `"%lld photos"`). Never build
  a sentence from fragments, and never `format!` a translated fragment into English text.
- Enums shown in the UI: keep the persisted `rawValue`/serde names. Wrap the display name,
  for example `fn label(self) -> &'static str { match self { A => tr!("Name"), … } }`.
- Shared UI helpers that take a label (`render_toggle_row(title, …)`) can be converted either
  at each call site (`tr!("…")`) or inside the helper (`tr(title)`), but not both. `tr()` on
  text that is already translated returns it unchanged unless it happens to be another key.
- Don't translate strings that code compares later (`if label == "Keywords"`). Match on the
  enum instead, or leave it English and say so in a comment.
- Search: anything that matches a user's typed query against labels (Settings search, the
  command palette, menu filters) should match both the English and the translated text.
- Dates, times, numbers and lists shown in the UI go through `src/locale_format.rs`, which
  mirrors the Foundation styles SwiftUI uses (CLDR patterns for the six languages):
  - `format_date(d, DateStyle::…)`: `Abbreviated` ("Dec 31, 2026" / "31. des. 2026"), `Long`,
    and the template skeletons `MonthDay` (`MMMd`), `WeekdayDay` (`EEEd`), `WeekdayMonthDay`
    (`EEEdMMM`), `WeekdayMonthDayYear` (`EEEdMMMyyyy`) and `MonthYear` (`yMMMM`).
  - `format_time(t, TimeStyle::Shortened | Standard)`, `format_date_time`,
    `format_local_date_time`.
  - `month_name`, `month_abbrev` for pickers and calendar headers.
  - `format_int`, `format_decimal`, `format_file_size`, `localize_decimal_separator`
    (slider values), `format_list_and` / `format_list_or`.
  English follows the system region (US style for the US, international English elsewhere),
  and the clock follows macOS's 24-hour setting.
- Numeric `tr!` arguments (`%lld`, `%.1f`…) are localized automatically: the language's
  decimal separator, and digit grouping from 10 000 up (so years, pixel sizes, ISO values and
  jersey numbers stay ungrouped). Pre-format numbers you pass as `%@` with the helpers above.
- Never use these helpers for dates or numbers written to files, metadata, JSON or file names.

## Adding translations

1. `python3 scripts/l10n/missing.py [files…]` lists `tr!` keys without translations.
   `--template out.json` writes a template to fill in.
2. Translate each key into nb, de, fr, es and zh-Hans following
   [localization-translation-guide.md](localization-translation-guide.md) (macOS terminology,
   Lightroom terms for Develop, the glossary; German uses "du"). Keep every specifier, `…`,
   `\n`, and the leading and trailing spaces.
3. `python3 scripts/l10n/add_translations.py l10n/rust-<area>.json out.json` merges them. It
   rejects rows missing a language or with different specifiers.
4. `cargo test l10n` fails when any `tr!` literal lacks a translation, or when a Rust catalog
   row is incomplete or changes specifiers.

To check the result visually, run with `AAGEDAL_PHOTO_AGENT_LANGUAGE=de cargo run`.

## Updating from SwiftUI

```sh
python3 scripts/l10n/import_swift_catalog.py \
  ~/Developer/Aagedal-Photo-Agent/"Aagedal Photo Agent/Resources/Localizable.xcstrings"
python3 scripts/l10n/missing.py
```

Keys SwiftUI drops simply fall back to the Rust catalogs, or to English.
