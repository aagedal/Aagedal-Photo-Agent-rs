import Foundation

let enc = JSONEncoder()
enc.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
func jv<T: Encodable>(_ v: T) -> Any { try! JSONSerialization.jsonObject(with: try! enc.encode(v), options: [.fragmentsAllowed]) }

struct Case { let recipe: BatchRenameRecipe; let ctx: BatchRenameContext }
var cases: [Case] = []

let fixedDates: [Double] = [
    1_767_225_599.5, // 2025-12-31T23:59:59.5Z
    1_774_746_000,   // 2026-03-29T01:00:00Z (EU DST start)
    1_774_745_999,
    1_793_062_800,   // 2026-10-25T01:00:00Z (EU DST end)
    1_783_000_000,
    951_782_400,     // 2000-02-29
]
let filenames = ["IMG_0001.CR3", "archive.tar.gz", ".hidden", "name.", "noext", "Ørsta kamp 1.jpg", "a b.c d", "x.JPG", ""]

func ctx(_ name: String, _ i: Int, cap: Double?, cre: Double?, mod: Double?, meta: [BatchRenameMetadataField: String] = [:], job: String? = nil, imp: String? = nil) -> BatchRenameContext {
    BatchRenameContext(originalFilename: name, sequenceIndex: i,
        captureDate: cap.map { Date(timeIntervalSince1970: $0) },
        fileCreationDate: cre.map { Date(timeIntervalSince1970: $0) },
        fileModificationDate: mod.map { Date(timeIntervalSince1970: $0) },
        metadata: meta, jobTitle: job, importTitle: imp)
}

// 1. Browser default over many filenames and sequence indices.
let browser = BatchRenameRecipe(name: "Browser rename", components: [
    .token(.originalStem), .literal("-"), .token(.sequence(BatchRenameSequence(start: 1, step: 1, padding: 3))), .literal("."), .token(.originalExtension)])
for (i, f) in filenames.enumerated() { cases.append(Case(recipe: browser, ctx: ctx(f, i, cap: nil, cre: nil, mod: nil))) }

// 2. Date formats across zones.
let formats = ["yyyyMMdd", "YYYYMMDD", "YYYY-MM-DD", "dd-mm-yyyy", "yyyy-MM-dd_HH.mm.ss", "EEE d MMM yy", "EEEE MMMM", "YYYY'W'ww", "D DDD", "h a K k", "QQQ QQQQ", "yyyy-MM-dd'T'HH:mm:ss.SSSZZZZZ", "Z xxx XXX", "G y yy yyyy u", "'it''s' HH:mm", "w W F e c", "MMMMM EEEEE EEEEEE"]
let zones = ["UTC", "Europe/Oslo", "America/New_York", "Asia/Kolkata", "Australia/Sydney"]
for z in zones { for f in formats { for d in fixedDates.prefix(4) {
    var r = BatchRenameRecipe(name: "d", components: [.token(.date(BatchRenameDateToken(source: .capture(fallback: .none), format: f)))], sanitization: .disabled, timeZoneIdentifier: z)
    r.unicodeNormalization = .none
    cases.append(Case(recipe: r, ctx: ctx("a.jpg", 0, cap: d, cre: nil, mod: nil)))
}}}
// Date sources and fallbacks
for fb in [BatchRenameCaptureDateFallback.none, .fileCreation, .fileModification] {
    let r = BatchRenameRecipe(name: "fb", components: [.token(.date(BatchRenameDateToken(source: .capture(fallback: fb)))), .literal("_"), .token(.date(BatchRenameDateToken(source: .fileCreation, format: "HH"))), .token(.date(BatchRenameDateToken(source: .fileModification, format: "mm")))], missingValuePolicy: .fallback("NA"))
    cases.append(Case(recipe: r, ctx: ctx("a.jpg", 0, cap: nil, cre: fixedDates[4], mod: fixedDates[5])))
    cases.append(Case(recipe: r, ctx: ctx("a.jpg", 0, cap: nil, cre: nil, mod: nil)))
}

// 3. Missing value policies
let allTokens: [BatchRenameComponent] = [.token(.metadata(.city)), .literal("_"), .token(.jobTitle), .literal("_"), .token(.importTitle), .literal("."), .token(.originalExtension)]
for p: BatchRenameMissingValuePolicy in [.empty, .fallback("x y"), .preserveOriginal, .skip, .block] {
    let r = BatchRenameRecipe(name: "m", components: allTokens, missingValuePolicy: p)
    cases.append(Case(recipe: r, ctx: ctx("IMG 1.jpg", 0, cap: nil, cre: nil, mod: nil, meta: [.city: "Oslo"])))
    cases.append(Case(recipe: r, ctx: ctx("IMG 1.jpg", 0, cap: nil, cre: nil, mod: nil, meta: [.city: "Oslo", .country: ""], job: "Job", imp: "Imp")))
}
// metadata fields all
let metaR = BatchRenameRecipe(name: "meta", components: BatchRenameMetadataField.allCases.flatMap { [BatchRenameComponent.token(.metadata($0)), .literal("|")] }, sanitization: .disabled, missingValuePolicy: .empty)
var allMeta: [BatchRenameMetadataField: String] = [:]
for (i, f) in BatchRenameMetadataField.allCases.enumerated() { allMeta[f] = "v\(i)" }
cases.append(Case(recipe: metaR, ctx: ctx("a.jpg", 0, cap: nil, cre: nil, mod: nil, meta: allMeta)))

// 4. Sequences
for (s, st, p, idx) in [(1, 1, 0, 0), (1, 1, 3, 41), (-5, 1, 4, 2), (10, -3, 2, 7), (0, 1, 20, 3), (Int.max, 1, 0, 1), (1, Int.max, 0, 2), (7, 0, 1, 99), (-1, -1, 3, 0)] {
    let r = BatchRenameRecipe(name: "s", components: [.literal("n"), .token(.sequence(BatchRenameSequence(start: s, step: st, padding: p)))], missingValuePolicy: .fallback("OVER"))
    cases.append(Case(recipe: r, ctx: ctx("a.jpg", idx, cap: nil, cre: nil, mod: nil)))
}

// 5. Substitutions, case, whitespace, sanitize, normalization
let texts = ["Hello  wOrld-foo_bar.baz qUx's ölé", "  ..Leading dots..  ", "a/b\\c:d?e%f*g|h\"i<j>k", "\u{200D}zw\u{00AD}j\tx\ny", "ﬁle Ａ e\u{301}", "", "...", " . ", "mixed ÇASE straße", "o'neil mcdonald 3rd-party x.y"]
let subsets: [[BatchRenameSubstitution]] = [
    [],
    [.literal(find: "o", replacement: "0", caseSensitive: true)],
    [.literal(find: "O", replacement: "[o]", caseSensitive: false)],
    [.regularExpression(pattern: "([a-z])([A-Z])", replacement: "$2$1", caseInsensitive: false, anchorsMatchLines: false)],
    [.regularExpression(pattern: "^\\s+|\\s+$", replacement: "", caseInsensitive: false, anchorsMatchLines: false), .literal(find: " ", replacement: "-", caseSensitive: true)],
    [.regularExpression(pattern: "(", replacement: "x", caseInsensitive: false, anchorsMatchLines: false)],
    [.regularExpression(pattern: "l+", replacement: "\\$L", caseInsensitive: true, anchorsMatchLines: false)],
]
let cases5: [(BatchRenameCaseConversion, BatchRenameWhitespaceRule, BatchRenameSanitization, BatchRenameUnicodeNormalization)] = [
    (.unchanged, .preserve, .filesystemSafe(), .canonicalComposed),
    (.lowercase, .replace(with: "_", collapseRuns: true), .filesystemSafe(), .none),
    (.uppercase, .replace(with: "", collapseRuns: false), .filesystemSafe(replacement: "-", collapseReplacementRuns: false), .canonicalDecomposed),
    (.titleCase, .replace(with: "-", collapseRuns: false), .filesystemSafe(replacement: "/", allowHiddenFiles: true, emptyFilenameFallback: "..fb.."), .compatibilityComposed),
    (.titleCase, .preserve, .disabled, .compatibilityDecomposed),
    (.unchanged, .replace(with: " ", collapseRuns: true), .filesystemSafe(replacement: "::", emptyFilenameFallback: "//"), .canonicalComposed),
]
for t in texts { for subs in subsets { for c in cases5 {
    let r = BatchRenameRecipe(name: "t", components: [.literal(t)], substitutions: subs, caseConversion: c.0, whitespace: c.1, sanitization: c.2, missingValuePolicy: .block, unicodeNormalization: c.3)
    cases.append(Case(recipe: r, ctx: ctx("a.jpg", 0, cap: nil, cre: nil, mod: nil)))
}}}

let renderer = BatchRenameRecipeRenderer()
var out: [[String: Any]] = []
for c in cases {
    let e = renderer.evaluate(c.recipe, context: c.ctx)
    var ctxObj: [String: Any] = ["originalFilename": c.ctx.originalFilename, "sequenceIndex": c.ctx.sequenceIndex]
    if let d = c.ctx.captureDate { ctxObj["captureDate"] = d.timeIntervalSince1970 }
    if let d = c.ctx.fileCreationDate { ctxObj["fileCreationDate"] = d.timeIntervalSince1970 }
    if let d = c.ctx.fileModificationDate { ctxObj["fileModificationDate"] = d.timeIntervalSince1970 }
    var m: [String: String] = [:]
    for (k, v) in c.ctx.metadata { m[k.rawValue] = v }
    ctxObj["metadata"] = m
    if let j = c.ctx.jobTitle { ctxObj["jobTitle"] = j }
    if let i = c.ctx.importTitle { ctxObj["importTitle"] = i }
    let disp: String
    switch e.disposition { case .rename: disp = "rename"; case .preserveOriginal: disp = "preserveOriginal"; case .skip: disp = "skip"; case .block: disp = "block" }
    var row: [String: Any] = ["recipe": jv(c.recipe), "context": ctxObj, "disposition": disp, "missing": e.missingValues.map { $0.componentIndex }, "problems": e.problems.count]
    if let p = e.proposedFilename { row["proposedFilename"] = p }
    out.append(row)
}
let data = try! JSONSerialization.data(withJSONObject: out, options: [.sortedKeys, .withoutEscapingSlashes])
FileManager.default.createFile(atPath: CommandLine.arguments[1], contents: data)
print(out.count)
