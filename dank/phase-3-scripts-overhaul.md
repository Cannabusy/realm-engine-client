# Phase 3 — Script System & Feature Overhaul

**Status**: Planned
**Goal**: Fix what's broken, rework the script/plugin system on the Tauri
backend, and retire dead code that can't be salvaged.

---

## Triage: fix, rework, or retire

Every feature gets classified once the Tauri test build is in-game:

- **Works in rebuild** → keep, polish
- **Broken but fixable** → fix (IPC timing, resolution, hook order)
- **Broken, not salvageable** → retire, replace with the new implementation

### Known-broken (from Electron testing)
| Symptom | Suspected cause | Plan |
|---|---|---|
| Projectile desync when shooting + toggles | shoot hook races the proxy packet path | isolate: does it repro with proxy off? DLL-only? |
| Random movement, WASD stuck | movement runtime fights WASD input | the "old movement bug" — re-test, trace input ownership |
| Targeting shows but features no-op | class/method resolution stale | should be fixed by dynamic resolution (Phase 1) |
| Scripts fail to load | TS/Electron module resolution | rework on Rust ScriptHost, not blind-port |

---

## Tasks

### 3.1 — Feature audit (in-game, Tauri build)
- [ ] Walk every ImGui toggle, record works / broken / dead
- [ ] For each broken: proxy-on vs proxy-off vs DLL-only to localize
- [ ] Document the desync + movement bugs with repro steps

### 3.2 — Script host (Rust)
- [ ] Decide runtime: embed a JS engine (deno_core / rquickjs) or native-only
- [ ] Port the `@realmengine/sdk` surface that scripts actually use
- [ ] Script debugger panel: live console, pause/resume, error surfacing
- [ ] Hot-reload that actually picks up changes

### 3.3 — SDK v2
- [ ] Direct entity queries (not just chat/party)
- [ ] Map/tile access
- [ ] Projectile data from the DLL's tracking system
- [ ] Typed events

### 3.4 — Retire dead code
- [ ] Remove plugins that don't work and have no owner
- [ ] Remove Electron-specific scaffolding once Tauri is at parity
- [ ] Remove Python meta scripts once native resolver is proven
- [ ] Remove Il2CppInspector tooling (binary scan never worked on this game)

---

## Acceptance
- Every shipped feature verified working in-game or explicitly retired
- Scripts load and hot-reload reliably with visible error reporting
- Desync + movement bugs either fixed or root-caused with a tracked plan
