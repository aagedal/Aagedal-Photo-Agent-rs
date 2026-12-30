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

Each report has a SwiftUI spec with file:line references, an inventory of what Rust already
has, prioritized work items and a suggested implementation order.
