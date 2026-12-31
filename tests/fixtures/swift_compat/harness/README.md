# SwiftUI golden-fixture harnesses

These Swift programs compile SwiftUI Aagedal Photo Agent's own model and renderer sources
(read-only, from the reference checkout) to produce the golden fixtures that the Rust
parity tests replay. Every input is synthetic; nothing reads user data.

## `rename_recipe_renders.swift` → `../rename_recipe_renders.json`

```sh
SWIFT_APP=~/Developer/Aagedal-Photo-Agent/Aagedal\ Photo\ Agent
swiftc -O -o /tmp/rename-harness \
  "$SWIFT_APP/Models/BatchRenameRecipe.swift" \
  "$SWIFT_APP/Utilities/BatchRenameRecipeRenderer.swift" \
  "$SWIFT_APP/Utilities/POSIXDateFormatters.swift" \
  rename_recipe_renders.swift
/tmp/rename-harness /tmp/rows.json
python3 - /tmp/rows.json ../rename_recipe_renders.json <<'PY'
import json, sys
rows = json.load(open(sys.argv[1]))
recipes, index, cases = [], {}, []
for row in rows:
    key = json.dumps(row.pop("recipe"), sort_keys=True)
    if key not in index:
        index[key] = len(recipes)
        recipes.append(json.loads(key))
    row["r"] = index[key]
    if row not in cases:
        cases.append(row)
json.dump({"generatedBy": "SwiftUI Aagedal Photo Agent @ <sha>: Models/BatchRenameRecipe.swift + "
           "Utilities/BatchRenameRecipeRenderer.swift", "recipes": recipes, "cases": cases},
          open(sys.argv[2], "w"), sort_keys=True, separators=(",", ":"), ensure_ascii=False)
PY
```

Dates in the fixture are seconds since 1970; the time zones come from the system tz database,
which the Rust side reads through `src/swift_tz.rs`.
