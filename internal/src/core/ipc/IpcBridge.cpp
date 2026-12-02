// Purpose: owns the DLL-side named-pipe bridge loop and the public IpcBridge_*
// API for overlay, shutdown, threat, and auth state.

// Helpful notes:
// - This DLL is the pipe client; the Node/Electron side is the pipe server.
// - The bridge speaks plaintext length-prefixed JSON dispatched by "type";
//   liveness is tracked by bidirectional heartbeats in s_conn (no MAC/auth).
// - Per-frame feature application lives in FeatureRuntime; this file only
//   accepts pipe commands, publishes player/diagnostic events, and reconnects.
// - Feature state is owned by FeatureState; no forwarding shims remain here.

#include "pch-il2cpp.h"
#include "IpcBridge.h"
#include "settings.h"
#include "DbgFileLog.h"
#include "RuntimeOffsets.h"

#ifndef BUILD_PIPE_NAME
#define BUILD_PIPE_NAME "\\\\.\\pipe\\lfg-dev-bridge"
#endif

#include <atomic>
#include <mutex>
#include <vector>
#include <string>
#include <cstdio>
#include <cstring>
#include <iostream>

#include "IpcFraming.h"
#include "IpcJson.h"
#include "IpcMessages.h"
#include "FeatureState.h"
#include "FeatureRuntime.h"
#include "FeatureCommandRegistry.h"
#include "BridgeLatencyDiag.h"

// Debug logging

#ifdef _DEBUG
#define DbgLog(fmt, ...) do { \
    char _b[512]; snprintf(_b, sizeof(_b), fmt, ##__VA_ARGS__); \
    std::cout << "[IpcBridge] " << _b << std::endl; \
} while(0)
#else
#define DbgLog(fmt, ...) (void)0
#endif

// Pipe constants and shared state

static const char* PipeName() { return BUILD_PIPE_NAME; }
static const DWORD PIPE_BUFFER_SIZE = 65536;

// Connection liveness state (single-threaded — only touched by IpcBridgeThread).
struct BridgeConn {
    int       heartbeatMisses;    // consecutive unanswered heartbeats
    ULONGLONG lastHeartbeatSent;  // GetTickCount64() of last heartbeat we sent
    bool      heartbeatPending;   // we sent a heartbeat, awaiting heartbeatResp
    bool      connected;          // hello sent, loop live
};
static BridgeConn s_conn = {};

static const DWORD HEARTBEAT_INTERVAL_MS = 5000;
static const int   HEARTBEAT_MAX_MISSES  = 3;

// Session and overlay state

const char* IpcBridge_GetUserId()       { return ""; }
bool        IpcBridge_IsAuthenticated() { return s_conn.connected && s_conn.heartbeatMisses < HEARTBEAT_MAX_MISSES; }

static std::atomic<bool> s_overlayEnabled{false};

bool IpcBridge_IsOverlayEnabled() { return s_overlayEnabled.load(std::memory_order_relaxed); }
void IpcBridge_SetOverlayEnabled(bool on)
{
    s_overlayEnabled.store(on, std::memory_order_relaxed);
    if (!on) settings.bShowMenu = false;
    DbgLog("overlayEnabled = %s", on ? "true" : "false");
}

void IpcBridge_ApplyFeatureOverrides()
{
    FeatureRuntime::ApplyOverrides();
}

static std::atomic<bool> s_shutdown{false};
void IpcBridge_RequestShutdown() { s_shutdown = true; }

// Pending pipe events

struct PendingEvent { char pluginId[32]; char action[128]; };
static std::mutex s_pendingEventsMutex;
static std::vector<PendingEvent> s_pendingEvents;
static constexpr size_t kPendingEventsCap = 64;

static std::mutex s_navStatusMutex;
static std::vector<std::string> s_navStatuses;

void IpcBridge_EmitNavStatus(const char* goalKind, uint64_t goalId, uint64_t generation, const char* state, const char* reason)
{
    char message[384];
    const int length = IpcMessages::BuildNavStatus(message, sizeof(message), goalKind, goalId, generation, state, reason);
    if (length < 0) return;
    std::lock_guard<std::mutex> guard(s_navStatusMutex);
    if (s_navStatuses.size() >= kPendingEventsCap) s_navStatuses.erase(s_navStatuses.begin());
    s_navStatuses.emplace_back(message, length);
}

static std::mutex s_threatsMutex;
static IpcThreat  s_threats[kIpcMaxThreats];
static int        s_threatCount     = 0;
static bool       s_threatsPending  = false;
static bool       s_threatsTruncated = false;
static IpcGround  s_ground;

void IpcBridge_PublishThreats(const IpcThreat* threats, int count, const IpcGround& ground, bool truncated)
{
    if (count < 0) count = 0;
    if (count > kIpcMaxThreats) count = kIpcMaxThreats;
    std::lock_guard<std::mutex> lk(s_threatsMutex);
    for (int i = 0; i < count; ++i) s_threats[i] = threats[i];
    s_threatCount     = count;
    s_ground          = ground;
    s_threatsTruncated = truncated;
    s_threatsPending  = true;
}

static std::mutex s_aimMutex;
static IpcAim     s_aim;
static bool       s_aimPending = false;

void IpcBridge_PublishAim(const IpcAim& aim)
{
    std::lock_guard<std::mutex> lk(s_aimMutex);
    s_aim        = aim;
    s_aimPending = true;
}

static std::mutex s_camMutex;
static IpcCamera  s_cam;
static bool       s_camPending = false;

void IpcBridge_PublishCamera(const IpcCamera& cam)
{
    std::lock_guard<std::mutex> lk(s_camMutex);
    s_cam        = cam;
    s_camPending = true;
}

static std::mutex       s_dbgMutex;
static IpcDebugPointers s_dbgPtrs{};
static ULONGLONG        s_lastDbgSentMs = 0;

void IpcBridge_PublishDebugPointers(const IpcDebugPointers& ptrs)
{
    std::lock_guard<std::mutex> lk(s_dbgMutex);
    s_dbgPtrs = ptrs;
}

static void AppendJsonEscaped(std::string& out, const char* s)
{
    out.push_back('"');
    if (s) {
        for (const char* p = s; *p; ++p) {
            if (*p == '"' || *p == '\\') out.push_back('\\');
            out.push_back(*p);
        }
    }
    out.push_back('"');
}

static bool WriteDebugSnapshot(HANDLE hPipe)
{
    const ULONGLONG now = GetTickCount64();
    if (now - s_lastDbgSentMs < 1000) return true;
    s_lastDbgSentMs = now;

    IpcDebugPointers ptrs{};
    {
        std::lock_guard<std::mutex> lk(s_dbgMutex);
        ptrs = s_dbgPtrs;
    }

    int resolved = 0, fallback = 0, suspect = 0, pending = 0;
    RuntimeOffsets::GetOffsetSummary(resolved, fallback, suspect, pending);

    constexpr int kMaxRows = 160;
    RuntimeOffsets::OffsetReportRow rows[kMaxRows]{};
    int total = RuntimeOffsets::GetOffsetReport(rows, kMaxRows);
    int n = (total < kMaxRows) ? total : kMaxRows;

    std::string json;
    json.reserve(4096);
    char hdr[512];
    snprintf(hdr, sizeof(hdr),
        "{\"type\":\"debugSnapshot\","
        "\"appMgr\":\"0x%llX\",\"worldMgr\":\"0x%llX\",\"localPlayer\":\"0x%llX\","
        "\"entities\":%d,\"tiles\":%d,\"projectiles\":%d,"
        "\"bindingsReady\":%s,\"allResolved\":%s,\"hasGivenUp\":%s,\"methodAuth\":%s,"
        "\"resolved\":%d,\"fallback\":%d,\"suspect\":%d,\"pending\":%d,"
        "\"ppWitness\":",
        (unsigned long long)ptrs.appMgr,
        (unsigned long long)ptrs.worldMgr,
        (unsigned long long)ptrs.localPlayer,
        ptrs.entityCount, ptrs.tileCount, ptrs.projCount,
        RuntimeOffsets::BindingsReady() ? "true" : "false",
        RuntimeOffsets::AllResolved() ? "true" : "false",
        RuntimeOffsets::HasGivenUp() ? "true" : "false",
        RuntimeOffsets::MethodLookupAuthenticated() ? "true" : "false",
        resolved, fallback, suspect, pending);
    json.append(hdr);
    AppendJsonEscaped(json, RuntimeOffsets::ProjectilePropsWitness());
    json.append(",\"offsets\":[");
    for (int i = 0; i < n; ++i) {
        if (i > 0) json.push_back(',');
        json.push_back('[');
        AppendJsonEscaped(json, rows[i].className);
        json.push_back(',');
        AppendJsonEscaped(json, rows[i].fieldName);
        char nums[64];
        snprintf(nums, sizeof(nums), ",%u,%u,%u]",
            rows[i].fallback, rows[i].value, static_cast<unsigned>(rows[i].state));
        json.append(nums);
    }
    json.append("]}");

    return IpcFraming::WriteMessage(hPipe, json.data(), static_cast<int>(json.size()));
}

// Room for the compact versioned payload (see IpcMessages::EncodeThreats):
// "<version>;<ground>;<threats>;<T>" — +4 over the raw segments for the leading
// "1;" and trailing ";<T>" tokens.
constexpr int kThreatEntryMax = 11 + 11 + 14 + 11 + 1 + 5;
constexpr int kGroundSegMax   = (11 + 1 + 14) + kIpcMaxGroundEvents * (1 + 11 + 1 + 14) + 2;
constexpr int kThreatPayloadMax = kIpcMaxThreats * kThreatEntryMax + kGroundSegMax + 1 + 4;

static bool WriteThreats(HANDLE hPipe, char* msgBuf, int msgBufSize)
{
    IpcThreat local[kIpcMaxThreats];
    IpcGround localGround{};
    int  n         = 0;
    bool truncated = false;
    {
        std::lock_guard<std::mutex> lk(s_threatsMutex);
        if (!s_threatsPending) return true;   // nothing new
        s_threatsPending = false;
        n = s_threatCount;
        for (int i = 0; i < n; ++i) local[i] = s_threats[i];
        localGround = s_ground;
        truncated   = s_threatsTruncated;
    }

    char payload[kThreatPayloadMax] = {};
    if (IpcMessages::EncodeThreats(payload, sizeof(payload), local, n, localGround, truncated) < 0)
        return true;   // encode failure — skip this tick
    const int len = IpcMessages::BuildThreats(msgBuf, msgBufSize, payload);
    return IpcFraming::WriteMessage(hPipe, msgBuf, len);
}

static bool WriteAim(HANDLE hPipe, char* msgBuf, int msgBufSize)
{
    IpcAim local{};
    {
        std::lock_guard<std::mutex> lk(s_aimMutex);
        if (!s_aimPending) return true;   // nothing new
        s_aimPending = false;
        local = s_aim;
    }

    // Ample for the fixed 15-token layout (see IpcMessages::EncodeAim).
    char payload[256] = {};
    if (IpcMessages::EncodeAim(payload, sizeof(payload), local) < 0)
        return true;   // encode failure — skip this tick
    const int len = IpcMessages::BuildAim(msgBuf, msgBufSize, payload);
    return IpcFraming::WriteMessage(hPipe, msgBuf, len);
}

static bool WriteCamera(HANDLE hPipe, char* msgBuf, int msgBufSize)
{
    IpcCamera local{};
    {
        std::lock_guard<std::mutex> lk(s_camMutex);
        if (!s_camPending) return true;
        s_camPending = false;
        local = s_cam;
    }
    const int len = IpcMessages::BuildCamera(msgBuf, msgBufSize, local);
    if (len < 0) return true;
    return IpcFraming::WriteMessage(hPipe, msgBuf, len);
}

static bool WriteHotkeyEvent(HANDLE hPipe, char* msgBuf, int msgBufSize, const char* pluginId, const char* action, bool value)
{
    if (!hPipe || !msgBuf || !pluginId || !action) return false;
    const int len = IpcMessages::BuildHotkeyEvent(msgBuf, msgBufSize, pluginId, action, value);
    return IpcFraming::WriteMessage(hPipe, msgBuf, len);
}

// Heartbeat liveness dispatcher

static bool HandleControlMessage(char* json, HANDLE hPipe, char* msgBuf, int msgBufSize)
{
    char typeBuf[64] = {};
    if (!IpcJson::GetString(json, "type", typeBuf, sizeof(typeBuf))) return false;
    if (strcmp(typeBuf, "heartbeat") == 0) {
        IpcFraming::WriteMessage(hPipe, msgBuf, IpcMessages::BuildHeartbeatResp(msgBuf, msgBufSize));
        return true;
    }
    if (strcmp(typeBuf, "heartbeatResp") == 0) {
        s_conn.heartbeatPending = false;
        s_conn.heartbeatMisses = 0;
        return true;
    }
    return false;
}

// Feature command parsing and dispatch

static bool ParseSetFeatureCommand(char* json, FeatureCommand* out)
{
    if (!out) return false;
    if (!IpcJson::GetString(json, "key", out->key, sizeof(out->key))) return false;
    if (!IpcJson::GetString(json, "valueType", out->valueType, sizeof(out->valueType))) return false;
    if (strcmp(out->valueType, "b") == 0) {
        strncpy_s(out->value, sizeof(out->value), IpcJson::GetBool(json, "value") ? "true" : "false", _TRUNCATE);
    } else if (strcmp(out->valueType, "n") == 0) {
        if (!IpcJson::GetNumberToken(json, "value", out->value, sizeof(out->value))) return false;
    } else if (strcmp(out->valueType, "s") == 0) {
        if (!IpcJson::GetString(json, "value", out->value, sizeof(out->value))) return false;
    } else {
        return false;
    }
    DBG_FILE_LOG("[IpcBridge] setFeature: key=" << out->key << " valueType=" << out->valueType << " value=" << out->value);
    BridgeLatencyDiag::NoteReceived(out->key);  // item 4b: measurement only
    return true;
}

static void DispatchSetFeature(char* json)
{
    FeatureCommand feature{};
    if (!ParseSetFeatureCommand(json, &feature)) return;
    FeatureCommandRegistry::Apply(feature);
}

static void DispatchCommand(char* json)
{
    char typeBuf[64] = {};
    if (!IpcJson::GetString(json, "type", typeBuf, sizeof(typeBuf))) return;
    if (strcmp(typeBuf, "setFeature") == 0) DispatchSetFeature(json);
}

// Bridge thread

DWORD WINAPI IpcBridgeThread(LPVOID)
{
    DBG_FILE_LOG("[IpcBridgeThread] Entered (DLL-as-client mode).");
    DbgLog("Thread started.");
    DBG_FILE_LOG("[IpcBridgeThread] Connecting to pipe: " << PipeName());
    while (!s_shutdown) {
        if (!WaitNamedPipeA(PipeName(), 2000)) {
            if (s_shutdown) break;
            Sleep(500);
            continue;
        }

        HANDLE hPipe = CreateFileA(PipeName(), GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
        if (hPipe == INVALID_HANDLE_VALUE) {
            const DWORD err = GetLastError();
            DBG_FILE_LOG("[IpcBridgeThread] CreateFile failed: " << err);
            if (err == ERROR_PIPE_BUSY) WaitNamedPipeA(PipeName(), 2000);
            else Sleep(2000);
            continue;
        }

        DWORD pipeMode = PIPE_READMODE_BYTE;
        SetNamedPipeHandleState(hPipe, &pipeMode, NULL, NULL);

        DBG_FILE_LOG("[IpcBridgeThread] Connected to Node.js pipe server. Sending hello...");
        DbgLog("Connected. Sending hello...");
        s_conn = {};

        char msgBuf[PIPE_BUFFER_SIZE];
        int len = IpcMessages::BuildHello(msgBuf, sizeof(msgBuf));
        if (!IpcFraming::WriteMessage(hPipe, msgBuf, len)) {
            DbgLog("Failed to send hello.");
            CloseHandle(hPipe);
            Sleep(1000);
            continue;
        }

        char readBuf[PIPE_BUFFER_SIZE];
        DbgLog("Hello sent. Entering main loop.");
        ULONGLONG lastPlayerPush = 0;
        s_conn.connected = true;
        s_conn.lastHeartbeatSent = GetTickCount64();
        bool connected = true;
        bool sentUnresolvedClasses = false;

        std::vector<std::string> pluginToggleEvents;
        std::vector<PendingEvent> drained;
        std::vector<std::string> navigationStatuses;
        pluginToggleEvents.reserve(8);
        drained.reserve(16);
        navigationStatuses.reserve(8);

        while (connected && !s_shutdown) {
            bool didWork = false;
            constexpr int kMaxDrainPerIteration = 256;
            for (int drainedCount = 0; drainedCount < kMaxDrainPerIteration; ++drainedCount) {
                int readLen = IpcFraming::ReadMessage(hPipe, readBuf, sizeof(readBuf) - 1);
                if (readLen < 0) {
                    DbgLog("Server disconnected.");
                    connected = false;
                    break;
                }
                if (readLen == 0) break;          // pipe empty — nothing more queued
                didWork = true;
                readBuf[readLen] = '\0';
                if (!HandleControlMessage(readBuf, hPipe, msgBuf, sizeof(msgBuf)))
                    DispatchCommand(readBuf);
            }
            if (!connected) break;

            ULONGLONG now = GetTickCount64();
            if (now - s_conn.lastHeartbeatSent >= HEARTBEAT_INTERVAL_MS) {
                if (s_conn.heartbeatPending) {
                    s_conn.heartbeatMisses++;
                    DbgLog("Heartbeat miss #%d.", s_conn.heartbeatMisses);
                    if (s_conn.heartbeatMisses >= HEARTBEAT_MAX_MISSES) {
                        DbgLog("Too many misses - disconnecting.");
                        connected = false;
                        break;
                    }
                }
                len = IpcMessages::BuildHeartbeat(msgBuf, sizeof(msgBuf));
                if (!IpcFraming::WriteMessage(hPipe, msgBuf, len)) {
                    connected = false;
                    break;
                }
                s_conn.heartbeatPending = true;
                s_conn.lastHeartbeatSent = now;
            }

            if (now - lastPlayerPush >= 200) {
                lastPlayerPush = now;
                len = IpcMessages::BuildPlayer(msgBuf, sizeof(msgBuf));
                if (!IpcFraming::WriteMessage(hPipe, msgBuf, len)) {
                    connected = false;
                    break;
                }
            }

            if (FeatureRuntime::PollSocketHotkeyEvent() && !WriteHotkeyEvent(hPipe, msgBuf, sizeof(msgBuf), "socket", "toggle", true)) {
                connected = false;
                break;
            }

            pluginToggleEvents.clear();
            FeatureRuntime::CollectPluginToggleHotkeyEvents(pluginToggleEvents);
            for (const auto& pluginId : pluginToggleEvents) {
                didWork = true;
                if (!WriteHotkeyEvent(hPipe, msgBuf, sizeof(msgBuf), pluginId.c_str(), "togglePlugin", true)) {
                    connected = false;
                    break;
                }
            }
            if (!connected) break;

            const int noclipEnabled = FeatureState::ConsumePendingPlayerNoclipEnabled();
            if (noclipEnabled >= 0) {
                didWork = true;
                if (!WriteHotkeyEvent(hPipe, msgBuf, sizeof(msgBuf), "player-noclip", "noclipEnabled", noclipEnabled != 0)) {
                    connected = false;
                    break;
                }
            }

            drained.clear();
            {
                std::lock_guard<std::mutex> lk(s_pendingEventsMutex);
                if (!s_pendingEvents.empty()) drained.swap(s_pendingEvents);
            }
            for (const auto& ev : drained) {
                didWork = true;
                if (!WriteHotkeyEvent(hPipe, msgBuf, sizeof(msgBuf), ev.pluginId, ev.action, true)) {
                    connected = false;
                    break;
                }
            }
            if (!connected) break;

            navigationStatuses.clear();
            {
                std::lock_guard<std::mutex> guard(s_navStatusMutex);
                if (!s_navStatuses.empty()) navigationStatuses.swap(s_navStatuses);
            }
            for (const auto& status : navigationStatuses) {
                didWork = true;
                if (!IpcFraming::WriteMessage(hPipe, status.c_str(), static_cast<int>(status.size()))) {
                    connected = false;
                    break;
                }
            }
            if (!connected) break;

            if (!WriteThreats(hPipe, msgBuf, sizeof(msgBuf))) {
                connected = false;
                break;
            }

            if (!WriteAim(hPipe, msgBuf, sizeof(msgBuf))) {
                connected = false;
                break;
            }

            if (!WriteCamera(hPipe, msgBuf, sizeof(msgBuf))) {
                connected = false;
                break;
            }

            if (!WriteDebugSnapshot(hPipe)) {
                connected = false;
                break;
            }

            if (!sentUnresolvedClasses && RuntimeOffsets::HasGivenUp()) {
                sentUnresolvedClasses = true;
                const char* classes = RuntimeOffsets::GetUnresolvedClassNames();
                if (classes && classes[0] != '\0') {
                    len = IpcMessages::BuildUnresolvedClasses(msgBuf, sizeof(msgBuf), classes);
                    IpcFraming::WriteMessage(hPipe, msgBuf, len);
                }
            }
            Sleep(didWork ? 1 : 4);
        }

        s_conn = {};
        CloseHandle(hPipe);
        DbgLog("Disconnected. Will reconnect.");
    }

    DbgLog("Thread exiting.");
    return 0;
}
