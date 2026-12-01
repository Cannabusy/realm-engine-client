#include "pch-il2cpp.h"
#include "game/actions/ItemUse.h"
#include "Il2CppHook.h"
#include "Il2CppResolver.h"
#include "LocalPlayer.h"
#include "core/runtime/MemRead.h"
#include "core/runtime/RuntimeOffsets.h"
#include "core/logging/DbgFileLog.h"

#include <atomic>
#include <cstdint>
#include <cstdio>
#include <string>

namespace Game { namespace ItemUse {
namespace {

// Hotkey path (lean default).
using UseInvByHotkeyFn = void(__fastcall*)(void* eqMgr, int32_t hotkey, void* methodInfo);
using OnQuickslotHotkeyFn = void(__fastcall*)(void* eqMgr, int32_t quickIdx, void* methodInfo);
// Targeted path: first arg after eqMgr is ObjectProperties* (LKHPPBEGNOM*), NOT LocalPlayer*.
struct Vec2 { float x; float y; };
using UseInvItemFn = bool(__fastcall*)(
    void* eqMgr, void* objProps, int32_t slot, int32_t kind,
    Vec2 pos, bool a, bool b, void* methodInfo);
using UseQuickslotFn = void(__fastcall*)(
    void* eqMgr, void* objProps, int32_t slot, int32_t kind, bool flag, void* methodInfo);

UseInvByHotkeyFn    s_fnHotkey      = nullptr;
OnQuickslotHotkeyFn s_fnQuickHotkey = nullptr;
UseInvItemFn        s_fnTargeted    = nullptr;
UseQuickslotFn      s_fnQuickItem   = nullptr;
const MethodInfo*   s_miHotkey      = nullptr;
const MethodInfo*   s_miQuickHotkey = nullptr;
const MethodInfo*   s_miTargeted    = nullptr;
const MethodInfo*   s_miQuickItem   = nullptr;
uint32_t            s_offInvSlots   = 0;
uint32_t            s_offQuickSlots = 0;
bool                s_resolved      = false;

using GetAccumulateAbilityFn = bool(__fastcall*)(void* inputMgr, void* methodInfo);
GetAccumulateAbilityFn s_origGetAccumAbilityPressed = nullptr;
std::atomic<bool>      s_pulseAbility{ false };
bool                   s_abilityHookInstalled = false;

bool __fastcall HookGetAccumAbilityPressed(void* inputMgr, void* methodInfo)
{
    if (s_pulseAbility.exchange(false, std::memory_order_acq_rel)) {
        return true;
    }
    return s_origGetAccumAbilityPressed ? s_origGetAccumAbilityPressed(inputMgr, methodInfo) : false;
}

static std::string DescribeMethodSig(const MethodInfo* mi)
{
    if (!mi) return "<null>";
    std::string out;
    const Il2CppType* ret = il2cpp_method_get_return_type(mi);
    char* retName = ret ? il2cpp_type_get_name(ret) : nullptr;
    out += (retName ? retName : "?");
    out += "(";
    uint32_t cnt = il2cpp_method_get_param_count(mi);
    for (uint32_t i = 0; i < cnt; ++i) {
        if (i > 0) out += ", ";
        const Il2CppType* pt = il2cpp_method_get_param(mi, i);
        char* pn = pt ? il2cpp_type_get_name(pt) : nullptr;
        out += (pn ? pn : "?");
    }
    out += ")";
    return out;
}

void ResolveOnce()
{
    if (s_resolved) return;

    // Try real class name first, fall back to BeeByte-obfuscated name.
    const MethodInfo* miHk = Il2CppHook::ResolveMethodCached(
        "EquipmentManager", "UseInventoryItemByHotkey", 1,
        false, "DecaGames.RotMG.Managers.Equipment");
    if (!miHk) miHk = Il2CppHook::ResolveMethodCached(
        "PNBNDBIPENP", "UseInventoryItemByHotkey", 1);
    if (miHk) {
        s_miHotkey = miHk;
        s_fnHotkey = reinterpret_cast<UseInvByHotkeyFn>(miHk->methodPointer);
    }

    const MethodInfo* miUse = Il2CppHook::ResolveMethodCached(
        "EquipmentManager", "UseInventoryItem", 6,
        false, "DecaGames.RotMG.Managers.Equipment");
    if (!miUse) miUse = Il2CppHook::ResolveMethodCached(
        "PNBNDBIPENP", "UseInventoryItem", 6);
    if (miUse) {
        s_miTargeted = miUse;
        s_fnTargeted = reinterpret_cast<UseInvItemFn>(miUse->methodPointer);
    }

    const MethodInfo* miQuick = Il2CppHook::ResolveMethodCached(
        "EquipmentManager", "UseQuickslotItem", 4,
        false, "DecaGames.RotMG.Managers.Equipment");
    if (miQuick) {
        s_miQuickItem = miQuick;
        s_fnQuickItem = reinterpret_cast<UseQuickslotFn>(miQuick->methodPointer);
    }

    const MethodInfo* miQuickHk = Il2CppHook::ResolveMethodCached(
        "EquipmentManager", "OnQuickslotHotkeyPressedHandler", 1,
        false, "DecaGames.RotMG.Managers.Equipment");
    if (miQuickHk) {
        s_miQuickHotkey = miQuickHk;
        s_fnQuickHotkey = reinterpret_cast<OnQuickslotHotkeyFn>(miQuickHk->methodPointer);
    }

    if (s_offInvSlots == 0 || s_offQuickSlots == 0) {
        Resolver::Protection::safe_call([&]() {
            Il2CppClass* emCls = Resolver::GetClass("DecaGames.RotMG.Managers.Equipment", "EquipmentManager");
            if (!emCls) return;
            if (FieldInfo* fi = il2cpp_class_get_field_from_name(emCls, "inventorySlots"))
                s_offInvSlots = static_cast<uint32_t>(il2cpp_field_get_offset(fi));
            if (FieldInfo* fi = il2cpp_class_get_field_from_name(emCls, "quickSlots"))
                s_offQuickSlots = static_cast<uint32_t>(il2cpp_field_get_offset(fi));
        });
    }

    if (!s_abilityHookInstalled) {
        const MethodInfo* miAccum = Il2CppHook::ResolveMethodCached(
            "InputManager", "get_AccumulateAbilityPressedThisFrame", 0,
            false, "DecaGames.RotMG.Managers.Options");
        if (miAccum && miAccum->methodPointer) {
            s_abilityHookInstalled = Il2CppHook::InstallMinHook(
                reinterpret_cast<void*>(miAccum->methodPointer),
                reinterpret_cast<void*>(&HookGetAccumAbilityPressed),
                reinterpret_cast<void**>(&s_origGetAccumAbilityPressed),
                "ItemUse.AccumAbilityPressed");
        }
    }

    static bool s_loggedResolve = false;
    if (!s_loggedResolve) {
        s_loggedResolve = true;
        char buf[1024];
        snprintf(buf, sizeof(buf),
            "[ItemUse] ResolveOnce: hk=%p %s | use=%p %s | quick=%p %s | quickHk=%p %s | accumHook=%d offs eq=0x%X inv=0x%X quick=0x%X",
            miHk ? miHk->methodPointer : nullptr, DescribeMethodSig(miHk).c_str(),
            miUse ? miUse->methodPointer : nullptr, DescribeMethodSig(miUse).c_str(),
            miQuick ? miQuick->methodPointer : nullptr, DescribeMethodSig(miQuick).c_str(),
            miQuickHk ? miQuickHk->methodPointer : nullptr, DescribeMethodSig(miQuickHk).c_str(),
            s_abilityHookInstalled ? 1 : 0,
            RuntimeOffsets::EM_EquipSlots, s_offInvSlots, s_offQuickSlots);
        DbgFileLogWrite(buf);
    }

    // Resolved when we have AT LEAST the hotkey path. Targeted path is
    // optional — if its method-info isn't found consumers fall back to
    // hotkey-only. The eq-mgr pointer comes from the self-healing registry
    // (RuntimeOffsets::PlayerEquipMgr) and is re-read per call.
    if (s_fnHotkey) s_resolved = true;
}

// Local player + EquipmentManager pointer, re-read per call (both can go
// stale across world transitions). Either output may be null on failure.
void ReadPlayerAndEqMgr(void*& outLp, void*& outEqMgr)
{
    outLp    = LocalPlayer::GetPtr();
    outEqMgr = nullptr;
    if (!outLp) return;
    outEqMgr = Mem::ReadPtr(outLp, RuntimeOffsets::PlayerEquipMgr);
}

void* ReadSlotObjProps(void* eqMgr, int slot, int32_t* outObjType = nullptr)
{
    if (outObjType) *outObjType = 0;
    if (!eqMgr || !Mem::AddrOk(eqMgr)) return nullptr;
    uint32_t arrOff = 0;
    int idx = -1;
    if (slot >= 0 && slot < 4) {
        arrOff = RuntimeOffsets::EM_EquipSlots;
        idx = slot;
    } else if (slot >= 4 && slot < 28) {
        arrOff = s_offInvSlots;
        idx = slot - 4;
    } else if (slot >= 1000000 && slot < 1000003) {
        arrOff = s_offQuickSlots;
        idx = slot - 1000000;
    }
    if (arrOff == 0 || idx < 0) return nullptr;

    void* objProps = nullptr;
    Resolver::Protection::safe_call([&]() {
        void* arr = Mem::ReadPtr(eqMgr, arrOff);
        if (!Mem::AddrOk(arr)) return;
        const size_t lenU = il2cpp_array_length(reinterpret_cast<Il2CppArray*>(arr));
        if (static_cast<size_t>(idx) >= lenU) return;
        void* itemSlot = GET_ARRAY_ELEMENT(arr, idx);
        if (!Mem::AddrOk(itemSlot)) return;
        objProps = Mem::ReadPtr(itemSlot, RuntimeOffsets::Item_ObjProps);
        if (outObjType) *outObjType = Mem::ReadOr<int32_t>(itemSlot, RuntimeOffsets::Item_ObjType, 0);
    });
    return objProps;
}

} // namespace

bool Ready()
{
    ResolveOnce();
    if (!s_fnHotkey) return false;
    void* lp = nullptr; void* eqMgr = nullptr;
    ReadPlayerAndEqMgr(lp, eqMgr);
    return eqMgr != nullptr;
}

bool UseByHotkey(int hotkey)
{
    ResolveOnce();
    if (!s_fnHotkey) return false;
    void* lp = nullptr; void* eqMgr = nullptr;
    ReadPlayerAndEqMgr(lp, eqMgr);
    if (!eqMgr) return false;
    Resolver::Protection::safe_call([&]() {
        s_fnHotkey(eqMgr, hotkey, const_cast<MethodInfo*>(s_miHotkey));
    });
    return true;
}

bool TargetedAvailable()
{
    ResolveOnce();
    return s_fnTargeted != nullptr;
}

bool UseTargeted(int slot, float x, float y)
{
    ResolveOnce();
    void* lp = nullptr; void* eqMgr = nullptr;
    ReadPlayerAndEqMgr(lp, eqMgr);
    if (!lp || !eqMgr) {
        static int s_failCount = 0;
        if (s_failCount < 5) {
            ++s_failCount;
            char buf[256];
            snprintf(buf, sizeof(buf),
                "[ItemUse] UseTargeted SKIP slot=%d lp=%p eqMgr=%p off=0x%X",
                slot, lp, eqMgr, RuntimeOffsets::PlayerEquipMgr);
            DbgFileLogWrite(buf);
        }
        return false;
    }

    // Quickslots (1000000..1000002): call UseQuickslotItem(objProps, slot, objType, false).
    if (slot >= 1000000 && slot <= 1000002) {
        int32_t objType = 0;
        void* objProps = ReadSlotObjProps(eqMgr, slot, &objType);
        if (!s_fnQuickItem || !Mem::AddrOk(objProps)) return false;
        const bool quickSeh = Resolver::Protection::safe_call([&]() {
            s_fnQuickItem(eqMgr, objProps, slot, objType, false, const_cast<MethodInfo*>(s_miQuickItem));
        });
        return quickSeh;
    }

    // Ability slot (1): pulse InputManager.get_AccumulateAbilityPressedThisFrame()
    // so the game's native ability pipeline handles it regardless of keybinds.
    if (slot == 1 && s_abilityHookInstalled) {
        s_pulseAbility.store(true, std::memory_order_release);
        static int s_abCount = 0;
        if (s_abCount < 10) {
            ++s_abCount;
            char buf[192];
            snprintf(buf, sizeof(buf), "[ItemUse] Ability pulse queued (%.2f,%.2f)", x, y);
            DbgFileLogWrite(buf);
        }
        return true;
    }

    if (!s_fnTargeted) return false;

    int32_t objType = 0;
    (void)ReadSlotObjProps(eqMgr, slot, &objType);

    const Vec2 target{ x, y };
    bool ret = false;
    int usedKind = (objType > 0) ? objType : 0;
    bool usedA = false, usedB = false;
    bool sehOk = Resolver::Protection::safe_call([&]() {
        ret = s_fnTargeted(eqMgr, lp, slot, usedKind, target, false, false, const_cast<MethodInfo*>(s_miTargeted));
    });
    if ((!sehOk || !ret) && slot == 1 && objType > 0) {
        const bool combos[3][2] = { {true, false}, {false, true}, {true, true} };
        for (const auto& c : combos) {
            sehOk = Resolver::Protection::safe_call([&]() {
                ret = s_fnTargeted(eqMgr, lp, slot, objType, target, c[0], c[1], const_cast<MethodInfo*>(s_miTargeted));
            });
            if (sehOk && ret) {
                usedA = c[0];
                usedB = c[1];
                break;
            }
        }
    }
    static int s_callCount = 0;
    if (s_callCount < 15) {
        ++s_callCount;
        char buf[256];
        snprintf(buf, sizeof(buf),
            "[ItemUse] UseTargeted lp=%p slot=%d kind=%d flags=(%d,%d) (%.2f,%.2f) eqMgr=%p seh=%d ret=%d",
            lp, slot, usedKind, usedA ? 1 : 0, usedB ? 1 : 0, x, y, eqMgr, sehOk ? 1 : 0, ret ? 1 : 0);
        DbgFileLogWrite(buf);
    }
    return ret;
}

}} // namespace Game::ItemUse
