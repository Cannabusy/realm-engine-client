#include "pch-il2cpp.h"
#include <cstdio>

#include "DirectX.h"
#include "core/runtime/InputFocus.h"
#include "Il2CppHook.h"
#include "settings.h"
#include "gui/tabs/TestTAB.h"
#include "gui/tabs/VisualsTAB.h"
#include "gui/tabs/CombatTab/CombatTAB.h"
#include "gui/tabs/PlayerTAB.h"
#include <imgui/imgui_impl_dx11.h>
#include <imgui/imgui_impl_win32.h>
#include <mutex>
#include <atomic>
#include <chrono>
#include <thread>
#include <Il2CppResolver.h>
#include "features/combat/autoaim/modes/AutoAim.h"
#include "RuntimeOffsets.h"
#include "BootGate.h"
#include "GameState.h"
#include "LocalPlayer.h"
#include "SkinChanger.h"
#include "BagLooter.h"
#include "SpeedHack.h"
#include "FpsSetter.h"
#include "gui/tabs/CameraTAB.h"
#include "gui/CamState.h"
#include "FeatureRuntime.h"
#include "ChatToast.h"
#include "HwidCapture.h"
#include "keybinds.h"
#include "gui/tabs/WorldTAB.h"
#include "DiagTiming.h"
#include "IpcBridge.h"
#include "features/control/FeatureState.h"

namespace {

static float s_cachedScreenW = 0.f;
static float s_cachedScreenH = 0.f;


void UpdateCachedClientSize()
{
	HWND wnd = DirectX::window;
	if (!wnd)
		return;
	RECT rc{};
	GetClientRect(wnd, &rc);
	s_cachedScreenW = static_cast<float>(rc.right - rc.left);
	s_cachedScreenH = static_cast<float>(rc.bottom - rc.top);
}

static float ComputePresentFps()
{
	static auto s_last = std::chrono::steady_clock::now();
	static float s_fps = 60.f;
	static int s_frames = 0;
	++s_frames;
	const auto now = std::chrono::steady_clock::now();
	const double dt = std::chrono::duration<double>(now - s_last).count();
	if (dt >= 0.25) {
		s_fps = static_cast<float>(static_cast<double>(s_frames) / dt);
		s_frames = 0;
		s_last = now;
	}
	return s_fps;
}

void PublishCameraTelemetry(float fps)
{
	if (!GameState::GetWorldMgr() || !LocalPlayer::GetPtr()) {
		return;
	}
	static ULONGLONG s_lastRefreshMs = 0;
	static ULONGLONG s_lastCamPushMs = 0;
	const ULONGLONG nowMs = GetTickCount64();
	if (nowMs - s_lastRefreshMs >= 50) {
		s_lastRefreshMs = nowMs;
		CameraTAB::ForceRefresh();
	}
	if (nowMs - s_lastCamPushMs >= 16) {
		IpcCamera cam{};
		const CamState::Snapshot& cs = CamState::Get();
		if (cs.valid && cs.zoom > 0.5f) {
			cam.camX = cs.camX;
			cam.camY = cs.camY;
			cam.angleDeg = cs.angleRad * 57.2957795f;
			cam.zoom = cs.zoom; // px per tile
			cam.pixelX = cs.cx;
			cam.pixelY = cs.cy;
			cam.pixelW = CameraTAB::GetPixelRectW();
			cam.pixelH = CameraTAB::GetPixelRectH();
		} else {
			const float pw = CameraTAB::GetPixelRectW();
			const float ph = CameraTAB::GetPixelRectH();
			const float ortho = CameraTAB::GetZoom();
			cam.camX = CameraTAB::GetCamWorldX();
			cam.camY = -CameraTAB::GetCamWorldY();
			cam.angleDeg = CameraTAB::GetAngle();
			cam.zoom = (ortho > 0.01f && ph > 1.0f) ? (ph / (2.0f * ortho)) : 0.f;
			cam.pixelX = CameraTAB::GetPixelRectX() + pw * 0.5f;
			cam.pixelY = s_cachedScreenH - (CameraTAB::GetPixelRectY() + ph * 0.5f);
			cam.pixelW = pw;
			cam.pixelH = ph;
		}
		cam.screenW = s_cachedScreenW;
		cam.screenH = s_cachedScreenH;
		cam.fps = fps;
		cam.walkActive = FeatureState::GetWalkTargetActive() ? 1 : 0;
		cam.bagActive = (BagLooter::GetActiveBagId() != 0) ? 1 : 0;
		cam.walkX = FeatureState::GetWalkTargetX();
		cam.walkY = FeatureState::GetWalkTargetY();

		static IpcCamera s_prevCam{};
		const bool changed = (cam.camX != s_prevCam.camX || cam.camY != s_prevCam.camY
			|| cam.angleDeg != s_prevCam.angleDeg || cam.zoom != s_prevCam.zoom
			|| cam.pixelX != s_prevCam.pixelX || cam.pixelY != s_prevCam.pixelY
			|| cam.walkActive != s_prevCam.walkActive || cam.bagActive != s_prevCam.bagActive);
		if (changed || (nowMs - s_lastCamPushMs >= 250)) {
			s_lastCamPushMs = nowMs;
			s_prevCam = cam;
			IpcBridge_PublishCamera(cam);
		}
	}
	static ULONGLONG s_lastDbgPushMs = 0;
	if (nowMs - s_lastDbgPushMs >= 500) {
		s_lastDbgPushMs = nowMs;
		IpcDebugPointers ptrs{};
		ptrs.appMgr = static_cast<uint64_t>(WorldTAB::GetAppMgrPtr());
		ptrs.worldMgr = static_cast<uint64_t>(WorldTAB::GetWorldMgrPtr());
		ptrs.localPlayer = reinterpret_cast<uint64_t>(LocalPlayer::GetPtr());
		ptrs.entityCount = static_cast<int32_t>(WorldTAB::GetEntities().size());
		ptrs.tileCount = static_cast<int32_t>(WorldTAB::GetTiles().size());
		ptrs.projCount = static_cast<int32_t>(WorldTAB::GetProjectiles().size());
		IpcBridge_PublishDebugPointers(ptrs);
	}
}

void DrawFpsOverlayTopCameraRect()
{
	ImDrawList* fg = ImGui::GetForegroundDrawList();
	if (!fg)
		return;

	// Keep Unity pixelRect fresh even when Debug/Test overlays are idle (menu closed).
	static float s_camRectRefreshAccum = 0.f;
	s_camRectRefreshAccum += ImGui::GetIO().DeltaTime;
	if (s_camRectRefreshAccum >= 0.2f) {
		s_camRectRefreshAccum = 0.f;
		CameraTAB::ForceRefresh();
	}

	if (!DirectX::window)
		return;
	const float screenW = s_cachedScreenW;
	const float screenH = s_cachedScreenH;
	if (screenW <= 0.f || screenH <= 0.f)
		return;

	const float prX = CameraTAB::GetPixelRectX();
	const float prY = CameraTAB::GetPixelRectY();
	const float prW = CameraTAB::GetPixelRectW();
	const float prH = CameraTAB::GetPixelRectH();

	float centerX;
	float textY;
	if (prW > 16.f && prH > 16.f) {
		centerX = prX + prW * 0.5f;
		textY = screenH - (prY + prH) + 6.f;
	} else {
		centerX = screenW * 0.5f;
		textY = 6.f;
	}

	const float fps = ImGui::GetIO().Framerate;
	{
		static ULONGLONG s_lastCamPushMs = 0;
		const ULONGLONG nowMs = GetTickCount64();
		if (nowMs - s_lastCamPushMs >= 33) {
			s_lastCamPushMs = nowMs;
			IpcCamera cam{};
			cam.camX = CameraTAB::GetCamWorldX();
			cam.camY = CameraTAB::GetCamWorldY();
			cam.angleDeg = CameraTAB::GetAngle();
			cam.zoom = CameraTAB::GetZoom();
			cam.pixelX = prX;
			cam.pixelY = prY;
			cam.pixelW = prW;
			cam.pixelH = prH;
			cam.screenW = screenW;
			cam.screenH = screenH;
			cam.fps = fps;
			cam.walkActive = FeatureState::GetWalkTargetActive() ? 1 : 0;
			cam.bagActive = (BagLooter::GetActiveBagId() != 0) ? 1 : 0;
			cam.walkX = FeatureState::GetWalkTargetX();
			cam.walkY = FeatureState::GetWalkTargetY();
			IpcBridge_PublishCamera(cam);
		}
	}
	char buf[48];
	std::snprintf(buf, sizeof(buf), "%.0f FPS", fps);

	const ImVec2 ts = ImGui::CalcTextSize(buf);
	const ImVec2 pos(centerX - ts.x * 0.5f, textY);
	fg->AddText(ImVec2(pos.x + 1.f, pos.y + 1.f), IM_COL32(0, 0, 0, 200), buf);
	fg->AddText(pos, IM_COL32(220, 255, 200, 255), buf);
}
} // namespace

D3D_PRESENT_FUNCTION oPresent = nullptr;
HWND DirectX::window = nullptr;
HANDLE DirectX::hRenderSemaphore = nullptr;
ID3D11Device* DirectX::pDevice = nullptr;
ID3D11DeviceContext* DirectX::pContext = nullptr;
static ID3D11RenderTargetView* pRenderTargetView = nullptr;
static WNDPROC oWndProc = nullptr;
static std::atomic<bool> g_unloading{false};

extern LRESULT ImGui_ImplWin32_WndProcHandler(HWND hWnd, UINT msg, WPARAM wParam, LPARAM lParam);

static MouseStateCache mouseCache;

LRESULT __stdcall dWndProc(const HWND hWnd, UINT uMsg, WPARAM wParam, LPARAM lParam) {
	if (g_unloading)
		return CallWindowProc(oWndProc, hWnd, uMsg, wParam, lParam);

	KeyBinds::WndProc(uMsg, wParam, lParam);

	if (settings.ImGuiInitialized && ImGui::GetCurrentContext()) {
		ImGui_ImplWin32_WndProcHandler(hWnd, uMsg, wParam, lParam);

		if (settings.bShowMenu) {
			const ImGuiIO& io = ImGui::GetIO();
			const bool isMouse = (uMsg >= WM_MOUSEFIRST && uMsg <= WM_MOUSELAST);
			const bool isKey   = (uMsg == WM_KEYDOWN    || uMsg == WM_KEYUP ||
			                      uMsg == WM_SYSKEYDOWN || uMsg == WM_SYSKEYUP ||
			                      uMsg == WM_CHAR);
			const bool isToggle = isKey && wParam == settings.KeyBinds.Toggle_Menu;
			if ((isMouse && io.WantCaptureMouse) ||
			    (isKey && !isToggle && io.WantCaptureKeyboard))
				return 1;
		}
	}

	if (uMsg == WM_SIZE) {
		UpdateCachedClientSize();
		if (pRenderTargetView) {
			pRenderTargetView->Release();
			pRenderTargetView = nullptr;
		}
	}
	return CallWindowProc(oWndProc, hWnd, uMsg, wParam, lParam);
}

HRESULT __stdcall dPresent(IDXGISwapChain* __this, UINT SyncInterval, UINT Flags) {
	if (g_unloading)
		return oPresent(__this, SyncInterval, Flags);

	// Register THIS thread with IL2CPP before any Tick below touches managed
	// state. Present runs on the render thread, which AttachIl2Cpp() (called on
	// the Run thread at load) never registered — yet GameState::Tick,
	// HwidCapture::Tick and BootGate::Tick all allocate managed objects. An
	// allocation from an unregistered thread makes the GC abort the process with
	// "Fatal error in GC: collecting from unknown thread" on the first frame.
	// EnsureThreadAttached is thread_local and idempotent: one bool test after
	// the first call. Fail closed — skip the ticks rather than risk the GC.
	if (!Il2CppHook::EnsureThreadAttached())
		return oPresent(__this, SyncInterval, Flags);

	// Field diagnostics (default OFF; see DiagTiming.h). Frame-cap waiting is
	// measured separately so it is never mistaken for work.
	DiagTiming::PollFlag();
	const bool diagOn = DiagTiming::On();
	const double diagT0 = diagOn ? DiagTiming::NowMs() : 0.0;
	double diagCapMs = 0.0;

	// DEBUG BISECT #2: SpeedHack::Tick lazily installs IL2CPP hooks via
	// Detours every frame on the render thread. Detours' transaction
	// commit suspends all other threads — if any holds the IL2CPP lock
	// when Tick fires, install hangs forever and the game freezes. The
	// rewrite from MinHook to Detours in the Bugs merge is the most
	// likely cause of "inject then freeze". Re-enable once the install
	// path is moved off the render thread (e.g. one-shot in Load(), or
	// a worker thread) — or reverted to MinHook.
	// XRebuild-style speedhack hooks install lazily once IL2CPP is ready.
	// SpeedHack::Tick();
	FpsSetter::Tick();

	// Present-level FPS cap (busy-wait, matches XRebuild dPresent approach).
	{
		const double diagCap0 = diagOn ? DiagTiming::NowMs() : 0.0;
		static auto s_lastPresent = std::chrono::steady_clock::now();
		const int targetFps = FpsSetter::GetTargetFps();
		if (targetFps > 0) {
			const double targetMs = 1000.0 / static_cast<double>(targetFps);
			auto now = std::chrono::steady_clock::now();
			const double elapsedMs = std::chrono::duration<double, std::milli>(now - s_lastPresent).count();
			if (elapsedMs < targetMs) {
				const double remaining = targetMs - elapsedMs;
				if (remaining > 1.5)
					std::this_thread::sleep_for(std::chrono::milliseconds(static_cast<int>(remaining - 1.0)));
				while (std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - s_lastPresent).count() < targetMs)
					std::this_thread::yield();
			}
			s_lastPresent = std::chrono::steady_clock::now();
		}
		if (diagOn) diagCapMs = DiagTiming::NowMs() - diagCap0;
	}

	RuntimeOffsets::EnsureAll();
	// #region agent log — H13/H14: Unity deltaTime snapshot before game DLL ticks
	SpeedHack::LogTimingProbe("present_post_offsets");
	// #endregion
	GameState::Tick();       // resolves AppMgr/WorldMgr/LocalPtr — must be first
	HwidCapture::Tick();     // one-shot per session — calls Deca's DeviceIdHolder.GetDeviceId once IL2CPP is up, writes hwid.txt
	LocalPlayer::Tick();     // reads stats from GameState::GetLocalPtr()
	// NoclipHook installs from FeatureRuntime::ApplyOverrides (below), and only
	// while player noclip is enabled — the unconditional per-frame call that used
	// to live here re-ran a full IL2CPP metadata walk every frame and froze the game.
	FeatureRuntime::ApplyOverrides(); // unified pipe-driven feature sync
	SkinChanger::Tick();     // writes skin when ptr changes — uses GameState
	// #region agent log
	SpeedHack::LogTimingProbe("pre_apply_timescale");
	// #endregion
	AutoAim::Tick();         // entity dict walk — uses GameState::GetWorldMgr()
	BagLooter::Tick();       // throttled bag scan + ext-goal routing
	BootGate::Tick();        // boot gating loop (runs EnsureAll + audit)

	const float presentFps = ComputePresentFps();
	PublishCameraTelemetry(presentFps);

	static std::once_flag init_flag;
	std::call_once(init_flag, [&]() {
		__this->GetDevice(__uuidof(ID3D11Device), (void**)&DirectX::pDevice);
		DirectX::pDevice->GetImmediateContext(&DirectX::pContext);
		DXGI_SWAP_CHAIN_DESC sd; __this->GetDesc(&sd);
		DirectX::window = sd.OutputWindow;
		InputFocus::SetGameWindow(DirectX::window);   // native input acts only while this window is foreground
		UpdateCachedClientSize();

		ImGui::CreateContext();
		ImGui_ImplWin32_Init(DirectX::window);
		ImGui_ImplDX11_Init(DirectX::pDevice, DirectX::pContext);

		oWndProc = (WNDPROC)SetWindowLongPtr(DirectX::window, GWLP_WNDPROC, (LONG_PTR)dWndProc);
		DirectX::hRenderSemaphore = CreateSemaphore(nullptr, 1, 1, nullptr);
		settings.ImGuiInitialized = true;
		});

	if (WaitForSingleObject(DirectX::hRenderSemaphore, 0) == WAIT_OBJECT_0) {
		if (!pRenderTargetView) {
			ID3D11Texture2D* pBackBuffer = nullptr;
			__this->GetBuffer(0, __uuidof(ID3D11Texture2D), (void**)&pBackBuffer);
			DirectX::pDevice->CreateRenderTargetView(pBackBuffer, nullptr, &pRenderTargetView);
			pBackBuffer->Release();
		}

		ImGui_ImplDX11_NewFrame();
		ImGui_ImplWin32_NewFrame();
		ImGui::NewFrame();

		ImGui::GetIO().MouseDrawCursor = false;
		settings.bShowMenu = false;

		// Run per-frame logic (headless; UI & overlays live in DankRealm.exe egui overlay).
		{
			DiagTiming::Scope diagTestTab(DiagTiming::Render().testTabTick);
			TestTAB::Tick(false);
		}
		VisualsTAB::Tick(false);
		CombatTAB::Tick(false);
		PlayerTAB::Tick(false);

		ChatToast::Render();

		ImGui::Render();
		ImDrawData* drawData = ImGui::GetDrawData();
		if (drawData && drawData->CmdListsCount > 0) {
			DirectX::pContext->OMSetRenderTargets(1, &pRenderTargetView, nullptr);
			ImGui_ImplDX11_RenderDrawData(drawData);
		}
		ReleaseSemaphore(DirectX::hRenderSemaphore, 1, nullptr);
	}
	if (diagOn) {
		DiagTiming::RenderStats& rs = DiagTiming::Render();
		rs.presentBody.Add(DiagTiming::NowMs() - diagT0 - diagCapMs);
		rs.capWait.Add(diagCapMs);
		if (DiagTiming::Due(rs.lastEmitMs)) {
			DiagTiming::Logf("[Diag/Render] presents=%u body avg/max=%.2f/%.2f ms capWait avg=%.2f ms"
				" testTabTick avg/max=%.2f/%.2f worldRefresh n=%u avg/max=%.2f/%.2f ms"
				" tileList=%d scanned=%d kept=%d entities=%d",
				rs.presentBody.n, rs.presentBody.Avg(), rs.presentBody.max, rs.capWait.Avg(),
				rs.testTabTick.Avg(), rs.testTabTick.max,
				rs.worldRefresh.n, rs.worldRefresh.Avg(), rs.worldRefresh.max,
				rs.tileListSize, rs.tileScanned, rs.tilesKept, rs.entities);
			rs.presentBody.Reset(); rs.capWait.Reset(); rs.testTabTick.Reset(); rs.worldRefresh.Reset();
		}
	}
	return oPresent(__this, SyncInterval, Flags);
}

void DirectX::Shutdown() {
	g_unloading = true;

	if (DirectX::hRenderSemaphore) {
		WaitForSingleObject(DirectX::hRenderSemaphore, 5000);

		if (oWndProc && DirectX::window)
			SetWindowLongPtr(DirectX::window, GWLP_WNDPROC, (LONG_PTR)oWndProc);
		oWndProc = nullptr;

		if (mouseCache.hasCached)
			DirectX::ApplyMouseState(mouseCache.wasVisible, mouseCache.wasLockState);

		settings.ImGuiInitialized = false;
		ImGui_ImplDX11_Shutdown();
		ImGui_ImplWin32_Shutdown();
		ImGui::DestroyContext();

		if (pRenderTargetView) { pRenderTargetView->Release(); pRenderTargetView = nullptr; }
		if (DirectX::pContext)  { DirectX::pContext->Release();  DirectX::pContext = nullptr; }
		if (DirectX::pDevice)   { DirectX::pDevice->Release();   DirectX::pDevice = nullptr; }

		CloseHandle(DirectX::hRenderSemaphore);
		DirectX::hRenderSemaphore = nullptr;
	}

	DirectX::window = nullptr;
}

void DirectX::CacheCurrentMouseState()
{
	Resolver::Protection::safe_call([&]() {
		Il2CppClass* cursorClass = Resolver::FindClass("UnityEngine", "Cursor");
		if (!cursorClass) return;

		const MethodInfo* getVis = il2cpp_class_get_method_from_name(cursorClass, "get_visible", 0);
		const MethodInfo* getLock = il2cpp_class_get_method_from_name(cursorClass, "get_lockState", 0);

		if (getVis && getLock) {
			Il2CppObject* visObj = il2cpp_runtime_invoke(getVis, nullptr, nullptr, nullptr);
			Il2CppObject* lockObj = il2cpp_runtime_invoke(getLock, nullptr, nullptr, nullptr);

			if (visObj) mouseCache.wasVisible = *static_cast<bool*>(il2cpp_object_unbox(visObj));
			if (lockObj) mouseCache.wasLockState = *static_cast<int*>(il2cpp_object_unbox(lockObj));

			mouseCache.hasCached = true;
		}
		});
}

void DirectX::ApplyMouseState(bool visible, int lockState)
{
	Resolver::Protection::safe_call([&]() {
		Il2CppClass* cursorClass = Resolver::FindClass("UnityEngine", "Cursor");
		if (!cursorClass) return;

		const MethodInfo* setVis = il2cpp_class_get_method_from_name(cursorClass, "set_visible", 1);

		const MethodInfo* setLock = il2cpp_class_get_method_from_name(cursorClass, "set_lockState", 1);

		if (setVis && setLock) {
			void* pVis[] = { &visible };
			void* pLock[] = { &lockState };

			il2cpp_runtime_invoke(setLock, nullptr, pLock, nullptr);
			il2cpp_runtime_invoke(setVis, nullptr, pVis, nullptr);
		}
		});
}

