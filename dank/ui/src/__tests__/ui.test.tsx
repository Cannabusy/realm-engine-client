import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import "@testing-library/jest-dom/vitest";

const mockInvoke = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: any[]) => mockInvoke(...args),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

import { resolveScriptCapabilities } from "../scriptConfig";
import { TopBar, Sidebar, AccountsTab, ScriptsTab, HomeTab } from "../App";
import { PLUGIN_DEFINITIONS } from "../plugins";

describe("scriptConfig capabilities", () => {
  it("tailors Dead Church Farmer to biome patrol without Equipment or Run Order tabs", () => {
    const caps = resolveScriptCapabilities("dead-church-farmer", "Dead Church Farmer");
    expect(caps.supportsEquipment).toBe(false);
    expect(caps.supportsRunOrder).toBe(false);
    expect(caps.tabs.map((t) => t.id)).toEqual(["main", "looting"]);
    expect(caps.addons.map((a) => a.id)).toContain("shady-sect-leader");
  });

  it("tailors Lost Halls Cultist Hideout Farmer without wing selector or Run Order", () => {
    const caps = resolveScriptCapabilities("lost-halls-cult-farmer", "[WIP] Lost Halls to Cultist Hideout Farmer");
    expect(caps.supportsEquipment).toBe(false);
    expect(caps.supportsRunOrder).toBe(false);
    const mainKeys = caps.tabs[0].groups.flatMap((g) => g.fields.map((f) => f.key));
    expect(mainKeys).not.toContain("lhRoute");
    expect(mainKeys).toContain("waitForGroup");
  });
});

describe("TopBar ping formatting", () => {
  it("renders rttMs, p50Us, and pps badge", () => {
    render(
      <TopBar
        status={{ dllConnected: true, dllInjected: true, gameRunning: true, gamePid: 1234, metadataStatus: "resolved", pluginsStatus: "loaded" }}
        onLaunch={() => {}}
        realmHeroesLeft={null}
        pingStats={{ rttMs: 24, p50Us: 120, pps: 64 }}
      />,
    );
    expect(screen.getByText(/24ms/)).toBeInTheDocument();
    expect(screen.getByText(/120µs/)).toBeInTheDocument();
    expect(screen.getByText(/64\/s/)).toBeInTheDocument();
  });
});

describe("AccountsTab stash & vault rendering", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "list_managed_accounts") return [];
      if (cmd === "get_daily_login_history") return [];
      if (cmd === "get_stash_cache") {
        return [
          {
            name: "UndeadKilo",
            className: "Ninja",
            level: 20,
            fame: 1760,
            stars: 40,
            mapName: "Vault",
            hp: 700,
            maxHp: 700,
            mp: 250,
            maxMp: 250,
            atk: 50,
            def: 25,
            spd: 60,
            dex: 60,
            vit: 40,
            wis: 40,
            equipment: [[2750, "Muramasa SB"]],
            inventory: [[2594, "Health Potion"]],
            backpack: [],
            vaultChests: [[[2750, "Muramasa SB"], [-1, ""]]],
            vaultChestDetails: [
              { entityId: 101, slots: [[2750, "Muramasa SB"], [-1, ""]], lastSeenMs: 1700000000000, liveVerified: false },
            ],
            freeInvSlots: 7,
            vaultFreeSlots: 1,
            vaultTotalSlots: 2,
            updatedAtMs: 1700000000000,
          },
        ];
      }
      return null;
    });
  });

  it("renders Vault Peeker Totals sprite badges and Per Account vault chest", async () => {
    render(<AccountsTab gameData={null} />);
    await waitFor(() => expect(screen.getByText(/Vault Peeker \(1\)/)).toBeInTheDocument());
    fireEvent.click(screen.getByText(/Vault Peeker \(1\)/));
    await waitFor(() => expect(screen.getByText("×2")).toBeInTheDocument());
    fireEvent.click(screen.getByText(/Per Account \(1\)/));
    await waitFor(() => expect(screen.getByText("UndeadKilo")).toBeInTheDocument());
    fireEvent.click(screen.getByText("UndeadKilo"));
    await waitFor(() => expect(screen.getByText("#101")).toBeInTheDocument());
    expect(screen.getByText(/live-verify/)).toBeInTheDocument();
  });
});

describe("ScriptsTab delete confirmation", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "list_script_packages") {
        return [
          {
            id: "dead-church-farmer",
            name: "Dead Church Farmer",
            developer: "Realm Engine",
            version: "1.0.0",
            entry: "dead-church-farmer/index.mjs",
            isPackage: true,
            files: ["dead-church-farmer/index.mjs"],
          },
        ];
      }
      if (cmd === "read_local_script") return "// test";
      if (cmd === "delete_script_package") return null;
      return null;
    });
  });

  it("opens confirmation modal and invokes delete_script_package", async () => {
    render(
      <ScriptsTab
        scriptsDir=""
        setScriptsDir={() => {}}
        selectedScript={null}
        setSelectedScript={() => {}}
        scriptRunning={false}
        scriptStatus=""
        scriptLogs={[]}
        scriptSafety={{ guardHpPct: 35, stopOnNexus: true, enforceSafeWalk: true }}
        setScriptSafety={() => {}}
        onRunScript={() => {}}
        onStopScript={() => {}}
        gameData={null}
      />,
    );
    await waitFor(() => expect(screen.getByTitle("Delete script")).toBeInTheDocument());
    fireEvent.click(screen.getByTitle("Delete script"));
    expect(screen.getByText("Delete Script?")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith("delete_script_package", {
        name: "dead-church-farmer",
        dir: null,
      }),
    );
  });
});

describe("HomeTab modular plugin gating", () => {
  it("hides CHARACTER, SCRIPT, and YOUR ACCOUNTS when their plugins are disabled", () => {
    const gatedPlugins = PLUGIN_DEFINITIONS.map((p) =>
      p.id === "character-tracker" || p.id === "account-manager" || p.id === "auto-scripts"
        ? { ...p, enabled: false }
        : p,
    );
    render(
      <HomeTab
        updater={{ status: "idle", build: "1.0", lastChecked: "", lastUpdated: "" }}
        accounts={[]}
        gameData={null}
        portals={[]}
        realmDeck={[]}
        marketDeals={[]}
        callouts={[]}
        autoTpEnabled={false}
        setAutoTpEnabled={() => {}}
        autoTpFilter=""
        setAutoTpFilter={() => {}}
        selectedScript={null}
        scriptRunning={false}
        onRunScript={() => {}}
        onStopScript={() => {}}
        onOpenScripts={() => {}}
        whiteBagCount={0}
        soulboundDmg={null}
        realmAlert={null}
        lootNotifs={[]}
        bossPhaseAlert={null}
        realmTimeline={[]}
        tinkererPots={{}}
        autoCallPortals={false}
        setAutoCallPortals={() => {}}
        plugins={gatedPlugins}
        favorites={new Set()}
        onTogglePlugin={() => {}}
        defaultServer="0"
        onChangeDefaultServer={() => {}}
      />,
    );
    expect(screen.queryByText("CHARACTER")).not.toBeInTheDocument();
    expect(screen.queryByText("YOUR ACCOUNTS")).not.toBeInTheDocument();
    expect(screen.queryByText("SCRIPT")).not.toBeInTheDocument();
    expect(screen.queryByText(/DUNGEON CALLOUTS/i)).not.toBeInTheDocument();
    expect(screen.getByText("PROXY COMMANDS")).toBeInTheDocument();
  });

  it("hides Accounts and Scripts sidebar tabs when their plugins are disabled", () => {
    render(<Sidebar active="home" onSelect={() => {}} showAccounts={false} showScripts={false} />);
    expect(screen.queryByTitle("Accounts")).not.toBeInTheDocument();
    expect(screen.queryByTitle("Scripts")).not.toBeInTheDocument();
    expect(screen.getByTitle("Home")).toBeInTheDocument();
    expect(screen.getByTitle("Plugins")).toBeInTheDocument();
    expect(screen.getByTitle("Settings")).toBeInTheDocument();
  });
});
