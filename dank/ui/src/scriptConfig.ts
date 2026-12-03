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
  runOrder: string[];
  equipment: [number, number, number, number];
  swapouts: [number, number, number, number];
  equipmentPresets: EquipmentPreset[];
  activeEquipmentPreset: string;
  stopBreak: StopBreakConfig;
  profiles: Record<string, {
    values: Record<string, any>;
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
  stopAfterUnit: "Runs",
  onStopAction: "Stay in Nexus",
  breakEnabled: false,
  breakAfterRuns: 5,
  breakMinMinutes: 2,
  breakMaxMinutes: 6,
};

const SUPPLIES_LOOT_TAB: ScriptConfigTabDef = {
  id: "supplies",
  label: "Supplies & Loot",
  groups: [
    {
      title: "Health & Potions",
      fields: [
        { key: "autoNexusHpPct", label: "Auto-Nexus HP %", type: "number", defaultValue: 30, min: 5, max: 90, unit: "%" },
        { key: "eatHpPct", label: "Use HP potion below", type: "number", defaultValue: 55, min: 10, max: 95, unit: "%" },
        { key: "hpPotsWithdraw", label: "HP potions target", type: "number", defaultValue: 6, min: 0, max: 6 },
        { key: "mpPotsWithdraw", label: "MP potions target", type: "number", defaultValue: 4, min: 0, max: 6 },
        { key: "useAbilityMpPct", label: "Use ability above MP %", type: "number", defaultValue: 40, min: 0, max: 100, unit: "%" },
      ],
    },
    {
      title: "Loot & Stash",
      fields: [
        { key: "minBagTier", label: "Minimum bag tier", type: "select", defaultValue: "Cyan+", options: ["All", "Purple+", "Blue+", "Cyan+", "White / Orange Only"] },
        { key: "lootStatPots", label: "Auto-pickup Stat Pots", type: "checkbox", defaultValue: true },
        { key: "lootUtSt", label: "Auto-pickup UTs & STs", type: "checkbox", defaultValue: true },
        { key: "autoVaultEnabled", label: "Vault loot when free slots below", type: "checkbox", defaultValue: true },
        { key: "autoVaultFreeSlots", label: "Min free slots", type: "number", defaultValue: 2, min: 0, max: 16, inlineWithPrev: true },
        { key: "autoEquipBis", label: "Auto-equip strict tier upgrades", type: "checkbox", defaultValue: false },
      ],
    },
  ],
};

function buildFarmerTabs(kind: "realm" | "lost-halls" | "church" | "generic", customMain?: ScriptConfigTabDef): ScriptConfigTabDef[] {
  if (customMain) {
    return [customMain, SUPPLIES_LOOT_TAB];
  }

  if (kind === "realm") {
    return [
      {
        id: "main",
        label: "Main",
        groups: [
          {
            title: "Realm & Travel",
            fields: [
              { key: "worldTarget", label: "Realm selection", type: "select", defaultValue: "Best populated Realm", options: ["Current Realm", "Best populated Realm", "Lowest population Realm", "Any open portal"] },
              { key: "useBeacons", label: "Teleport via Realm beacons", type: "checkbox", defaultValue: true },
              { key: "enterOryx", label: "Enter Oryx's Castle on close", type: "checkbox", defaultValue: true },
              { key: "enterO3", label: "Continue to O3 Sanctuary (if open)", type: "checkbox", defaultValue: false },
            ],
          },
          {
            title: "Combat & Questing",
            fields: [
              { key: "questPriority", label: "Target priority", type: "select", defaultValue: "Quest Bosses First", options: ["Quest Bosses First", "Event Gods Only", "Godlands Clear", "Nearest Threat"] },
              { key: "keepDistance", label: "Orbit distance (tiles)", type: "number", defaultValue: 5.5, min: 1, max: 12, step: 0.5 },
              { key: "enforceSafeWalk", label: "Enforce A* SafeWalk", type: "checkbox", defaultValue: true },
              { key: "clearBossAdds", label: "Clear boss adds (Lich / Ghost King)", type: "checkbox", defaultValue: true },
              { key: "calloutRare", label: "Alert on rare bags & events", type: "checkbox", defaultValue: true },
            ],
          },
        ],
      },
      SUPPLIES_LOOT_TAB,
    ];
  }

  if (kind === "lost-halls") {
    return [
      {
        id: "main",
        label: "Main",
        groups: [
          {
            title: "Dungeon Wing",
            note: "Controls route selection inside Lost Halls after Marble Defenders.",
            fields: [
              { key: "lhRoute", label: "Target wing", type: "radio", defaultValue: "Cultist Hideout", options: ["Cultist Hideout", "The Void (MBC)", "Clear & Leave"] },
              { key: "waitForGroup", label: "Stay with main group / RL", type: "checkbox", defaultValue: true },
              { key: "followTarget", label: "Follow IGN (optional)", type: "text", defaultValue: "" },
            ],
          },
          {
            title: "Survival & Positioning",
            fields: [
              { key: "mbcGroupPos", label: "Use MBC group positioning", type: "checkbox", defaultValue: true },
              { key: "enforceSafeWalk", label: "Enforce SafeWalk hazard avoidance", type: "checkbox", defaultValue: true },
              { key: "autoDodge", label: "Enable Unified Dodge override", type: "checkbox", defaultValue: true },
              { key: "leachDistance", label: "Max group leash (tiles)", type: "number", defaultValue: 7, min: 2, max: 18 },
            ],
          },
        ],
      },
      SUPPLIES_LOOT_TAB,
    ];
  }

  if (kind === "church") {
    return [
      {
        id: "main",
        label: "Main",
        groups: [
          {
            title: "Dead Church",
            fields: [
              { key: "enterPortal", label: "Auto-enter Dead Church portal", type: "checkbox", defaultValue: true },
              { key: "rushToBoss", label: "Rush straight to boss room", type: "checkbox", defaultValue: false },
              { key: "clearMinions", label: "Clear room minions before boss", type: "checkbox", defaultValue: true },
              { key: "orbitRadius", label: "Boss orbit radius (tiles)", type: "number", defaultValue: 4.5, min: 1.5, max: 10, step: 0.5 },
              { key: "enforceSafeWalk", label: "Enforce A* SafeWalk", type: "checkbox", defaultValue: true },
            ],
          },
        ],
      },
      SUPPLIES_LOOT_TAB,
    ];
  }

  return [
    {
      id: "main",
      label: "Main",
      groups: [
        {
          title: "General",
          fields: [
            { key: "mode", label: "Execution mode", type: "select", defaultValue: "Standard", options: ["Standard", "Aggressive", "Conservative"] },
            { key: "enforceSafeWalk", label: "Enforce A* SafeWalk", type: "checkbox", defaultValue: true },
            { key: "useAbility", label: "Auto-use class ability", type: "checkbox", defaultValue: true },
            { key: "loopDelayMs", label: "Tick cadence (ms)", type: "number", defaultValue: 100, min: 50, max: 2000, step: 50 },
          ],
        },
        {
          title: "Navigation",
          fields: [
            { key: "autoEnterPortal", label: "Auto-enter target portal", type: "checkbox", defaultValue: true },
            { key: "followIgn", label: "Follow player IGN (optional)", type: "text", defaultValue: "" },
          ],
        },
      ],
    },
    SUPPLIES_LOOT_TAB,
  ];
}

export function resolveScriptTabs(scriptId: string, scriptName: string, manifestSchema?: any): ScriptConfigTabDef[] {
  if (manifestSchema && Array.isArray(manifestSchema.tabs) && manifestSchema.tabs.length > 0) {
    return manifestSchema.tabs as ScriptConfigTabDef[];
  }
  const hay = `${scriptId} ${scriptName}`.toLowerCase();
  if (hay.includes("lost-halls") || hay.includes("lost halls") || hay.includes("cult") || hay.includes("void")) {
    const tabs = buildFarmerTabs("lost-halls");
    if (hay.includes("void")) {
      tabs[0].groups[0].fields[0].defaultValue = "The Void (MBC)";
    }
    return tabs;
  }
  if (hay.includes("church")) {
    return buildFarmerTabs("church");
  }
  if (hay.includes("farmer") || hay.includes("realm")) {
    return buildFarmerTabs("realm");
  }
  return buildFarmerTabs("generic");
}

export function buildDefaultScriptConfig(tabs: ScriptConfigTabDef[]): ScriptConfigState {
  const values: Record<string, any> = {};
  for (const tab of tabs) {
    for (const grp of tab.groups) {
      for (const f of grp.fields) {
        values[f.key] = f.defaultValue;
      }
    }
  }
  return {
    values,
    runOrder: ["realm-clear"],
    equipment: [-1, -1, -1, -1],
    swapouts: [-1, -1, -1, -1],
    equipmentPresets: [],
    activeEquipmentPreset: "",
    stopBreak: { ...DEFAULT_STOP_BREAK },
    profiles: {},
  };
}

export function loadScriptConfig(scriptId: string, tabs: ScriptConfigTabDef[]): ScriptConfigState {
  const def = buildDefaultScriptConfig(tabs);
  try {
    const raw = localStorage.getItem(`dank_script_cfg_v1_${scriptId}`);
    if (!raw) return def;
    const parsed = JSON.parse(raw);
    return {
      values: { ...def.values, ...(parsed.values ?? {}) },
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
