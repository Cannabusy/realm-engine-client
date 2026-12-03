# DankRealm Anti-Fail FMEA Matrix

This matrix defines detection, automated recovery, verification, and Safe Mode escalation across all unattended subsystems (`overseer.rs` + `proxy.rs` + `ipc_bridge.rs`).

| Failure Mode | Detection | Automated Recovery | Verification | Escalation (3-Strike Tripwire) |
| :--- | :--- | :--- | :--- | :--- |
| **Pipe death / DLL crash** | Named-pipe EOF or heartbeat timeout | Re-attach pipe & replay `last_sent_features` snapshot (`main.rs`) | Rehydrated feature count matches snapshot | `SafeMode` after 3 strikes |
| **Game crash / hang** | Process monitor exit or `MapInfo` stall | Bounded relaunch + re-hook (`game_hooker.rs`) | `Il2CppResolver` unresolved count == 0 | `SafeMode` + log |
| **Packet schema drift** | `UNKNOWN_PACKET_ID` spike (`unknown_packets.log`) | Disable affected packet rewrites; preserve `ESCAPE` | `perf_smoke` / packet ID audit | `SafeMode` + alert |
| **Stash / Vault desync** | Deposit readback mismatch or `LootTransactionGate` `k=2` timeout | Demote bag/chest 5s, resync mirror from server `UPDATE` | Server-authored slot matches expected item | `SafeMode` on 3 `vault_desync` strikes |
| **Trade lockup** | `ConnectionPhase::Trade` watchdog (`TRADE_GUARD_MS`) | Block premature `ACCEPTTRADE`, return phase on `TRADEDONE` | `current_connection_phase() != Trade` | `SafeMode` + cancel |
| **Stuck navigation** | Displacement `< eps` while `walkTargetActive` | Re-path A* -> sidestep -> `/recon` / Nexus fallback | Destination reached or `Nexus` entered | `SafeMode` |
| **RTT spike / Lag** | `last_rtt_ms_opt()` > ceiling or 30s expiry | Widen JIT Eat horizon (`floor_ms`), slow `LootTransactionGate` | `RTT EMA` returns within bounds | Nexus escape |
| **Unresolved IL2CPP classes** | `BridgeMessage::UnresolvedClasses` | Downgrade affected DLL features; keep proxy survival active | `unresolvedClasses.isEmpty()` | `SafeMode` |
