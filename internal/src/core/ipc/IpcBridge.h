// Purpose: public DLL-side IPC bridge contract used by hooks, features, and UI
// code that need named-pipe state without depending on the bridge internals.

// Helpful notes:
// - IpcBridgeThread runs the pipe client loop and owns IPC session lifetime.
// - Feature state is owned by FeatureState; IpcBridge owns only overlay,
//   shutdown, threat, and auth state.

#pragma once
#include <Windows.h>
#include <cstdint>
void IpcBridge_EmitNavStatus(const char* goalKind, uint64_t goalId, uint64_t generation, const char* state, const char* reason);

// Named pipe IPC bridge between the injected DLL and the Node client.
// Pipe-delivered feature state is authoritative for unified controls.

DWORD WINAPI IpcBridgeThread(LPVOID lpParam);

// Signal the bridge thread before detour teardown.
void IpcBridge_RequestShutdown();

// ── AutoNexus threat list ────────────────────────────────────────────────
struct IpcThreat {
    int32_t attackerObjId;
    int32_t bulletId;
    float   tHitMs;                 // ms from the scan instant to impact
    int32_t fallbackDamage;         // raw projectile max damage
    uint8_t fallbackArmorPiercing;  // 0/1
};

constexpr int kIpcMaxGroundEvents = 12;

struct IpcGroundEvent {
    int32_t rawDamage = 0;
    float   tHitMs    = -1.f;
};

struct IpcGround {
    int32_t rawDamage = 0;
    float   tHitMs    = -1.f;

    int32_t count = 0;
    IpcGroundEvent events[kIpcMaxGroundEvents] = {};
};

constexpr int kIpcMaxThreats = 32;

// `truncated` — the publisher had to shed threats/ground events this tick, so
// the client's picture is known-partial (see plan 19). Threaded into the wire
// payload's trailing flag by EncodeThreats.
void IpcBridge_PublishThreats(const IpcThreat* threats, int count, const IpcGround& ground, bool truncated);

// ── Killaura aim state ───────────────────────────────────────────────────
// Wire schema v2 (encoder: IpcMessages::EncodeAim, decoder: client
// src/bridge/DllAimBus.ts). Keep the two in lockstep.
//
// v2 carries the SHOT ORIGIN ITSELF plus the generation that produced it, so the
// outbound rewrite forwards the DLL's one authoritative value instead of
// re-deriving a second one from tx/ty/standoff. See KillAura.h.
constexpr int AIM_SCHEMA_VERSION = 2;

struct IpcAim {
    uint8_t  armed    = 0;    // 0/1
    uint8_t  mode     = 0;    // 0 = at-target, 1 = at-mouse
    int32_t  targetId = 0;
    float    tx = 0.f, ty = 0.f;
    float    px = 0.f, py = 0.f;
    float    standoffTiles  = 0.f;
    float    maxOffsetTiles = 0.f;
    uint32_t stampMs = 0;
    // v2. `originValid == 0` means the refresh refused an origin (the caps in
    // KillAura::SolveShotOrigin) — consumers must NOT rewrite.
    uint8_t  originValid = 0;
    float    ox = 0.f, oy = 0.f;   // ABSOLUTE world tiles
    uint32_t generation  = 0;      // KillAura refresh counter
};

void IpcBridge_PublishAim(const IpcAim& aim);

// ── Camera state (for external Rust egui overlay W2S projection) ─────────
struct IpcCamera {
    float camX = 0.f, camY = 0.f;
    float angleDeg = 0.f;
    float zoom = 1.f;
    float pixelX = 0.f, pixelY = 0.f, pixelW = 0.f, pixelH = 0.f;
    float screenW = 0.f, screenH = 0.f;
    float fps = 0.f;
    uint8_t walkActive = 0;
    uint8_t bagActive  = 0;
    float walkX = 0.f, walkY = 0.f;
};

void IpcBridge_PublishCamera(const IpcCamera& cam);

// ── Resolver / Pointer / Debug snapshot (for external Rust egui debug tabs) ─
struct IpcDebugPointers {
    uint64_t appMgr = 0;
    uint64_t worldMgr = 0;
    uint64_t localPlayer = 0;
    int32_t entityCount = 0;
    int32_t tileCount = 0;
    int32_t projCount = 0;
};

void IpcBridge_PublishDebugPointers(const IpcDebugPointers& ptrs);

// Auth/session state.
const char* IpcBridge_GetUserId();
bool        IpcBridge_IsAuthenticated();

// Admin-controlled overlay gate.
bool        IpcBridge_IsOverlayEnabled();
void        IpcBridge_SetOverlayEnabled(bool on);

// Apply latest pipe feature state from the render thread once per frame.
void        IpcBridge_ApplyFeatureOverrides();
