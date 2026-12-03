export type ScriptFieldType = "select" | "number" | "checkbox" | "radio" | "text";

export interface ScriptConfigField {
  key: string;
  label: string;
  type: ScriptFieldType;
  defaultValue: any;
  options?: string[];
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
  hint?: string;
  inlineWithPrev?: boolean;
}

export interface ScriptConfigGroup {
  title: string;
  note?: string;
  fields: ScriptConfigField[];
}

export interface ScriptConfigTabDef {
  id: string;
  label: string;
  groups: ScriptConfigGroup[];
}

export interface ScriptAddonDef {
  id: string;
  name: string;
  description: string;
  defaultEnabled: boolean;
}

export interface ScriptCapabilities {
  tabs: ScriptConfigTabDef[];
  supportsEquipment: boolean;
  supportsRunOrder: boolean;
  addons: ScriptAddonDef[];
}

export interface StopBreakConfig {
  stopOnNexus: boolean;
  stopOnLowHp: boolean;
  lowHpPct: number;
  stopAfterEnabled: boolean;
  stopAfterAmount: number;
  stopAfterUnit: "Minutes" | "Runs" | "Fame";
  onStopAction: "Do Nothing" | "Stay in Nexus" | "Go to Vault" | "Close Client";
  breakEnabled: boolean;
  breakAfterRuns: number;
  breakMinMinutes: number;
  breakMaxMinutes: number;
}

export interface EquipmentPreset {
  name: string;
  slots: [number, number, number, number];
  swapouts: [number, number, number, number];
}

export interface ScriptConfigState {
  values: Record<string, any>;
  addons: Record<string, boolean>;
  runOrder: string[];
  equipment: [number, number, number, number];
  swapouts: [number, number, number, number];
  equipmentPresets: EquipmentPreset[];
  activeEquipmentPreset: string;
  stopBreak: StopBreakConfig;
  profiles: Record<string, {
    values: Record<string, any>;
    addons?: Record<string, boolean>;
    runOrder: string[];
    stopBreak: StopBreakConfig;
  }>;
}

export interface RotmgTaskItem {
  id: string;
  name: string;
  category: "Realm" | "Godlands" | "Endgame" | "Event";
  tag: string;
}

export const ROTMG_RUN_TASKS: RotmgTaskItem[] = [
  { id: "realm-clear", name: "Realm Clearing (Quest Bosses)", category: "Realm", tag: "Realm" },
  { id: "oryx-castle", name: "Oryx's Castle / O2", category: "Endgame", tag: "O2" },
  { id: "oryx-sanctuary", name: "Oryx's Sanctuary (O3)", category: "Endgame", tag: "O3" },
  { id: "lost-halls", name: "Lost Halls (Marble Colossus)", category: "Endgame", tag: "LH" },
  { id: "cultist-hideout", name: "Cultist Hideout", category: "Endgame", tag: "Cult" },
  { id: "the-void", name: "The Void", category: "Endgame", tag: "Void" },
  { id: "dead-church", name: "Dead Church", category: "Godlands", tag: "Church" },
  { id: "sprite-world", name: "Sprite World", category: "Godlands", tag: "Dex" },
  { id: "snake-pit", name: "Snake Pit", category: "Godlands", tag: "Spd" },
  { id: "undead-lair", name: "Undead Lair", category: "Godlands", tag: "Wis" },
  { id: "abyss-of-demons", name: "Abyss of Demons", category: "Godlands", tag: "Vit" },
  { id: "toxic-sewers", name: "Toxic Sewers", category: "Godlands", tag: "Def" },
  { id: "puppet-masters", name: "Puppet Master's Theatre", category: "Godlands", tag: "Atk" },
  { id: "mad-lab", name: "Mad Lab", category: "Godlands", tag: "Wis/Def" },
  { id: "fungal-cavern", name: "Fungal Cavern", category: "Endgame", tag: "Fungal" },
  { id: "crystal-cavern", name: "Crystal Cavern", category: "Endgame", tag: "Crystal" },
  { id: "the-nest", name: "The Nest", category: "Endgame", tag: "Nest" },
  { id: "shatters", name: "The Shatters", category: "Endgame", tag: "Shatts" },
  { id: "kogbold", name: "Kogbold Steamworks", category: "Endgame", tag: "Kog" },
  { id: "moonlight-village", name: "Moonlight Village", category: "Endgame", tag: "MV" },
];

export const DEFAULT_STOP_BREAK: StopBreakConfig = {
  stopOnNexus: true,
  stopOnLowHp: true,
  lowHpPct: 35,
  stopAfterEnabled: false,
  stopAfterAmount: 50,
  stopAfterUnit: "Minutes",
  onStopAction: "Stay in Nexus",
  breakEnabled: false,
  breakAfterRuns: 5,
  breakMinMinutes: 2,
  breakMaxMinutes: 6,
};

const REALM_LOOT_TAB: ScriptConfigTabDef = {
  id: "looting",
  label: "Looting",
  groups: [
    {
      title: "Bag & Item Priority",
      fields: [
        { key: "lootRadius", label: "Loot scan radius", type: "number", defaultValue: 24, min: 4, max: 32, unit: "tiles" },
        { key: "bagSettleMs", label: "Bag settle delay", type: "number", defaultValue: 750, min: 250, max: 2500, step: 50, unit: "ms" },
        { key: "lootStatPots", label: "Auto-pickup Stat Pots", type: "checkbox", defaultValue: true },
        { key: "lootUtSt", label: "Auto-pickup UTs & STs", type: "checkbox", defaultValue: true },
        { key: "autoEquipUpgrades", label: "Auto-equip strict tier upgrades", type: "checkbox", defaultValue: false },
      ],
    },
  ],
};

export function resolveScriptCapabilities(scriptId: string, scriptName: string, manifestSchema?: any): ScriptCapabilities {
  if (manifestSchema && Array.isArray(manifestSchema.tabs) && manifestSchema.tabs.length > 0) {
    return {
      tabs: manifestSchema.tabs as ScriptConfigTabDef[],
      supportsEquipment: Boolean(manifestSchema.supportsEquipment),
      supportsRunOrder: Boolean(manifestSchema.supportsRunOrder),
      addons: Array.isArray(manifestSchema.addons) ? manifestSchema.addons : [],
    };
  }

  const hay = `${scriptId} ${scriptName}`.toLowerCase();

  // 1. Dead Church Farmer (dead-church-farmer/index.mjs)
  if (hay.includes("church")) {
    return {
      supportsEquipment: false,
      supportsRunOrder: false,
      addons: [
        { id: "white-bag-priority", name: "White Bag Priority", description: "Interrupt patrol immediately for White/Orange bags.", defaultEnabled: true },
        { id: "shady-sect-leader", name: "Shady Sect Leader Quests", description: "Interrupt biome patrol when a Shady Sect Leader quest spawns.", defaultEnabled: true },
      ],
      tabs: [
        {
          id: "main",
          label: "Main",
          groups: [
            {
              title: "Dead Church Biome Patrol",
              note: "Patrols Dead Church biome cells; only Shady Sect Leader quests interrupt patrol.",
              fields: [
                { key: "useBeacons", label: "Use Realm teleport beacons", type: "checkbox", defaultValue: true },
                { key: "targetRadius", label: "Combat acquire radius", type: "number", defaultValue: 8, min: 3, max: 16, unit: "tiles" },
                { key: "enforceSafeWalk", label: "Enforce A* SafeWalk", type: "checkbox", defaultValue: true },
              ],
            },
          ],
        },
        REALM_LOOT_TAB,
      ],
    };
  }

  // 2. Lost Halls Cultist Hideout Farmer (lost-halls-cult-farmer/index.mjs)
  if (hay.includes("cult")) {
    return {
      supportsEquipment: false,
      supportsRunOrder: false,
      addons: [
        { id: "auto-dodge", name: "Unified Dodge Override", description: "Keep Unified Dodge enabled during Lost Halls clear.", defaultEnabled: true },
      ],
      tabs: [
        {
          id: "main",
          label: "Main",
          groups: [
            {
              title: "Cultist Hideout",
              note: "Routes Lost Halls -> Cultist Hideout with group positioning.",
              fields: [
                { key: "waitForGroup", label: "Stay with main group / RL", type: "checkbox", defaultValue: true },
                { key: "followTarget", label: "Follow IGN (optional)", type: "text", defaultValue: "" },
                { key: "leachDistance", label: "Max group leash", type: "number", defaultValue: 7, min: 2, max: 18, unit: "tiles" },
                { key: "enforceSafeWalk", label: "Enforce A* SafeWalk", type: "checkbox", defaultValue: true },
              ],
            },
          ],
        },
        REALM_LOOT_TAB,
      ],
    };
  }

  // 3. Lost Halls Void Farmer (lost-halls-void-farmer/index.mjs)
  if (hay.includes("void") || hay.includes("lost-halls") || hay.includes("lost halls")) {
    return {
      supportsEquipment: false,
      supportsRunOrder: false,
      addons: [
        { id: "mbc-group-pos", name: "MBC Group Positioning", description: "Use MBC group anchor positioning during Marble Colossus & Void.", defaultEnabled: true },
        { id: "auto-dodge", name: "Unified Dodge Override", description: "Keep Unified Dodge enabled during Lost Halls & Void.", defaultEnabled: true },
      ],
      tabs: [
        {
          id: "main",
          label: "Main",
          groups: [
            {
              title: "The Void (MBC)",
              note: "Routes Lost Halls -> Marble Colossus -> The Void.",
              fields: [
                { key: "waitForGroup", label: "Stay with main group / RL", type: "checkbox", defaultValue: true },
                { key: "followTarget", label: "Follow IGN (optional)", type: "text", defaultValue: "" },
                { key: "leachDistance", label: "Max group leash", type: "number", defaultValue: 7, min: 2, max: 18, unit: "tiles" },
                { key: "enforceSafeWalk", label: "Enforce A* SafeWalk", type: "checkbox", defaultValue: true },
              ],
            },
          ],
        },
        REALM_LOOT_TAB,
      ],
    };
  }

  // 4. Realm Farmer (farmer/index.mjs)
  if (hay.includes("farmer") || hay.includes("realm")) {
    return {
      supportsEquipment: false,
      supportsRunOrder: false,
      addons: [
        { id: "oryx-runner", name: "Oryx's Castle Runner", description: "Automatically continue into Oryx's Castle when Realm closes.", defaultEnabled: true },
        { id: "clear-boss-adds", name: "Clear Boss Adds", description: "Kill Lich Phylactery Bearers & Ghost King adds before boss.", defaultEnabled: true },
      ],
      tabs: [
        {
          id: "main",
          label: "Main",
          groups: [
            {
              title: "Realm & Questing",
              fields: [
                { key: "enterRealmFromNexus", label: "Auto-enter open Realm from Nexus", type: "checkbox", defaultValue: true },
                { key: "useBeacons", label: "Teleport via Realm beacons", type: "checkbox", defaultValue: true },
                { key: "targetRadius", label: "Combat acquire radius", type: "number", defaultValue: 8, min: 3, max: 16, unit: "tiles" },
                { key: "enforceSafeWalk", label: "Enforce A* SafeWalk", type: "checkbox", defaultValue: true },
              ],
            },
          ],
        },
        REALM_LOOT_TAB,
      ],
    };
  }

  // 5. Generic / User Custom Script
  return {
    supportsEquipment: false,
    supportsRunOrder: false,
    addons: [],
    tabs: [
      {
        id: "main",
        label: "Main",
        groups: [
          {
            title: "Script Runtime",
            fields: [
              { key: "enforceSafeWalk", label: "Enforce A* SafeWalk", type: "checkbox", defaultValue: true },
              { key: "loopDelayMs", label: "Tick cadence", type: "number", defaultValue: 100, min: 50, max: 2000, step: 50, unit: "ms" },
              { key: "followIgn", label: "Follow player IGN (optional)", type: "text", defaultValue: "" },
            ],
          },
        ],
      },
    ],
  };
}

export function resolveScriptTabs(scriptId: string, scriptName: string, manifestSchema?: any): ScriptConfigTabDef[] {
  return resolveScriptCapabilities(scriptId, scriptName, manifestSchema).tabs;
}

export function buildDefaultScriptConfig(tabs: ScriptConfigTabDef[], addons: ScriptAddonDef[] = []): ScriptConfigState {
  const values: Record<string, any> = {};
  for (const tab of tabs) {
    for (const grp of tab.groups) {
      for (const f of grp.fields) {
        values[f.key] = f.defaultValue;
      }
    }
  }
  const addonMap: Record<string, boolean> = {};
  for (const a of addons) {
    addonMap[a.id] = a.defaultEnabled;
  }
  return {
    values,
    addons: addonMap,
    runOrder: ["realm-clear"],
    equipment: [-1, -1, -1, -1],
    swapouts: [-1, -1, -1, -1],
    equipmentPresets: [],
    activeEquipmentPreset: "",
    stopBreak: { ...DEFAULT_STOP_BREAK },
    profiles: {},
  };
}

export function loadScriptConfig(scriptId: string, tabs: ScriptConfigTabDef[], addons: ScriptAddonDef[] = []): ScriptConfigState {
  const def = buildDefaultScriptConfig(tabs, addons);
  try {
    const raw = localStorage.getItem(`dank_script_cfg_v1_${scriptId}`);
    if (!raw) return def;
    const parsed = JSON.parse(raw);
    return {
      values: { ...def.values, ...(parsed.values ?? {}) },
      addons: { ...def.addons, ...(parsed.addons ?? {}) },
      runOrder: Array.isArray(parsed.runOrder) ? parsed.runOrder : def.runOrder,
      equipment: Array.isArray(parsed.equipment) && parsed.equipment.length === 4 ? parsed.equipment : def.equipment,
      swapouts: Array.isArray(parsed.swapouts) && parsed.swapouts.length === 4 ? parsed.swapouts : def.swapouts,
      equipmentPresets: Array.isArray(parsed.equipmentPresets) ? parsed.equipmentPresets : [],
      activeEquipmentPreset: typeof parsed.activeEquipmentPreset === "string" ? parsed.activeEquipmentPreset : "",
      stopBreak: { ...DEFAULT_STOP_BREAK, ...(parsed.stopBreak ?? {}) },
      profiles: parsed.profiles && typeof parsed.profiles === "object" ? parsed.profiles : {},
    };
  } catch {
    return def;
  }
}

export function saveScriptConfig(scriptId: string, state: ScriptConfigState): void {
  try {
    localStorage.setItem(`dank_script_cfg_v1_${scriptId}`, JSON.stringify(state));
  } catch {}
}
