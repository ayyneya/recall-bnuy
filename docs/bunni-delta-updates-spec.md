# Bunni delta updates: implementation spec

Status: design, ready to implement. Bunni-only (never proposed to Recall).
Audience: the engineer who implements it from this page alone.
Written against branch `bnuy` at "Appearance Customization" (Recall 1.6.7 base), release `v1.6.7-bunni.3`.

Words used here: **base** is the installed app a patch starts from, **target** is the app a release ships,
**patch** is one file that turns one exact base into one exact target, **full path** is today's
download-the-DMG update, **publish job** is the `publish` job of `.github/workflows/fork-release.yml`.

---

## 1. Summary

- One **self-describing patch file per (base version, target version)**, attached to the target's GitHub
  release: `Recall-<to>.from-<from>.delta1`. CI makes one for each of the 3 newest earlier releases.
- A patch holds a file table (every file of the target with size, SHA-256, executable bit) and one
  LZMA-compressed stream of copy / add / insert operations for the files that changed. Changed files are
  diffed with the bsdiff algorithm; unchanged files are cloned from the installed app.
- `runtime.tar.gz` (240 MB of the 251 MB) is handled **through** its gzip layer: inflate the old one, patch
  the tar inside member by member, deflate again with the same parameters Recall's build used. The result is
  byte-identical (proved here on the real file, section 9), so the code signature still seals it.
- The client builds the complete new bundle in the same hidden staging folder the full path uses, checks
  every file's SHA-256, then runs **the existing** `UpdateInstaller.verify` (strict code-signature check
  against the certificate that signed the running app) and **the existing** atomic swap. Nothing is ever
  changed in place.
- **Any** failure before the swap falls back to the unchanged full path in the same click. A patch can
  only save time; it cannot produce an app the full path would not have produced.
- No new dependency: Swift + `Compression` + system `zlib` + `CryptoKit` in the app; one C file and one
  Python file (system libraries only) in CI.
- Recall files touched: **2 lines** (one in `AppModel.swift`, one in `UtilitySheets.swift`).

Measured on the real releases (section 14): `1.6.7-bunni.2 -> 1.6.7-bunni.3` is **1.67 MB** in this format
(bsdiff+bzip2 gives 1.99 MB; the DMG is 251.1 MB). Expected: 1-2 MB for a Bunni-only release, 2-7 MB when
Recall also changed the engine.

---

## 2. What the repo does today (facts this design rests on)

| Fact | Where |
|---|---|
| The updater asks `releases/latest`, picks the asset named `<anything>-<version>.dmg`, checks size and SHA-256 (GitHub's asset `digest`, else a `.sha256` asset), mounts it, checks the app's signature, `ditto`s it to `<parent>/.<App name> <version>.app`, checks again, `replaceItemAt`, relaunches. | `app/Sources/UpdateService.swift` (`UpdateCheck`, `UpdateInstaller`) |
| The signature check is `identifier "<id>" and certificate leaf = H"<sha1>"` with `kSecCSCheckAllArchitectures, kSecCSStrictValidate, kSecCSCheckNestedCode`, where the SHA-1 is the leaf certificate of the **running** app, plus bundle id, version and `LSMinimumSystemVersion`. | `UpdateInstaller.team(of:)`, `UpdateInstaller.verify` |
| The only caller of the install is `AppModel.installUpdate()`; it closes Battle.net first, sets `.downloading(fraction)`, calls `UpdateInstaller.install(item, over:, team:, identifier:, work:, progress)`, then `.installing`, `relaunch`, `quit`. `cancelUpdateDownload()` cancels that task. Work folder: `~/Library/Caches/org.overwatch2mac.launcher/update`. | `app/Sources/AppModel.swift` |
| UI: `UpdateSheet` (available / downloading % / installing), the footer's `VersionStatus`, and Settings > General > **Updates** row (`status`, "Update..." / "Check Now", automatic-check switch). Bunni already has its own line in the sheet: `BunniUpdateSource`. | `app/Sources/UtilitySheets.swift`, `SetupView.swift`, `Bunni/BunniLook.swift` |
| Fork strings are translated in the fork's own tables `app/Resources/Discord/Localizations/{ko,zh-Hans}.json`, merged at build; `tests/test_localization.py` fails on any untranslated `L("...")` and on on-screen text without `L`. | `scripts/discord_translations.py` |
| The bundle is **251 files, no symlinks, 7 executables**; app is arm64, minimum macOS **26.5**. Layout: `Contents/{Info.plist, MacOS/Recall (21 MB), Helpers/{ow2-setup, ow2-pipeline, libpipeline_prepare.dylib, pipeline-prepare, pipeline-warm, Rosetta Check.app}, Resources/{runtime.tar.gz (240 MB), release.json, *.lproj, Licenses/ (208 files), images, fonts}, _CodeSignature/CodeResources}`. | `scripts/build_native_app.py`, the 1.6.7-bunni.3 DMG |
| `runtime.tar.gz` is Recall's own file, copied byte for byte out of Recall's DMG and pinned by `runtimeSHA256` in `release.json`. It stays in the bundle and is unpacked **at run time** by `ow2-setup install-runtime --archive ... --sha256 ...` into the data folder (first setup, a new engine version, Repair). The worker reads gzip+tar only. | `scripts/fork_release.py`, `AppModel.swift` (`install-runtime`), `scripts/portable_setup.m` |
| Recall changes the engine in **every** release (16 of 16 `runtimeVersion` bumps in `release.json`'s history). Bunni-only releases (`-bunni.2`, `.3`) keep it. | `git log -- app/Resources/release.json` |
| CI: `check` -> `build` (macos-26, no secrets: merge, optional Claude fix, `scripts/fork_check.sh`, `scripts/fork_release.py`) -> `publish` (macos-26, holds the certificate and the write token; checks out `bnuy` as it was **before** the merge, refuses a merge that changes the release files, signs each helper and the app with `--timestamp=none`, `hdiutil create -fs HFS+ -format UDZO`, `gh release create ... Recall-$VERSION.dmg Recall-$VERSION.dmg.sha256`). | `.github/workflows/fork-release.yml` |
| The publish job "runs no script from the repository, merged or not". The merge-fixing Claude cannot edit `.github/**` or `scripts/fork_*`. | same, `.github/fork-release-claude.md` |
| Tests are plain `@main` Swift programs with `precondition`, compiled by `swiftc` in `scripts/fork_check.sh` (most compile every app source, about 4 minutes each; `UpdateServiceTests` compiles 4 files and is fast), plus Python `unittest` files. A hook test pins each fork line inside Recall's files (`tests/test_discord_hooks.py`). | `scripts/fork_check.sh`, `tests/` |
| `scripts/audit_public_source.py` (pre-commit, pre-push, CI) rejects symlinks, binary files, files over 2 MB, paths with a component named `runtime`/`logs`/`downloads` or ending `.gz .zip .xz .dylib .app .dmg .csv .jsonl`, and any `/Users/<name>/` path other than `runner`, `example`, `Shared`. | `scripts/audit_public_source.py` |
| Old clients ignore unknown release assets: they only look at names ending `-<version>.dmg` and `<that name>.sha256`. | `UpdateCheck.parse` |

Re-signing means every Mach-O and `CodeResources` differ in every release even when the code is the same;
those patches are about 0.6 KB each (section 14).

---

## 3. The approach, and why

### 3.1 Chosen

Per-file manifest + per-file binary diff, packed into one file per (base, target), direct from each of the
last 3 releases, with a gzip-transparent diff for `runtime.tar.gz`, built into a staging bundle and
verified by SHA-256 per file and by the existing code-signature check.

### 3.2 Alternatives considered

| Alternative | Why not |
|---|---|
| **Whole-archive patch** (tar the app, `zstd --patch-from` / bsdiff the tar) | Needs a byte-stable archive of the installed app on the client, 0.5-4 GB of memory for a 251 MB input, and still cannot see inside the gzip. No per-file verification or cloning. |
| **zstd `--patch-from` per file** | zstd is not on macOS; the app would bundle and sign a new helper (a new dependency inside Recall's build script). On recompiled arm64 code it is also worse than bsdiff, which subtracts bytes so shifted addresses become zeros. |
| **System `/usr/bin/bspatch`** | Not guaranteed on every macOS 26.x/27; loads old+new fully into memory; bzip2. The applier is 60 lines of Swift, so nothing is gained. |
| **Sparkle + BinaryDelta** | A framework, its own update feed and EdDSA keys, and edits throughout Recall's updater: maximum merge friction. Its design (per-file bsdiff, tree hashes, apply to a copy) is what this spec keeps. |
| **Content-addressed files** (download only changed files, whole) | Works from any base, but the main binary alone is about 7 MB compressed against 1 MB as a diff, and the engine is all or nothing. |
| **Chains of patches** (N-2 -> N-1 -> N) | Every link is another full build and verify (and another 700 MB inflate/deflate when the engine changed) and another way to fail. A direct patch costs CI about 15 s. |
| **Patching the installed bundle in place** | A crash mid-way leaves a broken app, and modifying a running signed Mach-O gets the process killed. Never. |
| **Storing the engine uncompressed in Bunni's bundle** | Makes the diff trivial but adds 450 MB to every install and departs from the archive Recall's worker and `release.json` describe. |
| **Byte diff of the two `.tar.gz` files** | Deflate output diverges at the first changed member and never re-synchronises; the patch would be about as large as the file. |

### 3.3 Invariants (the implementation must keep all of these)

1. The installed app is not written to until the final `replaceItemAt`.
2. The staged bundle is byte-identical to the app inside the target's DMG: same file set, bytes,
   executable bits, symlink targets. CI proves it for every patch before publishing; the client proves it
   again per file and with the signature check.
3. From `UpdateInstaller.verify` onward the delta path **is** the full path's code.
4. Every failure before the swap ends in the full path (except the player's own Cancel).
5. Deleting a `.delta1` asset from a release turns the patch off for everyone, at once, with no new build.

---

## 4. Patch format `delta1`

### 4.1 File name and discovery

`Recall-<to>.from-<from>.delta1`, for example `Recall-1.6.8-bunni.from-1.6.7-bunni.3.delta1`.
`<to>` and `<from>` are `CFBundleShortVersionString` values. Characters are `[A-Za-z0-9.-]` only, so GitHub
does not rewrite the name. It is attached to release `v<to>`, beside the DMG.

The digit is the format version. A later incompatible format ships as `.delta2` beside `.delta1` for as
long as clients of both kinds exist; no client ever downloads a format it cannot read.

The client matches by suffix, as the DMG rule does (`<anything>-<version>.dmg`), so a renamed app cannot
strand anyone: exactly one asset whose name ends with `-<to>.from-<from>.delta1`.

### 4.2 Container

```
offset 0   12 bytes   ASCII "BUNNIDELTA1\n"
offset 12  to EOF     one XZ stream (LZMA2), written by Apple's Compression framework (COMPRESSION_LZMA)
```

The decompressed XZ payload is:

```
u32le   headerLength                (1 ... 4 MiB)
bytes   header                      UTF-8 JSON, headerLength bytes
bytes   ops                         exactly header.opsSize bytes; nothing after
```

### 4.3 Header (JSON)

Unknown keys are ignored (room for additions); `format` must be exactly `1`.

| Key | Type | Meaning |
|---|---|---|
| `format` | int | `1` |
| `identifier` | string | `CFBundleIdentifier` of base and target (`org.overwatch2mac.launcher.bunni`) |
| `from` | string | base `CFBundleShortVersionString` |
| `to` | string | target `CFBundleShortVersionString` |
| `opsSize` | int | bytes of ops after the header |
| `outputSize` | int | sum of `size` over all `file` entries (progress and space checks) |
| `generator` | string | free text for diagnostics, e.g. `fork_delta.py 1` |
| `entries` | array | every directory, file and symlink of the target, see below |

Entry:

| Key | Type | For | Meaning |
|---|---|---|---|
| `path` | string | all | relative to the `.app` folder, `/`-separated, starts with `Contents` |
| `type` | string | all | `"dir"`, `"file"` or `"link"` |
| `target` | string | link | the symlink's text |
| `size` | int | file | bytes of the target file |
| `sha256` | string | file | 64 lowercase hex |
| `executable` | bool | file | present and `true` for mode 0755; absent means 0644 |
| `source` | string | file | `"keep"` (identical to a base file), `"patch"` (ops over a base file), `"new"` (ops, no base) |
| `base` | object | keep, patch | `{"path","size","sha256"}`. May be omitted for `keep` when the base file has the same path (size and hash are then the entry's own). For `keep` from another path only `path` is required. Required in full for `patch`. |
| `gzip` | object | patch | the gzip re-wrap of section 4.5; absent for an ordinary patch |

`gzip` object: `{"header": hex, "trailer": hex (16 hex digits), "level": 1-9, "memLevel": 1-9,
"strategy": 0-4, "rawSize": int, "baseRawSize": int}`.

Rules the generator guarantees and the client enforces (any breach is `delta_bad_header`):

- `entries` are strictly ascending by the UTF-8 bytes of `path` (so a directory precedes its contents and
  no path repeats). No two paths are equal ignoring ASCII case.
- A path is 1-1024 bytes of printable ASCII (0x20-0x7E), has no empty, `.` or `..` component, no backslash,
  no leading `/`, and its first component is `Contents`. Every entry's parent is an earlier `dir` entry
  (or is `Contents` itself, which must be the first entry).
- A link's `target` is relative, non-empty, has no NUL, and its `..` components never climb above the
  `.app` folder from the link's own directory.
- At most 20 000 entries; `outputSize` at most 4 GiB; `opsSize` at most 2 GiB.
- `Contents/Info.plist` and `Contents/_CodeSignature/CodeResources` are present as files.

Example (shortened):

```json
{"format":1,"identifier":"org.overwatch2mac.launcher.bunni","from":"1.6.7-bunni.2","to":"1.6.7-bunni.3",
 "opsSize":12410220,"outputSize":263947291,"generator":"fork_delta.py 1","entries":[
 {"path":"Contents","type":"dir"},
 {"path":"Contents/Helpers","type":"dir"},
 {"path":"Contents/Helpers/ow2-setup","type":"file","size":277376,"sha256":"...","executable":true,
  "source":"patch","base":{"path":"Contents/Helpers/ow2-setup","size":277376,"sha256":"..."}},
 {"path":"Contents/Info.plist","type":"file","size":1336,"sha256":"...","source":"patch",
  "base":{"path":"Contents/Info.plist","size":1336,"sha256":"..."}},
 {"path":"Contents/Resources/AppIcon.png","type":"file","size":673457,"sha256":"...","source":"new"},
 {"path":"Contents/Resources/Wordmark.png","type":"file","size":177207,"sha256":"...","source":"keep"},
 {"path":"Contents/Resources/runtime.tar.gz","type":"file","size":240118761,"sha256":"...","source":"keep"}
]}
```

### 4.4 Ops

For each `file` entry whose `source` is `patch` or `new`, in `entries` order, the ops stream holds:

```
entryOps := op* END
COPY     := 0x01  u64le baseOffset  u64le length                    out += base[baseOffset ..< +length]
ADD      := 0x02  u64le baseOffset  u64le length  byte[length] d    out[i] = base[baseOffset+i] &+ d[i]   (mod 256)
INSERT   := 0x03  u64le length  byte[length]                        out += the bytes
END      := 0x00
```

- `base` is the entry's base file; for a `gzip` entry it is the base file's **inflated** content.
- `length` is at least 1. `baseOffset + length` must not exceed the base size. The running output
  length must never exceed the expected size. A `new` entry may hold `INSERT` only.
- At `END` the output length equals `size` (for a `gzip` entry: `gzip.rawSize`).
- After the last entry's `END` exactly `opsSize` bytes have been consumed and the XZ stream is at its end.
- Any other byte where an op is expected, or a short read, is `delta_bad_ops`.

`keep` entries have no ops. A zero-length file is `new` with just `END`.

### 4.5 The gzip re-wrap

For a `patch` entry with `gzip`, the target file is, exactly:

```
bytes(header)  +  rawDeflate(raw, level, memLevel, strategy)  +  bytes(trailer)
```

where `raw` is the ops' output (`rawSize` bytes) and `rawDeflate` is zlib's `deflateInit2(level,
Z_DEFLATED, -15, memLevel, strategy)` fed with `Z_NO_FLUSH` and finished with `Z_FINISH`. zlib's output
for these calls does not depend on how the input is chunked (verified: random chunk sizes give the same
bytes). `header` and `trailer` are copied verbatim (the trailer is the gzip CRC-32 and length; it is not
recomputed). The entry's `size` and `sha256` describe the finished `.gz` file.

### 4.6 Limits (constants, both sides)

| Constant | Value |
|---|---|
| Header length | <= 4 MiB |
| Entries | <= 20 000 |
| `opsSize` | <= 2 GiB |
| `outputSize` | <= 4 GiB |
| Patch asset size the client accepts | <= 50 % of the DMG's size and <= 512 MiB |
| Patch size CI publishes | <= 30 % of the DMG's size |
| Largest input to one bsdiff run (CI) | 64 MiB per side |

---

## 5. Client

All new code is in two new files. Neither may import SwiftUI or AppKit, so both compile in the small test
build (section 11.1).

### 5.1 `app/Sources/Bunni/BunniDelta.swift`: format and applier

Imports: `Foundation`, `CryptoKit`, `Compression`, `zlib`, `Darwin`. Depends on **no other app file**.
Everything is synchronous and blocking; callers run it off the main thread.

```swift
struct BunniDeltaError: Error, Equatable {
    let code: String      // one of the codes in 5.6
    let at: String        // a path or short token for the log; "" when there is none
}

enum BunniDelta {
    static let format = 1
    static let magic = Array("BUNNIDELTA1\n".utf8)

    struct Header: Decodable, Equatable {
        let format: Int
        let identifier: String
        let from: String
        let to: String
        let opsSize: Int64
        let outputSize: Int64
        let entries: [Entry]
    }
    struct Entry: Decodable, Equatable {
        let path: String
        let type: String
        let target: String?
        let size: Int64?
        let sha256: String?
        let executable: Bool?
        let source: String?
        let base: Base?
        let gzip: Gzip?
    }
    struct Base: Decodable, Equatable { let path: String; let size: Int64?; let sha256: String? }
    struct Gzip: Decodable, Equatable {
        let header: String; let trailer: String
        let level: Int32; let memLevel: Int32; let strategy: Int32
        let rawSize: Int64; let baseRawSize: Int64
    }
    /// A parsed, validated patch. Opening reads only the header.
    struct Patch { let file: URL; let header: Header }

    /// Checks the magic, decodes and validates the header (every rule of 4.3 and 4.6).
    static func open(_ file: URL) throws -> Patch

    /// Bytes the build needs free: (on the app's volume, in the scratch folder).
    static func space(_ patch: Patch, cloning: Bool) -> (staged: Int64, scratch: Int64)

    /// Every base file a `patch` entry names: a regular file (lstat, not a link) of the stated size and
    /// SHA-256. Every base file a `keep` entry names: a regular file of the stated size.
    static func checkBase(_ patch: Patch, base app: URL) throws

    /// Creates `staged` (which must not exist) as the complete target bundle. `scratch` is an empty folder
    /// this call may fill and empties again. `progress` gets 0...1 by output bytes. `stop` is polled at
    /// least every 1 MiB; when it returns true the call throws `delta_stopped`.
    static func build(_ patch: Patch, base app: URL, staged: URL, scratch: URL,
                      progress: (Double) -> Void, stop: () -> Bool) throws

    static func sha256(of file: URL) throws -> String     // streaming, 4 MiB chunks
}
```

`build`, exactly:

1. `mkdir(staged, 0755)`; fail if it exists.
2. Open the patch, skip 12 bytes, start an LZMA decoder over the rest (`InputFilter(.decompress, using:
   .lzma)` reading 64 KiB at a time from a `FileHandle`, or the C `compression_stream` API: same result).
   Wrap it in a reader with `read(exactly:)` that throws `delta_decode_failed` on a decoder error and
   `delta_bad_ops` on a short read, and counts bytes. Read the `u32le` length and skip the header (it was
   validated by `open`; compare its bytes' SHA-256 with what `open` saw, so the file cannot change in
   between).
3. For each entry in order (poll `stop` and the time budget of 5.3 first):
   - `dir`: `mkdir(path, 0755)`.
   - `link`: `symlink(target, path)`.
   - `file`, `keep`: `clonefile(basePath, path, CLONE_NOFOLLOW)`; if it fails for any reason, copy the
     bytes (`copyfile` with `COPYFILE_DATA`, or read/write). Then remove every extended attribute from the
     new file (`listxattr`/`removexattr` with `XATTR_NOFOLLOW`, errors ignored: `com.apple.provenance`
     cannot be removed and does no harm), `chmod`, and hash **the new file**: size and SHA-256 must equal
     the entry's, else `delta_base_mismatch` with the path.
   - `file`, `new` or plain `patch`: create with `open(O_WRONLY|O_CREAT|O_EXCL|O_NOFOLLOW, 0644)`. For
     `patch`, map the base file read-only (`Data(contentsOf:options:.alwaysMapped)`; an empty base is an
     empty buffer). Run the ops, writing in chunks of at most 1 MiB and feeding the same bytes to a
     `SHA256`. At `END`: length and hash must equal the entry's, else `delta_output_mismatch`. `fsync`,
     close, `chmod` (0755 when `executable`, else 0644).
   - `file`, `patch` with `gzip`: inflate the base file (zlib `inflateInit2` with window bits `15+16`)
     into `scratch/base.raw`; it must end with `Z_STREAM_END` exactly at the end of the file and be
     `baseRawSize` bytes, else `delta_base_mismatch`. Map `base.raw`. Create the output file, write the
     `header` bytes, start `deflateInit2_(&z, level, Z_DEFLATED, -15, memLevel, strategy, ZLIB_VERSION,
     Int32(MemoryLayout<z_stream>.size))`, run the ops with their output going into `deflate(..,
     Z_NO_FLUSH)`, then `deflate(.., Z_FINISH)` until `Z_STREAM_END`, write the `trailer` bytes. Hash
     everything written. The raw length must be `rawSize`; the file's size and hash must equal the
     entry's, else `delta_gzip_mismatch`. Delete `base.raw`.
4. After the last entry the reader must be at `opsSize` and the decoder at end of stream, else
   `delta_bad_ops`.
5. On any throw, remove `staged` and empty `scratch` before rethrowing.

Notes for the implementer:

- Compare paths and check ordering on `Array(path.utf8)`, not on `String`.
- The `ADD` loop is `out[i] = base[o+i] &+ d[i]` over unsafe buffers; do not build it from `Data`
  subscripts.
- Never follow a symlink when creating: every parent was created by this call as a real directory, and
  files are opened `O_EXCL|O_NOFOLLOW`.
- `import zlib` works with plain `swiftc` on macOS (the SDK has the module and links `libz`). The
  `deflateInit2`/`inflateInit2` macros are not imported; call the underscore functions as shown. If the
  module is ever missing, `dlopen("/usr/lib/libz.1.dylib")` + `dlsym` is the fallback (the app already
  does this for `SecTranslocateCreateOriginalPathForURL`).
- `tests/test_localization.py` treats a string literal on a line that has `title:`, `subtitle:`,
  `detail:`, `text:`, `message:`, `button:`, `notice =`, `stage =`, `prompt =`, `add(`, `row(`, `note(`,
  `action(`, `choice(`, `paragraph(` or `requirement(` as on-screen text that needs `L(...)`. Name fields
  and helpers accordingly (`code:` and `forKey:` are exempt; this spec uses `code` and `at`).

### 5.2 `app/Sources/Bunni/BunniUpdate.swift`: finding, downloading, deciding, falling back

Imports: `Foundation`, `CryptoKit`, `Observation`, `os`. Uses `AvailableUpdate`, `UpdateCheck`,
`UpdateInstaller` (UpdateService.swift), `Brand`.

```swift
enum BunniUpdate {
    struct Offer: Equatable, Sendable {
        let url: URL; let size: Int64; let sha256: String; let from: String; let to: String
    }
    /// Seams for tests; `.live` is the real thing.
    struct Seams: @unchecked Sendable {
        var defaults: UserDefaults
        var findOffer: @Sendable (_ update: AvailableUpdate, _ from: String) async -> Offer?
        var verify: @Sendable (_ app: URL, _ team: String, _ identifier: String, _ version: String) throws -> Void
        var full: @Sendable (_ update: AvailableUpdate, _ app: URL, _ team: String, _ identifier: String,
                             _ work: URL, _ progress: @escaping @Sendable (Double) -> Void) async throws -> Void
        static let live: Seams      // .standard, fetchOffer, UpdateInstaller.verify, UpdateInstaller.install
    }

    /// The patch asset for from -> to in GitHub's JSON for one release. Nil unless everything holds (5.2.1).
    static func offer(in release: Data, from: String, to: String, fullSize: Int64) -> Offer?
    /// GET https://api.github.com/repos/<Brand.forkPath>/releases/tags/v<update.version>; nil on any failure.
    static func fetchOffer(for update: AvailableUpdate, from: String) async -> Offer?

    /// Same signature as UpdateInstaller.install, which it replaces at the one call site.
    static func install(_ update: AvailableUpdate, over app: URL, team: String, identifier: String,
                        work: URL, progress: @escaping @Sendable (Double) -> Void) async throws
    static func install(_ update: AvailableUpdate, over app: URL, team: String, identifier: String,
                        work: URL, progress: @escaping @Sendable (Double) -> Void, seams: Seams) async throws
    static func installDelta(_ offer: Offer, _ update: AvailableUpdate, over app: URL, team: String,
                             identifier: String, work: URL,
                             progress: @escaping @Sendable (Double) -> Void, seams: Seams) async throws
}

enum BunniDownload {
    /// Resumable, atomic download: `<file>.part` grows, is checked (size, SHA-256), then renamed to `file`.
    static func fetch(_ url: URL, to file: URL, size: Int64, sha256: String,
                      progress: @escaping @Sendable (Double) -> Void) async throws
}

/// What the update sheet shows as the download size.
@MainActor @Observable final class BunniDeltaOffer {
    static let shared = BunniDeltaOffer()
    private(set) var sizes: [String: Int64] = [:]            // offered version -> bytes to download
    func look(_ update: AvailableUpdate) async               // once per version per 10 minutes
}
```

#### 5.2.1 `offer(in:from:to:fullSize:)`

Returns an offer only when all of this is true; otherwise nil:

- the JSON is an object, `draft` and `prerelease` are not true, `tag_name` is `v<to>` or `<to>`;
- exactly one element of `assets` has a `name` ending `-<to>.from-<from>.delta1`;
- its `state`, when present, is `"uploaded"`;
- its `browser_download_url` parses and has scheme `https`;
- its `size` is > 0, <= `fullSize / 2` and <= 512 MiB;
- its `digest` is `sha256:` followed by 64 hex digits (lower-cased for the offer).

`fetchOffer` sends `Accept: application/vnd.github+json` and `User-Agent: Brand.name`, ephemeral session,
10 s timeout, exactly like `UpdateCheck.latest`. Any error, any status other than 200 (rate limit
included): nil. It is one more anonymous request to GitHub's public API; nothing about the player or the
Mac is sent, so the Settings sentence stays true.

Asking again at install time (instead of remembering assets from the update check) costs one request and
means a patch attached a few seconds after the release, or deleted as a kill switch, is seen correctly,
and `UpdateService.swift` needs no edit.

#### 5.2.2 `install` (the decision and the fallback)

```
1. delta allowed?  seams.defaults "bunniDeltaUpdates" is not false
                   AND app's folder and app are writable (FileManager.isWritableFile, as the full path checks)
                   AND app path does not start with "/Volumes/" and does not contain "/AppTranslocation/"
   from = CFBundleShortVersionString read from app/Contents/Info.plist on disk
2. if allowed: offer = await seams.findOffer(update, from)
3. if offer != nil:
       do    { try await installDelta(...); record("delta ok ..."); return }
       catch { if Task.isCancelled or error is CancellationError -> rethrow (no fallback)
               record("delta failed <code> <at>") }
4. progress(0); try await seams.full(update, app, team, identifier, work, progress)
```

`record` writes one line to `Logger(subsystem: identifier, category: "update")` and stores it in defaults
key `bunniLastUpdate` (for support: `defaults read org.overwatch2mac.launcher.bunni bunniLastUpdate`),
for example `delta 1.6.7-bunni.3>1.6.8-bunni ok 2.1 MB 4.2s` or
`delta 1.6.7-bunni.3>1.6.8-bunni failed delta_base_mismatch Contents/MacOS/Recall; full download`.

#### 5.2.3 `installDelta`

`room = work.deletingLastPathComponent().appendingPathComponent("update-delta")` (beside the full path's
`update` folder, which that path deletes at its start and end). `name` is the app's file name without
`.app`. `pair = "<from>><to>"`.

```
 1. offer.from == from and offer.to == update.version, else delta_wrong_app
 2. defaults "bunniDeltaAttempt" == pair  ->  throw delta_previous_attempt           (one strike, 5.4)
 3. create room; delete everything in it except "<offer.sha256>.delta1.part" younger than 7 days
 4. BunniDownload.fetch(offer.url, to: room/<sha256>.delta1, size, sha256)            progress 0.00-0.25
 5. patch = BunniDelta.open(file)
    header.identifier == identifier, header.from == from, header.to == update.version, else delta_wrong_app
    if any entry has gzip and defaults "bunniDeltaGzipBroken" == ProcessInfo.operatingSystemVersionString
        -> throw delta_gzip_unsupported
 6. space: BunniDelta.space(patch, cloning: volumeSupportsFileCloning of the app's volume)
    available (volumeAvailableCapacityForImportantUsage) on the app's volume >= staged + 64 MiB, and on
    room's volume >= scratch + 64 MiB (add the two when it is one volume), else delta_no_space
 7. defaults "bunniDeltaAttempt" = pair; CFPreferencesAppSynchronize
 8. remove every item of the app's folder whose name matches  ^\.<name> .+\.app$      (stale staging)
    staged = <app's folder>/.<name> <update.version>.app                               (the full path's name)
 9. off the main thread, with a stop flag set by withTaskCancellationHandler and by a 10-minute budget:
        BunniDelta.checkBase(patch, base: app)
        BunniDelta.build(patch, base: app, staged: staged, scratch: room/scratch, ...)   progress 0.25-0.92
10. seams.verify(staged, team, identifier, update.version)        = UpdateInstaller.verify  -> delta_signature_invalid
11. open staged/Contents/Info.plist, fcntl(F_FULLFSYNC) (failure ignored), close
12. try Task.checkCancellation()
13. _ = try FileManager.default.replaceItemAt(app, withItemAt: staged)                -> delta_swap_failed
14. remove defaults "bunniDeltaAttempt"; remove room; progress(1)
```

On a throw: remove `staged` and `room/scratch`. Delete the downloaded patch unless the failure was the
download itself (then the `.part` stays for the next try). On `delta_gzip_mismatch` also set
`bunniDeltaGzipBroken` to `ProcessInfo.processInfo.operatingSystemVersionString`. On a clean Cancel
remove `bunniDeltaAttempt` (a cancel is not a failure).

`space`: `staged` = sum of sizes of `new`/`patch` files, plus the `keep` files too when `cloning` is
false. `scratch` = the patch's own size is already on disk, so just the largest `gzip.baseRawSize`
(0 when there is none).

#### 5.2.4 `BunniDownload.fetch`

- If `file` exists with the right size and hash, return. `part = file + ".part"`.
- `have = size of part` (0 when missing; delete `part` when `have >= size`).
- `GET url` with `Accept: application/octet-stream`, and `Range: bytes=<have>-` when `have > 0`, through a
  `URLSessionDataDelegate` on an ephemeral session (redirects followed; GitHub redirects to its asset
  host, which honours `Range`). Response `206` whose `Content-Range` starts at `have`: append. Response
  `200`: truncate and write from 0. `416`: delete `part`, start over once. Anything else:
  `delta_download_failed`.
- Write each `didReceive data` chunk to a `FileHandle`; `progress((have + written) / size)`.
- On `URLError` `.networkConnectionLost`, `.timedOut`, `.notConnectedToInternet`,
  `.cannotConnectToHost`: wait 2 s and resume, at most 2 times; then `delta_download_failed`, keeping
  `part`.
- When the task ends: `part` must be exactly `size` bytes with SHA-256 `sha256`, else delete it and throw
  `delta_hash_mismatch`. Then `rename(part, file)`.
- Task cancellation cancels the request and throws `CancellationError`; `part` stays.

The name of the file is the content's SHA-256, so a `.part` can never be continued with another release's
bytes.

### 5.3 Hooks in Recall's files (the only two)

`app/Sources/AppModel.swift`, in `func installUpdate()`: the line

```swift
try await UpdateInstaller.install(item,over:Bundle.main.bundleURL,team:team,identifier:identifier,work:work) { fraction in
```

becomes

```swift
try await BunniUpdate.install(item,over:Bundle.main.bundleURL,team:team,identifier:identifier,work:work) { fraction in
```

`app/Sources/UtilitySheets.swift`, in `struct UpdateSheet`: `BunniUpdateSource().padding(.top,-16)` becomes
`BunniUpdateSource(update:item).padding(.top,-16)`.

Both are pinned by a hook test (11.2) and named in `.github/fork-release-claude.md` (8.4) so a merge that
drops one fails the check instead of quietly turning patches off. `UpdateService.swift` is not edited.

### 5.4 Failure handling, case by case

| What goes wrong | What the client does |
|---|---|
| No `.delta1` for this base (too old, first patch-capable release, asset deleted), API error, rate limit | Full path. |
| Patch download interrupted | Resume twice, then full path. The `.part` is kept 7 days, so a later try continues it. |
| Patch SHA-256 or size wrong | Delete it; full path. |
| Header invalid, unknown format, wrong app or versions | Full path. |
| Installed app modified or damaged (any base size/hash differs, a file is missing or is a link) | `delta_base_mismatch`; full path. |
| Not enough free space (checked first; also `ENOSPC` on any write) | Staging removed; full path, which reports its own error if it does not fit either. |
| Ops invalid, LZMA error, output hash wrong | Staging removed; full path. |
| Re-deflated engine differs (this macOS's zlib does not reproduce it) | Full path; remembered for this macOS build so patches with a gzip entry are skipped until macOS changes. |
| Signature check of the staged bundle fails | Staging removed; full path. |
| Swap fails | Staging removed; full path (which will most likely report the same folder problem). |
| Build runs longer than 10 minutes | Stopped; full path. |
| Player presses Cancel | Everything removed; back to "Update available"; no fallback. |
| App killed, crash, power loss during the build | The installed app was never touched. Next update: `bunniDeltaAttempt` still names this pair, so the patch is skipped and the full path runs; stale staging and scratch are removed at the next attempt. |
| Power loss right after the swap | New files were `fsync`ed and the volume flushed (`F_FULLFSYNC`) before the swap. |

The one-strike rule (`bunniDeltaAttempt`) is set only after the patch has been downloaded and checked, so
a network failure never costs the patch; a failed, crashed or hung **apply** is never tried twice for the
same pair.

There is no rollback after the swap because there is nothing to roll back to that would be more correct:
the swapped-in bundle is byte-identical to the DMG's. (Keeping the previous version for a release that is
itself bad is a different feature and is not part of this.)

### 5.5 Disk, memory, time

| | Same engine | Engine changed |
|---|---|---|
| Download | 1-2 MB | 2-7 MB |
| Extra disk during the update (APFS) | about 25 MB (changed files; unchanged ones are clones) | about 700 MB scratch (inflated old engine) + 240 MB new engine + 25 MB |
| Extra disk when the volume cannot clone | about 251 MB (as the full path) | about 950 MB |
| Memory | under 50 MB resident; base files are mapped, not read | same |
| Time on Apple Silicon (estimate) | 3-5 s | 15-25 s (inflate 240 MB, deflate 698 MB at level 3) |
| Full path, for comparison | 251 MB download, then about 500 MB of disk | same |

### 5.6 Error codes

`delta_previous_attempt`, `delta_wrong_app`, `delta_download_failed`, `delta_hash_mismatch`,
`delta_bad_header`, `delta_unsupported_format`, `delta_no_space`, `delta_base_mismatch`, `delta_bad_ops`,
`delta_decode_failed`, `delta_output_mismatch`, `delta_gzip_mismatch`, `delta_gzip_unsupported`,
`delta_io_failed` (any other file error; `at` carries `errno`), `delta_stopped`, `delta_signature_invalid`,
`delta_swap_failed`. None is shown to the player; they appear in the log line only.

### 5.7 Defaults keys

| Key | Type | Meaning |
|---|---|---|
| `bunniDeltaUpdates` | Bool, default true | `defaults write org.overwatch2mac.launcher.bunni bunniDeltaUpdates -bool false` turns patches off on one Mac. No UI. |
| `bunniDeltaAttempt` | String | `<from>><to>` while an apply is in flight or after it failed. |
| `bunniDeltaGzipBroken` | String | the macOS version string on which the gzip re-wrap did not reproduce. |
| `bunniLastUpdate` | String | the last update's one-line result. |

---

## 6. Code signing, Gatekeeper, quarantine, TCC

- **The patch reproduces signed bytes; the client never signs.** The target's Mach-Os (with their embedded
  signatures), `Info.plist` and `_CodeSignature/CodeResources` come out byte for byte as CI signed them, so
  the staged bundle carries the same signature as the DMG's app. The client has no key and needs none.
- **Verification order**: per-file SHA-256 while building; then `UpdateInstaller.verify(staged, team:,
  identifier:, version:)`. With `kSecCSStrictValidate | kSecCSCheckNestedCode` this re-hashes every sealed
  file (the engine archive included), rejects added or missing files, checks the helpers and
  `Rosetta Check.app`, and requires the certificate leaf of the running app, the bundle id, the offered
  version (so an older signed build cannot be passed off: no downgrade) and a macOS this Mac has.
- **Executable bits are not covered by a code signature.** That is why the manifest carries them and the
  tests compare modes (11.3).
- **Self-made certificate, not notarized.** Nothing is stapled, so there is nothing to carry. The app's
  designated requirement is its identifier plus the certificate leaf, which no update changes; macOS keeps
  Input Monitoring and Microphone permission (TCC) by that requirement and the bundle id
  `org.overwatch2mac.launcher.bunni`, so permissions survive exactly as with a DMG update. An ad-hoc build
  has no certificate: `UpdateInstaller.team` is nil and `installUpdate` already sends the player to the
  release page before any of this runs.
- **"Open Anyway" and quarantine.** Gatekeeper judges a quarantined app at first launch. The full path's
  staged copy has no quarantine attribute (it is `ditto`ed from an image this app downloaded itself). The
  delta path must end in the same state: new files are created by this process (no quarantine), and files
  cloned from the installed app have **all** their extended attributes removed, so a quarantine or Finder
  attribute on a hand-installed copy cannot travel into the new bundle (strict validation also rejects
  Finder info and resource forks). The swap is the same `replaceItemAt` call, so whatever it keeps of the
  old item's metadata is what it keeps today.
- **App Translocation / disk image.** A translocated or `/Volumes` copy shows the Move screen and never
  reaches the updater; `install` also refuses delta there and lets the full path report "folder you can't
  change".
- **App Management (apps changing other apps).** The delta path creates a new bundle beside the app and
  swaps it, which is what the full path does through `ditto`; it never writes inside the installed bundle.
- **Never in place**: besides crash safety, changing pages of a running signed executable gets the process
  killed by the kernel.

Manual check for the first real patch (11.4): after the update the app opens with no Gatekeeper prompt and
Input Monitoring and Microphone are still on.

---

## 7. Generator (CI and local)

Two new files, both among the release files a merge may not change (8.2):

- `scripts/fork_delta.py`: Python 3.9+ standard library only. Walks bundles, decides per file, writes and
  verifies patches, talks to GitHub (`gh`) and `hdiutil`.
- `scripts/fork_delta.c`: one C file, system libraries only (`-lz -lcompression`, CommonCrypto not
  needed). The byte kernels.

Neither imports or runs anything else from the repository.

### 7.1 `scripts/fork_delta.c`

Built on demand by the Python file: `clang -O2 -o <tmp>/fork-delta-tool scripts/fork_delta.c -lz
-lcompression`. Exit status 0 on success, non-zero with one line on stderr otherwise.

```
fork-delta-tool diff OLD OLDOFF OLDLEN NEW NEWOFF NEWLEN OUT
    Ops (section 4.4, without END) that turn OLD[OLDOFF, +OLDLEN) into NEW[NEWOFF, +NEWLEN), written to OUT.
    baseOffset in every op is absolute in OLD (OLDOFF + position). Lengths up to 2^31 - 16.
fork-delta-tool gunzip IN OUT
    IN must be one gzip member reaching exactly to EOF. Parses the RFC 1952 header by hand (FEXTRA, FNAME,
    FCOMMENT, FHCRC), inflates the body raw (window bits -15), checks the CRC-32 and length against the
    trailer, writes the content to OUT and prints one line:  <header hex> <trailer hex> <raw size>
fork-delta-tool gzip IN OUT HEADERHEX TRAILERHEX LEVEL MEMLEVEL STRATEGY [LIMIT]
    OUT = header + deflateInit2(LEVEL, Z_DEFLATED, -15, MEMLEVEL, STRATEGY) of IN + trailer.
    With LIMIT: feed only the first LIMIT bytes with Z_NO_FLUSH, write header + whatever deflate has
    emitted, no Z_FINISH, no trailer (a true prefix of the full output; used to find the level fast).
fork-delta-tool xz IN OUT          compression_stream, COMPRESSION_LZMA, encode
fork-delta-tool unxz IN OUT        compression_stream, COMPRESSION_LZMA, decode
```

`diff` is the bsdiff 4.3 algorithm (Colin Percival, BSD 2-Clause; keep its copyright notice in the file's
header comment) with three changes: 32-bit indices, the output is ops instead of three streams, and an
all-zero `ADD` becomes a `COPY`. Appendix A gives the loop exactly; it was compiled and run for this spec
and its output re-applied bit-exact. Port `qsufsort`, `split` and `search` from bsdiff 4.3 unchanged apart
from the integer type. When `OLDLEN` is 0 the output is one `INSERT`.

### 7.2 `scripts/fork_delta.py`

```
fork_delta.py make    --old OLD.app --new NEW.app --output FILE [--no-gzip-wrap]
fork_delta.py apply   --base OLD.app --patch FILE --output OUT.app
fork_delta.py show    FILE                                   # prints the header JSON
fork_delta.py release --image NEW.dmg --version VER --repo OWNER/NAME --output DIR
                      [--bases 3] [--max-ratio 0.30] [--no-gzip-wrap]
```

Shared functions (also what the tests import): `number(version)`, `newer(a, b)`, `tree(app)`,
`same_tree(a, b)`, `make_patch(old, new, ...)`, `apply_patch(base, patch, out)`.

#### `tree(app)`

`os.walk` without following links, sorted. Returns the entry list of 4.3 without `source`. Fails (no
patch) when: a path is not printable ASCII; two paths are equal ignoring case; something is neither a
directory, a regular file nor a symlink; a file's mode is not exactly 0644 or 0755 after `& 0o777`
(executable = any of `0o111` set, and then it must be 0755); a link's target breaks the rule of 4.3.

#### `make_patch(old, new)`

For each file of the target, in path order:

1. Same path in the base with the same SHA-256: `keep`.
2. Else another base file with the same SHA-256 (first by path): `keep` with `base.path`.
3. Else same path in the base (changed):
   a. **gzip re-wrap**, unless `--no-gzip-wrap`: both files start `1f 8b 08` and the target is at least
      1 MiB. `gunzip` both with the tool. Find the parameters of the **target**: for `level` in
      `3, 6, 9, 1, 2, 4, 5, 7, 8` (with `memLevel 8`, `strategy 0`), `gzip ... LIMIT=4194304` and accept
      the first whose output is at least 64 KiB and a prefix of the target file (when the raw size is
      under 4 MiB, compress it whole and compare whole). Then compress whole once and require the
      SHA-256 of the result to equal the target's. If no level reproduces it, go to (b). Otherwise make
      **raw ops** from the two inflated files with `raw_ops` below; entry is `patch` with `gzip`.
   b. Both sides at most 64 MiB: `diff` over the whole files; `patch`.
   c. Otherwise: `new` (one `INSERT`).
4. Else: `new`.

A `diff` run that takes longer than 120 s is abandoned and the file becomes `new`.

`raw_ops(old_raw, new_raw)`, tar-aware:

- Try `tarfile.open(path, 'r:')` on both and `getmembers()`. A member's **span** is
  `[m.offset, next.offset)`; the last one ends at `offset_data + size` rounded up to 512; the **tail** is
  everything after. If either file is not a tar, or spans are not contiguous and increasing: when both
  raw files are at most 64 MiB do one `diff` over them, else one `INSERT` (the patch will then be too
  large and is dropped by the size rule).
- For each target member in archive order, with the base member of the same name (first occurrence):
  identical span bytes -> `COPY(base span)`; a base member exists and both spans are at most 64 MiB ->
  `diff` on the two spans (header blocks included, so a changed mtime costs a few bytes); otherwise
  `INSERT`. Then the tail the same way against the base's tail.
- Merge adjacent `COPY`s that are also adjacent in the base (unchanged neighbours become one op).

Raw ops for one (base engine SHA-256, target engine SHA-256) pair are computed once per run and reused for
every base that has the same engine.

Then: header JSON (`json.dumps(..., separators=(',', ':'), ensure_ascii=True)`), payload
`u32le + header + ops`, `xz` with the tool, file = magic + xz.

#### `apply_patch(base, patch, out)` (the verifier)

A second, independent implementation of section 5.1 in Python: `unxz` and `gunzip`/`gzip` through the
tool (so the same system libraries the app will use), ops in Python (`COPY` is a slice of an `mmap`;
`ADD` is `bytes((a + b) & 255 for a, b in zip(base, d))`, about 10 MB/s, and only changed regions are
`ADD`). It enforces every rule the client enforces.

#### `release`

```
 1. Build the tool.
 2. Mount NEW.dmg (hdiutil attach -nobrowse -readonly -noautoopen -mountrandom <tmp>). The target is the one
    *.app inside; its CFBundleShortVersionString must be VER. leaf = SHA-1 of its leaf certificate
    (codesign -d --extract-certificates=<prefix>, file <prefix>0). requirement =
    '=identifier "<id>" and certificate leaf = H"<leaf>"'.
 3. gh api "repos/<repo>/releases?per_page=30". Candidates: not draft, not prerelease, tag v<x> with
    newer(number(VER), number(x)), exactly one asset named *-<x>.dmg. Sort newest first by number(x).
 4. Walk the candidates, at most 6, until --bases usable bases are found. For each: gh release download the
    DMG; its SHA-256 must equal the asset's digest (or its .sha256 asset); mount; the one *.app must have
    the same CFBundleIdentifier, Info.plist key BunniDeltaFormat >= 1 (8.3), and pass
    codesign --verify --deep --strict -R<requirement>. Otherwise skip it with a log line.
 5. For each usable base (up to 3 at once, concurrent.futures threads): make_patch; apply_patch into a
    temporary folder; same_tree(result, target) must report nothing; codesign --verify --deep --strict
    -R<requirement> on the result must pass; size <= max-ratio x size of NEW.dmg. Any failure drops this
    patch only.
 6. Detach every image. Move the surviving patches into DIR as Recall-<VER>.from-<x>.delta1 (written first
    to DIR.tmp; DIR appears only complete). Print one line per base (size, seconds, or why not) and append
    the same to $GITHUB_STEP_SUMMARY when set.
 7. Exit 0 when the run was orderly, with or without patches.
```

`number` and `newer` are `UpdateCheck.number` and `UpdateCheck.isNewer` in Python:
`1.6.7-bunni` -> `1.6.7.0`, `1.6.7-bunni.3` -> `1.6.7.3` (suffixes `discord`, `bnuy`, `bunni`), then 1-4
dotted non-negative integers compared with missing fields as 0; anything else is never newer.

`same_tree(a, b)`: same relative paths; same kind for each; equal link text; equal bytes (SHA-256) and
equal executable bit for files. Returns the list of differences.

---

## 8. CI

### 8.1 The workflow change (`.github/workflows/fork-release.yml`, publish job only)

No existing line's meaning changes. Three hunks:

**(a)** In "Refuse a merge that changes the release itself", add the two files to the path list:

```
... scripts/fork_check.sh scripts/fork_release.py scripts/fork_certificate.sh scripts/fork_delta.py scripts/fork_delta.c)
```

**(b)** One new step between "Sign and package" and "Publish". This is the whole feature in CI:

```yaml
      - name: Make update patches
        # Small downloads for people a few versions behind (docs/bunni-delta-updates-spec.md). Never holds up a release.
        continue-on-error: true
        timeout-minutes: 10
        env:
          GH_TOKEN: ${{ github.token }}
        run: python3 scripts/fork_delta.py release --image "$RUNNER_TEMP/out/Recall-$VERSION.dmg" --version "$VERSION" --repo "$GITHUB_REPOSITORY" --output "$RUNNER_TEMP/out/delta"
```

**(c)** One new step after "Publish":

```yaml
      - name: Attach update patches
        if: env.PUBLISH == 'true'
        continue-on-error: true
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          shopt -s nullglob
          files=("$RUNNER_TEMP"/out/delta/*.delta1)
          [ ${#files[@]} -eq 0 ] || gh release upload "v$VERSION" "${files[@]}" --clobber --repo "$GITHUB_REPOSITORY"
```

Why two steps and not an extra argument on `gh release create`: a problem with patches (none made, a
failed upload) can then never fail or alter the release itself, and no existing line is edited. The cost
is a few seconds in which the release exists without its patches; the client asks for the patch again at
install time (5.2.1), so that window does not matter.

If the other thread's edit lands first, these hunks do not overlap it: they sit only in the publish job,
around "Publish". Land the workflow commit last, on top of theirs.

A dry run (`publish: false`) runs step (b) and prints the sizes; nothing is uploaded.

### 8.2 Trust boundary

The publish job holds the certificate (in one step) and the write token. Step (b) runs after the keychain
is deleted, but it could still tamper with the DMG about to be published, so it must run only code a merge
cannot change:

- The job's working tree is `bnuy` as checked out at job start, i.e. before this run's merge.
- `scripts/fork_delta.py` and `scripts/fork_delta.c` join the refuse list (hunk a), and the merge-fixing
  Claude already cannot edit `scripts/fork_*`. So their content is always what neya pushed.
- They import nothing from the repository and compile nothing but `fork_delta.c`. In particular the
  generator does **not** compile or run the app's Swift applier (that file can change in a merge); its
  verifier is its own Python implementation. The two implementations are cross-checked where untrusted
  code may run: in `scripts/fork_check.sh` (build job) and on the Mac (section 11).
- Base DMGs are inputs, not code: each is checked against its GitHub digest and must pass `codesign
  --verify` under the new app's own certificate requirement before it is read. Nothing from them is
  executed. No Actions cache is used (a cache could be filled by the unprivileged job).
- `fork_delta.py` never writes outside its own temporary folder and `--output`.

### 8.3 Capability flag (`scripts/fork_release.py`)

Add `BunniDeltaFormat=1` to the `info.update(...)` call that already sets the bundle id and version. The
generator makes patches only **from** bases whose `Info.plist` has `BunniDeltaFormat >= 1`, so no CI time
goes into patches no installed client could apply (every release before the first patch-capable one), and
a later format can be introduced per base version.

### 8.4 Other fork-owned edits

- `scripts/fork_check.sh`: three lines (11.1).
- `.github/fork-release-claude.md`: extend the "Keep what makes this the fork's build" rule with: "the
  `BunniUpdate.install` call in `AppModel.installUpdate` and `BunniUpdateSource(update:item)` in the update
  sheet (delta updates)".

### 8.5 Time and caching

Measured on a 4-core Linux box (the runner is a 3-core Apple Silicon Mac, similar or faster):
bsdiff of the 21 MB main binary 7.5 s, all other changed files together under 3 s, LZMA of 12 MB of ops
2.5 s, Python verify 0.4 s; for an engine change, inflate 3.3 s per archive, re-deflate at level 3 9.2 s,
tar-aware ops 8.6 s.

| Case | Added time (estimate) |
|---|---|
| No patch-capable base yet | 10-20 s (list, download and inspect) |
| 3 bases, same engine | 45-60 s (three 250 MB downloads in parallel, three diffs in parallel) |
| 3 bases, engine changed in one or two of them | 1.5-2.5 min |
| Hard limit | 10 min (`timeout-minutes`), then the release goes out without patches |

Nothing is cached between runs and nothing needs to be: the only inputs from earlier releases are their
DMGs, which GitHub serves to its own runners in a few seconds, already carry a digest to check, and need
no cache key, eviction or trust story. Within a run, work is shared by content hash (an engine pair is
diffed once however many bases share it; identical engines are skipped outright). The cost is one step in
the publish job and none in the build job, apart from under a minute of tests in `fork_check.sh`, which
the other thread's change skips together with the rest of that script on forced releases.

---

## 9. `runtime.tar.gz`

### 9.1 What was found (on the real 1.6.7 engine, `phase2-20261122.1`)

- 240 118 761 bytes; one gzip member; header `1f 8b 08 08 <mtime> 00 ff "phase2-20261122.1.tar\0"` (32
  bytes); inside, a 697 630 720-byte pax tar with 5 596 members.
- Recall builds it with Python `tarfile.open(..., 'w:gz', compresslevel=3)`
  (`scripts/assemble_portable_runtime.py`, `scripts/derive_runtime.py`).
- **Inflating it and deflating it again with zlib (level 3, memLevel 8, default strategy, raw) gives the
  identical 240 118 761 bytes**, also when fed in random-sized chunks. Checked with stock zlib 1.3.
- By member date, a new engine version changes very little of it: 236 MB (wine-mono) dates from 2025-12-23
  and 404 MB (Wine) from 2026-09-14; what changed per release was `win32u.so` + `runtime.json` (2.7 MB raw)
  for 1.6.7, five files (1.5 MB) for 1.6.5/1.6.6, `winemetal.so` + `d3d11.dll` + `wine.inf` (28.5 MB) for
  1.6.4, four DXMT DLLs (3.2 MB) for 1.6.3.
- A synthetic engine change (a 21 MB member replaced by its next build, a 300 KB member added, `runtime.json`
  edited) came to 1.28 MB of patch with the tar-aware ops, applied back bit-exact.

So a Recall upgrade should cost about 0.1-4 MB for the engine instead of 240 MB.

### 9.2 Handling

- **Unchanged engine** (Bunni-only releases): the file is a `keep`: cloned (no copy, no extra disk on
  APFS), hashed once.
- **Changed engine**: section 4.5/5.1/7.2: inflate the base to scratch, apply raw ops, deflate with the
  recorded parameters, compare SHA-256 with the manifest (which is also the hash sealed in
  `CodeResources` and the `runtimeSHA256` the worker checks before unpacking).
- **CI gate**: a `gzip` entry is only written when the tool, linking the **system** zlib of the runner,
  reproduces the target archive exactly. If Recall ever changes how it compresses (another level is
  found automatically; another compressor is not), the engine becomes one big `INSERT`, the patch exceeds
  30 % and is not published: full path, nothing breaks.
- **Client gate**: if this Mac's zlib gives different bytes, the hash check fails, the full path runs, and
  the macOS version is remembered so later engine patches are skipped until macOS changes.
- **Memory**: no tool ever holds the archive in memory. CI maps the two 698 MB tars and runs bsdiff only
  on changed members (at most 64 MiB a side: about 600 MB peak for one run, 9 bytes per input byte). The
  client maps the inflated base and streams everything else: under 50 MB resident. For contrast, classic
  bsdiff on the 240 MB file would need about 4 GB and bspatch about 480 MB, and neither could see through
  the gzip.
- **Disk**: 698 MB of scratch for the inflated base, deleted right after. If that does not fit, the full
  path (about 500 MB) runs instead.

### 9.3 Still to confirm on a Mac (do this first: Appendix C, probe 1)

The archive was almost certainly produced with Apple's system zlib (Python on macOS links it), and stock
zlib reproduces it, so Apple's zlib should too. That is inference; one command on the Mac settles it. If
the probe fails, ship everything else and pass `--no-gzip-wrap`: Bunni-only releases still get 1-2 MB
patches and Recall upgrades use the DMG, as today.

---

## 10. Versions behind, and when not to patch

- **Direct patches only**, from each of the **3** newest earlier releases that can apply patches
  (`--bases`). At two or three Bunni releases a week this covers about a week or two of not opening the
  app.
- Further behind, a missing patch, or a patch over the size limit: the full DMG, as today. No chains.
- CI publishes a patch only when it is at most **30 %** of the DMG (`--max-ratio`); the client accepts at
  most 50 % and 512 MiB whatever CI did. In practice a patch is either a few MB or, when something could
  not be diffed (an engine CI cannot reproduce, a file over 64 MiB that changed), nearly the whole app,
  so the exact threshold matters little.
- A base signed with another certificate, with another bundle id, or without `BunniDeltaFormat` gets no
  patch.

---

## 11. Tests

### 11.1 Unit tests: `tests/BunniDeltaTests.swift`

A `@main` program in the style of `UpdateServiceTests.swift`. Built from six sources only (fast):

```sh
swiftc -O -target arm64-apple-macos26.5 -parse-as-library app/Sources/Localization.swift app/Sources/Brand.swift \
  app/Sources/SetupService.swift app/Sources/UpdateService.swift app/Sources/Bunni/BunniDelta.swift \
  app/Sources/Bunni/BunniUpdate.swift tests/BunniDeltaTests.swift -o <scratch>/delta
```

Add to `scripts/fork_check.sh` (after the `UpdateServiceTests` lines):

```sh
swiftc "${flags[@]}" app/Sources/Localization.swift app/Sources/Brand.swift app/Sources/SetupService.swift app/Sources/UpdateService.swift app/Sources/Bunni/BunniDelta.swift app/Sources/Bunni/BunniUpdate.swift tests/BunniDeltaTests.swift -o "$scratch/delta"
"$scratch/delta"
BUNNI_DELTA_HARNESS="$scratch/delta" python3 tests/test_fork_delta.py
```

The test file has its own small patch **writer** (header JSON + ops, compressed with `OutputFilter(.compress,
using: .lzma)`), so it needs no tool. With no arguments it checks:

1. **Golden vector**: a fixed base tree (three small files built in code) and a fixed patch given as hex
   in the source produce a fixed target (hashes in the source). This pins the format against accidental
   change in either implementation.
2. **Ops**: `COPY`, `ADD` (wrapping at 255), `INSERT`, zero-length file, 3 MiB file crossing chunk limits.
3. **Rejected ops** (each must throw the stated code and leave no `staged`): `COPY`/`ADD` past the base,
   output longer than `size`, output shorter at `END`, unknown op byte, stream ends early, bytes after the
   last `END`, `opsSize` wrong, `ADD` in a `new` entry, LZMA stream cut.
4. **Rejected headers**: bad magic, `format` 2, entries out of order, duplicate path, case-only duplicate,
   `..`, absolute path, path not under `Contents`, parent missing, link climbing out, non-ASCII path,
   header over 4 MiB, more than 20 000 entries, missing `Info.plist` entry.
5. **keep**: cloned or copied file equals the base; a base file changed after `checkBase` is caught by the
   post-clone hash; extended attributes on the base file (set one with `setxattr`) are gone from the
   staged file; executable bit set as the manifest says.
6. **gzip re-wrap**: build two raw buffers (a few MiB, partly shared), deflate each with zlib at level 3
   under a Python-style header, write ops between the raws, build, and compare the staged `.gz` with the
   expected one; then the same with a wrong `level` in the entry, which must throw `delta_gzip_mismatch`.
7. **`offer(in:from:to:fullSize:)`**: the right asset among DMG, `.sha256` and other `.delta1` assets; nil
   for no digest, `http`, two matches, size 0, over half the DMG, wrong tag, draft; suffix match with a
   renamed prefix; `1.6.7-bunni` does not match `1.6.7-bunni.3`'s patch.
8. **`install` decisions** with `Seams` (a scratch "app" folder, `verify` and `full` replaced by
   recorders, `findOffer` returning a local `file:` URL, a private `UserDefaults` suite): delta success
   swaps the folder and never calls `full`; each failure class calls `full` exactly once and leaves the
   scratch app byte-identical and no `.`-prefixed leftovers beside it; a second try after a failed apply
   skips the patch (`delta_previous_attempt`); `bunniDeltaUpdates` false goes straight to `full`; a stop
   during the build rethrows without calling `full` and clears the attempt key.
9. **`BunniDownload`** against `file:` URLs and a local `URLProtocol` stub: resume from a `.part` with
   `206`, restart on `200`, wrong hash deletes the part, finished file short-circuits.

With arguments it is the harness the other tests drive:

```
delta apply  BASE.app PATCH OUT.app          # BunniDelta.open + checkBase + build, no signature check
delta update APP PATCH DMG VERSION [stop-after-entries]
             # BunniUpdate.install over APP with the offer and the DMG as file: URLs, real verify and full
```

`update` refuses an `APP` under `/Applications`, as `UpdateServiceTests` does.

### 11.2 Generator tests: `tests/test_fork_delta.py`

`unittest`; skipped unless on macOS with `clang`.

- `number`/`newer` agree with the table in `UpdateServiceTests.swift`.
- `tree` refuses odd modes, case clashes, non-ASCII, sockets.
- Synthetic base and target bundles in a temp folder (changed text file, changed 2 MB pseudo-binary with
  shifted content, new file, removed file, moved file, new symlink, changed executable bit, and a
  `Contents/Resources/runtime.tar.gz` pair made with `tarfile`, `compresslevel=3`, differing in one
  member, one added member and one removed): `make_patch`, then `apply_patch`, then `same_tree` is empty.
  Assert the moved file is a `keep`, the archive entry has `gzip` with `level` 3, and the patch is far
  smaller than the target.
- The same patch through the **Swift** applier: run `$BUNNI_DELTA_HARNESS apply ...` and `same_tree`
  again. This is the cross-check between the two implementations; it fails if the variable is unset
  inside `fork_check.sh`.
- `--no-gzip-wrap`, the 64 MiB rule (lowered through a module constant for the test) and the size ratio.
- **Hooks**, in the style of `tests/test_discord_hooks.py`: `AppModel.swift`, inside `func
  installUpdate()`, has exactly one line containing `try await BunniUpdate.install(item,over:`; and no
  line containing `UpdateInstaller.install(` remains there. `UtilitySheets.swift`, inside `struct
  UpdateSheet`, has exactly one line containing `BunniUpdateSource(update:item)`.

Test data is generated in code: the source audit allows no binary fixtures and no path component named
`runtime` or ending `.gz` in the repository.

### 11.3 End to end on the Mac: `scripts/fork_delta_e2e.sh`

Run from `~/bunni-build`. Everything it writes is under the repository's ignored `runtime/delta-e2e/`
and the system temp folder; it never touches `/Applications`. It needs the engine archive where
`fork_release.py` leaves it (`runtime/runtime.tar.gz`) and takes about 10 minutes (two app builds).

```
fork_delta_e2e.sh [FROM_REF=HEAD~1] [TO_REF=HEAD]
 1. Throwaway signing identity "BunniDeltaE2E" in a temporary keychain (the openssl recipe of
    scripts/fork_certificate.sh, never uploaded), removed on exit.
 2. Two git worktrees (FROM_REF, TO_REF) sharing this checkout's runtime/ folder; in each:
    python3 scripts/fork_release.py --tag v<Bunni.base> --version 9.9.1-bunni (and 9.9.2-bunni)
        --runtime-archive runtime/runtime.tar.gz --output runtime/delta-e2e/{a,b}
 3. Engine change for B, before signing: rewrite B's Contents/Resources/runtime.tar.gz with tarfile
    (compresslevel=3): one small member edited, some bytes of one binary member changed, one member added.
    (B is never launched; only its bytes matter.)
 4. Sign A and B with exactly the workflow's commands (each helper, then the app with app.entitlements);
    codesign --verify --deep --strict. Package B as the workflow does (ditto, hdiutil UDZO HFS+).
 5. python3 scripts/fork_delta.py make --old A.app --new <B.app inside the mounted DMG> --output p.delta1
    Print its size; assert `show` lists a gzip entry.
 6. fork_delta.py apply -> same_tree against the DMG's app.                 (Python applier == full)
 7. harness apply -> same_tree, and codesign --verify --deep --strict.      (Swift applier == full)
 8. Copy A to a scratch folder; harness update -> same_tree(scratch app, DMG's app); no dot-files beside
    it; the cache room is gone.                                             (whole updater == full)
 9. From a fresh copy of A each time, the same end state (== DMG's app) must be reached through the full
    path when: the patch has one byte flipped (digest recomputed so the download passes); the patch is
    truncated; a resource of the installed copy has a byte appended; the main binary of the installed copy
    is replaced; there is no patch.
10. Fresh copy of A, harness update with stop-after-entries=40: exits with a cancel, the scratch app is
    still byte-identical to A, nothing is left beside it.
11. Fresh copy of A, kill -9 the harness during the build (it prints "BUILDING" on entry): the scratch app
    is identical to A; run again: it goes the full path (attempt key), ends == DMG's app, leftovers gone.
12. Print PASS with the patch size and the time of step 8.
```

"patched == full" is steps 6-8: three independent routes to the same bytes, modes and link targets as the
published image, then the signature.

### 11.4 Manual, once, with the first real patch

On the Mac with release A installed in `/Applications`, after release B is published: Update Now. Expect
the sheet to show a size of a few MB, the update to finish in seconds, the app to reopen as B with no
Gatekeeper prompt, Input Monitoring and Microphone still granted in System Settings, and
`defaults read org.overwatch2mac.launcher.bunni bunniLastUpdate` to start with `delta ... ok`. Then
`codesign --verify --deep --strict "/Applications/Recall (Bunni).app"`.

---

## 12. What the player sees

- **Update sheet, "Update available"**: unchanged, plus one short line under Bunni's existing "From
  Bunni's GitHub, signed with Bunni's certificate": `Download size: 1.7 MB` (the patch) or `Download size:
  251 MB` (no usable patch). `BunniUpdateSource` gets `var update: AvailableUpdate? = nil`, runs
  `.task(id: update?.version) { await BunniDeltaOffer.shared.look(update) }`, and shows the line once
  `sizes[version]` is known; `look` stores the patch size when `fetchOffer` finds one and delta is allowed
  for this Mac (5.2.2 step 1, and no pending `bunniDeltaAttempt`/`bunniDeltaGzipBroken` rules out the
  patch), else `update.size`, and gives up after 5 s with `update.size`. Format with
  `ByteCountFormatter.string(fromByteCount:countStyle: .file)`.
- **New string** (one): `L("Download size: {0}", ...)`. Add to both fork tables under `Localizable`:
  `app/Resources/Discord/Localizations/ko.json`: `"Download size: {0}": "다운로드 크기: {0}"`;
  `app/Resources/Discord/Localizations/zh-Hans.json`: `"Download size: {0}": "下载大小：{0}"`.
- **While it runs**: the existing "Downloading the update / N % / Cancel" screen. The bar covers download
  (to 25 %), build (to 92 %) and checks. A patch usually finishes before the wording matters. If the patch
  fails, the bar starts again from 0 for the full download; no error is shown unless the full path fails
  too, and then it is today's message.
- **Installing / reopening**: unchanged.
- **Settings > General > Updates row**: unchanged text and buttons ("Version X is available", "Update...",
  "Check Now", the automatic switch). "Update..." opens the same sheet, where the size is. No new switch;
  patches are an implementation detail with a hidden default (5.7).
- **Footer** ("Update to X", "Updating...") and **What's New**: unchanged.
- **Release page**: the DMG and its `.sha256` as before, plus up to three `.delta1` files. Release notes
  are not touched (still one plain line).

---

## 13. Security

- **Transport and pinning**: everything comes from GitHub over HTTPS. The patch asset's SHA-256 is taken
  from GitHub's API (`digest`) and checked after download; a patch without a digest is not used. Inside,
  the header pins size and SHA-256 of every base file read and every file written.
- **What verifies the manifest itself**: nothing signs it separately, on purpose. The manifest only
  proposes bytes; the result is accepted solely if the staged bundle passes the same strict signature
  requirement as a DMG update: signed by the certificate that signed the running app, same identifier,
  the exact offered (newer) version. The private key exists only as the fork's Actions secret. So someone
  who could replace release assets or the API response can make a patch fail (and the app fall back to
  the DMG, which they could equally replace and which is equally rejected), but cannot get code accepted,
  and cannot roll a Mac back to an older signed build. A second signature on the manifest would add a key
  to manage and no protection the code signature does not already give.
- **The applier as attack surface**: it parses untrusted input before the signature check, so it is
  strict and bounded: fixed limits (4.6), paths validated and confined to a fresh folder, no symlink
  followed, `O_EXCL|O_NOFOLLOW` creation, every length checked against the declared sizes before
  allocation or write, a time budget, memory-safe Swift, decompression capped by `opsSize`.
- **CI**: section 8.2. The step that makes patches runs only neya's own files, and its inputs are
  authenticated before use.
- **Privacy**: one more anonymous GET to `api.github.com` per update, the same kind as the update check.

---

## 14. Measurements (this research, real release files)

`1.6.7-bunni.2 -> 1.6.7-bunni.3` (DMGs 250 186 170 and 251 064 227 bytes; `runtime.tar.gz` identical):

| File | Target size | Ops, raw | LZMA alone |
|---|---|---|---|
| `Contents/MacOS/Recall` | 21 095 472 (was 20 174 080) | 10 683 910 | 979 608 |
| `Contents/Resources/AppIcon.png` (new) | 673 457 | 673 467 | 673 428 |
| `ko.lproj/Localizable.strings` | 214 265 | 60 533 | 6 692 |
| `zh-Hans.lproj/Localizable.strings` | 186 719 | 58 431 | 6 388 |
| 6 helpers (re-signed only) | 842 688 | 842 796 | 3 424 |
| `Info.plist`, `CodeResources` | 91 287 | 91 083 | 520 |
| **Whole patch, one LZMA stream** | | 12 410 220 | **1 666 236** |

The same ops under bzip2: 1 991 827 (the classic bsdiff figure). Under xz -9e: 1 626 924 (not worth the
dependency on a second encoder).

Generation 10.3 s single-threaded for all files; applying in Python 0.4 s.

Engine figures are in 9.1.

---

## 15. Rollout and compatibility

1. **Release A** = the first build with this client and `BunniDeltaFormat`. CI's new step finds no base
   with the flag and makes nothing. Everyone reaches A by the DMG, as always. A cannot arrive as a patch.
2. **Release B** = the next one. CI makes `Recall-<B>.from-<A>.delta1`; Macs on A update with it. This is
   the first live use; do the manual check (11.4).
3. From then on up to three patches per release.

- **Older Bunni clients** never see `.delta1` (their asset filter is `-<version>.dmg`).
- **Recall's own app** never reads the fork's releases.
- **Recall merges**: two one-line hooks, each pinned by a test and named in the merge instructions; all
  logic lives in new `Bunni/` files and `fork_*` scripts.
- **Turning it off**: per release, delete its `.delta1` assets (effective at once); per Mac, the hidden
  default; for good, revert the one line in `AppModel.swift`. For engine patches only, add
  `--no-gzip-wrap` to the step.
- **Certificate rotation** (if it ever happens): bases signed with the old certificate fail the
  generator's requirement check and get no patch; those Macs reinstall by hand, as the full path already
  requires.

---

## 16. Implementation checklist (in order)

Work in `~/bunni-build` on the Mac (macOS-only code: none of this compiles on Linux). Commit as neya with
no AI trailers (the commit-msg hook strips them anyway). Do not push while a "Release Bunni" run is in
progress (`gh run list --workflow fork-release.yml`). Nothing outside the repository is touched; build
output goes under the ignored `runtime/` folder.

1. **Probes** (Appendix C). Record the three answers in the commit message of step 2. If probe 1 fails,
   continue and use `--no-gzip-wrap` in step 9.
2. `app/Sources/Bunni/BunniDelta.swift` (5.1) with `tests/BunniDeltaTests.swift` parts 1-6. Build with the
   six-file command; iterate until green.
3. `scripts/fork_delta.c` (7.1, Appendix A). Check `diff` + a throwaway Python apply on two real files.
4. `scripts/fork_delta.py` `make`, `apply`, `show` (7.2) with `tests/test_fork_delta.py` (11.2) including
   the cross-check through the Swift harness.
5. `app/Sources/Bunni/BunniUpdate.swift` (5.2) with test parts 7-9.
6. Hooks: the two lines (5.3); `BunniUpdateSource(update:)` and the size line in `Bunni/BunniLook.swift`;
   the string in both fork translation tables (12); hook assertions in `tests/test_fork_delta.py`.
7. `scripts/fork_check.sh` lines (11.1); `.github/fork-release-claude.md` sentence (8.4);
   `scripts/fork_release.py` `BunniDeltaFormat=1` (8.3). Run `bash scripts/fork_check.sh` and
   `python3 scripts/audit_public_source.py`.
8. `scripts/fork_delta_e2e.sh` (11.3). Run it; keep its PASS output.
9. `fork_delta.py release` (7.2), tried locally against the real repository with a locally built and
   signed DMG is not possible (other certificate), so test it with `--repo` pointing at the real fork and
   `--image` set to a downloaded published DMG of the newest release: it must list the bases, skip them
   for the missing flag, and exit 0. Then the workflow hunks (8.1) as the **last** commit, rebased on
   whatever the CI-trimming thread has landed.
10. Dry run of the workflow (`publish: false`, `force: true`): the new step is green and prints "no
    patch-capable base".
11. Release A. Then, with the next release B, the dry run prints a patch size; publish; manual check (11.4).

---

## 17. Open questions for the owner

1. **Engine patches from day one?** The gzip re-wrap is what makes Recall upgrades small (every Recall
   release changes the engine). It is gated twice and falls back safely, and the spec enables it at once,
   provided probe 1 passes on the Mac. Say so if you would rather ship Bunni-only patches first and turn
   it on a release later (`--no-gzip-wrap`).
2. **Workflow shape.** The CI part is one generation step, a three-line attach step, and two file names
   added to the refuse list. If it must be literally one step, the alternative is to attach inside the
   generation step after moving it below "Publish" (a 1-2 minute window without patches) and to pin the two
   scripts by SHA-256 inside the step instead of the refuse list. Recommended: as specified.
3. **Three bases and a 30 % cap** are the defaults. More bases cost about 15-40 s of CI each.
4. **Extra files on the release page.** Up to three `.delta1` assets appear beside the DMG. Fine, or should
   the notes' first line say "download the .dmg"? (This spec changes no notes.)
5. **Resumable full download** (not included): `BunniDownload` could also fetch the DMG and hand
   `UpdateInstaller.install` a `file:` URL, so a dropped 251 MB download continues instead of restarting.
   Small, but it puts fork code in front of the safety net; proposed for after patches have run for a few
   releases.

---

## Appendix A. The diff kernel (`fork-delta-tool diff`)

`old`, `new` are the two byte ranges; `n = oldsize`, all indices `int32_t`. `I` is the suffix array of
`old` from bsdiff 4.3's `qsufsort(I, V, old, n)` (`I` and `V` have `n + 1` elements; free `V` after).
`search(I, old, n, p, plen, 0, n, &pos)` returns the length of the longest match of `p` in `old` and its
position (bsdiff 4.3, recursive or as a loop: halve `[st, en]` by `memcmp(old + I[x], p, min(n - I[x],
plen)) < 0`, then take the better of `matchlen` at `I[st]` and `I[en]`).

```c
scan = 0; len = 0; lastscan = 0; lastpos = 0; lastoffset = 0; pos = 0;
while (scan < newsize) {
    oldscore = 0;
    for (scsc = scan += len; scan < newsize; scan++) {
        len = search(I, old, oldsize, new + scan, newsize - scan, 0, oldsize, &pos);
        for (; scsc < scan + len; scsc++)
            if (scsc + lastoffset >= 0 && scsc + lastoffset < oldsize && old[scsc + lastoffset] == new[scsc])
                oldscore++;
        if ((len == oldscore && len != 0) || len > oldscore + 8) break;
        if (scan + lastoffset >= 0 && scan + lastoffset < oldsize && old[scan + lastoffset] == new[scan])
            oldscore--;
    }
    if (len != oldscore || scan == newsize) {
        s = 0; Sf = 0; lenf = 0;                                   /* extend the last match forward */
        for (i = 0; lastscan + i < scan && lastpos + i < oldsize; ) {
            if (old[lastpos + i] == new[lastscan + i]) s++;
            i++;
            if (s * 2 - i > Sf * 2 - lenf) { Sf = s; lenf = i; }
        }
        lenb = 0;                                                  /* extend the new match backward */
        if (scan < newsize) {
            s = 0; Sb = 0;
            for (i = 1; scan >= lastscan + i && pos >= i; i++) {
                if (old[pos - i] == new[scan - i]) s++;
                if (s * 2 - i > Sb * 2 - lenb) { Sb = s; lenb = i; }
            }
        }
        if (lastscan + lenf > scan - lenb) {                       /* overlap: split where it scores best */
            overlap = (lastscan + lenf) - (scan - lenb);
            s = 0; Ss = 0; lens = 0;
            for (i = 0; i < overlap; i++) {
                if (new[lastscan + lenf - overlap + i] == old[lastpos + lenf - overlap + i]) s++;
                if (new[scan - lenb + i] == old[pos - lenb + i]) s--;
                if (s > Ss) { Ss = s; lens = i + 1; }
            }
            lenf += lens - overlap;
            lenb -= lens;
        }
        emit_add(OLDOFF + lastpos, lenf, old + lastpos, new + lastscan);
        emit_insert(new + lastscan + lenf, (scan - lenb) - (lastscan + lenf));
        lastscan = scan - lenb; lastpos = pos - lenb; lastoffset = pos - scan;
    }
}
```

`emit_add(baseOffset, length, o, p)`: nothing when `length` is 0; `COPY(baseOffset, length)` when
`o[0..length) == p[0..length)`; else `ADD(baseOffset, length)` followed by `p[i] - o[i]` (mod 256).
`emit_insert(p, length)`: nothing when `length` is 0, else `INSERT`.

The two `>= 0` tests are not in bsdiff 4.3 and are needed (`lastoffset` can be negative). The forward
extension keeps `lastpos + lenf <= oldsize` and the backward one `pos - lenb >= 0`, so every op is in
bounds; the Python verifier checks it anyway.

Known weakness: inputs with very long runs of equal bytes make `search` slow. The 120 s limit in
`make_patch` turns such a file into `new`.

---

## Appendix B. Why each number

| Number | Reason |
|---|---|
| 3 bases | covers one to two weeks at the current release pace; each costs CI 15-40 s |
| 30 % publish cap, 50 % client cap | patches are a few MB or nearly everything; the caps only stop the second kind |
| 64 MiB per bsdiff side | 9 bytes of memory per input byte: 600 MB, three in parallel fit the runner's 7 GB; the largest file that changes today is 23 MB |
| 4 MiB probe | enough for deflate to emit well over 64 KiB at any level, in well under a second |
| 10-minute build budget | 20-40 times the expected time; stops a hang without stopping a slow disk |
| 7-day `.part` | long enough for "try again tomorrow", short enough not to litter the cache |
| LZMA at Apple's fixed level 6 | same library on both ends; 16 % smaller than bzip2 on the real patch |

---

## Appendix C. Probes to run on the Mac before writing code

1. **Does the system zlib reproduce the engine archive?** With `/usr/bin/python3` (it links the system
   `libz`), on the `runtime.tar.gz` of the current build:

   ```sh
   /usr/bin/python3 - runtime/runtime.tar.gz <<'PY'
   import sys, zlib, hashlib
   raw = open(sys.argv[1], 'rb').read()
   end = raw.index(b'\0', 10) + 1                      # FNAME only, as Recall writes it (flags 0x08)
   tar = zlib.decompressobj(-15).decompress(raw[end:-8])
   c = zlib.compressobj(3, zlib.DEFLATED, -15, 8, 0)
   again = raw[:end] + c.compress(tar) + c.flush() + raw[-8:]
   print(zlib.ZLIB_RUNTIME_VERSION, hashlib.sha256(again).hexdigest() == hashlib.sha256(raw).hexdigest())
   PY
   ```

   Expected: a version and `True`. Then the same through Swift (`import zlib`, `deflateInit2_` as in 5.1)
   in a ten-line script, to confirm the module imports and gives the same answer.
2. **Does `Compression`'s LZMA round-trip through the stream API** (`OutputFilter(.compress, using: .lzma)`
   then `InputFilter(.decompress, using: .lzma)`) for a 20 MB buffer, and does `xz -d` (if installed) or
   Python's `lzma` read what it wrote? (Only the first half matters to the design; the second is
   information.)
3. **Does a cloned bundle pass the strict check?** Clone every file of the installed
   `Recall (Bunni).app` into a scratch folder with `clonefile`, strip extended attributes, then
   `codesign --verify --deep --strict` on the copy. Expected: valid. Also note the output of
   `xattr -lr "/Applications/Recall (Bunni).app" | head` (which attributes the installed app carries).
