# Phase 4 — Standalone DankRealm Release

**Status**: Planned
**Goal**: Ship `DankRealm.exe` as a finished, branded product and remove the
old Electron project.

---

## Tasks

### 4.1 — Branding
- [ ] App icon, splash, window chrome (dank-api strain theme, DankRealm identity)
- [ ] Dashboard branding throughout
- [ ] Rename all "Realm Engine" references → "Dank Realm"

### 4.2 — Distribution
- [ ] NSIS installer + portable build via Tauri bundler
- [ ] Auto-updater (Tauri updater or custom, pointing at own server)
- [ ] Code signing (resolve the signtool timestamp hang seen in Electron builds —
      use a reliable timestamp URL or sign offline)

### 4.3 — Licensing integration
- [ ] Wire the KeyAuth-replacement / custom licensing (see custom-licensing-system)
- [ ] HWID + session auth, same model as DankLoader

### 4.4 — Cleanup / retirement
- [ ] Archive the Electron `client/` tree once Tauri is at full parity
- [ ] Keep `internal/` (the C++ DLL) — it's the engine, shared by both
- [ ] Update README, SETUP, CONTRIBUTING for the Tauri workflow
- [ ] One final Electron tag before removal, for history

---

## Acceptance
- `DankRealm.exe` installs, launches, auto-updates, authenticates
- Electron client archived; repo is Tauri + C++ DLL only
- Build is reproducible from a clean checkout with documented toolchain
