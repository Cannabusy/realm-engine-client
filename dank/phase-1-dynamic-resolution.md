# Phase 1 — Dynamic Metadata Resolution

**Status**: In progress
**Goal**: Game updates never require a rebuild. The client resolves IL2CPP
metadata at runtime and feeds the BeeByte name map to the DLL dynamically.

---

## Rationale

The DLL already resolves classes at runtime via `il2cpp_class_for_each` — it
needs no static offsets. The ONLY thing tied to a game version is the BeeByte
name map (`BeebyteName.h`, compiled in). If the map is loaded from a file the
client regenerates on update, the DLL never needs rebuilding.

Every hardcoded constant (XXTEA key, XOR patterns, BASE offset) only matters
for *file-based* decryption. We capture already-decrypted data from the game's
memory, so those constants are bypassed. The only fragile point is the pointer
scan that locates the metadata in memory; auto-derived signatures handle that
if a game update moves it.

---

## Tasks

### 1.1 — BeeByte map: compiled → file-loaded
- [ ] DLL reads `beebyte-map.json` from `%LOCALAPPDATA%/Realmengine/il2cpp-meta/`
      at init (new `BeebyteDynamic.h`)
- [ ] Falls back to compiled `BeebyteName.h` when the file is absent
- [ ] `GameClasses::Resolve` uses whichever map is active — no call-site change
- [ ] `meta-pipeline.py` already emits the map; add a JSON emitter matching the
      `[{"obfuscated","readable"}]` shape

### 1.2 — Version detection
- [ ] SHA-256 (first 16 hex) of `GameAssembly.dll` is the version key
- [ ] Cache `beebyte-map.json` + `version.json` keyed by that hash
- [ ] Re-extract only when the hash changes

### 1.3 — Runtime capture (client-side)
- [ ] Port `dump-and-generate.py`'s `ReadProcessMemory` flow to the backend
      (koffi in Electron now; native `windows` crate in Tauri later)
- [ ] Find PID by exe name, enumerate modules, locate GameAssembly.dll
- [ ] Capture header + sections + file buffer from memory
- [ ] Parse string table → extract names → write `beebyte-map.json`

### 1.4 — IPC hot-reload + status
- [ ] New DLL→client message `resolverStatus` {types, resolved, dynamic}
- [ ] New client→DLL message `reloadNameMap` to re-read the JSON without restart
- [ ] Status bar shows `IL2CPP resolved (13705 types, 1962 BeeByte)` instead of
      the XML "Metadata unavailable" line

---

## Acceptance

- Delete `BeebyteName.h` from the build → DLL still resolves classes from JSON
- Simulate a game update (change the cached hash) → client re-extracts silently
- Status bar reflects live resolution count

## Files touched
- `internal/src/game/symbols/BeebyteDynamic.h` (new)
- `internal/src/game/symbols/GameClasses.cpp` (map source switch)
- `internal/src/core/ipc/IpcMessages.{h,cpp}` (new message types)
- `client/src/native/MetadataResolver.ts` (new, Electron) / Rust equiv (Tauri)
- `tools/meta-dumper/meta-pipeline.py` (JSON emitter)
