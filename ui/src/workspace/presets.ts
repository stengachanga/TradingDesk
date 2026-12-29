/**
 * Workspace presets (V2-2). A preset is a list of panel placements that is
 * turned into a dockview layout by `buildPresetLayout`. Pure data + pure
 * builder, unit-tested with node:test.
 */
import type { SerializedDockview } from "dockview-react";
import {
  WIDGET_REGISTRY,
  type ChartInterval,
  type WidgetId,
} from "./registry.ts";
import type { InstrumentRef, LinkChannel } from "./linking.ts";

export const PRESET_IDS = ["terminal-mvp", "scalping", "portfolio"] as const;
export type PresetId = (typeof PRESET_IDS)[number];

export const DEFAULT_PRESET_ID: PresetId = "terminal-mvp";

export type Direction = "left" | "right" | "above" | "below" | "within";

export type PresetPanel = {
  id: string;
  widget: WidgetId;
  link: LinkChannel;
  interval?: ChartInterval;
  instrument?: InstrumentRef;
  /** Placement relative to an earlier panel. Absent for the first panel. */
  position?: { referencePanel: string; direction: Direction };
  initialWidth?: number;
  initialHeight?: number;
};

export type Preset = {
  id: PresetId;
  title: string;
  description: string;
  panels: PresetPanel[];
  /** Panel activated after the preset is built. */
  activePanel?: string;
};

export function isPresetId(value: unknown): value is PresetId {
  return (
    typeof value === "string" && (PRESET_IDS as readonly string[]).includes(value)
  );
}

const BLUE: LinkChannel = "blue";

export const PRESETS: Record<PresetId, Preset> = {
  "terminal-mvp": {
    id: "terminal-mvp",
    title: "Терминал MVP",
    description:
      "Повторяет экран v1.0.1: поиск и котировки слева, карточка, график и заявка в центре, заявки и портфель снизу",
    panels: [
      { id: "watch", widget: "W-watch", link: BLUE, initialWidth: 280 },
      {
        id: "search",
        widget: "W-search",
        link: BLUE,
        position: { referencePanel: "watch", direction: "above" },
        initialHeight: 92,
      },
      {
        id: "chart",
        widget: "W-chart",
        link: BLUE,
        interval: "D",
        position: { referencePanel: "watch", direction: "right" },
      },
      {
        id: "card",
        widget: "W-card",
        link: BLUE,
        position: { referencePanel: "chart", direction: "above" },
        initialHeight: 112,
      },
      {
        id: "ticket",
        widget: "W-ticket",
        link: BLUE,
        position: { referencePanel: "chart", direction: "below" },
        initialHeight: 252,
      },
      {
        id: "blotter",
        widget: "W-blotter",
        link: "none",
        position: { referencePanel: "ticket", direction: "below" },
        initialHeight: 224,
      },
      {
        id: "portfolio",
        widget: "W-portfolio",
        link: "none",
        position: { referencePanel: "blotter", direction: "within" },
      },
      {
        id: "hotkeys",
        widget: "W-hotkeys",
        link: "none",
        position: { referencePanel: "blotter", direction: "within" },
      },
    ],
    activePanel: "blotter",
  },
  scalping: {
    id: "scalping",
    title: "Скальпинг",
    description:
      "Котировки, два графика рядом (дневной на синем канале и 5m без связи), заявка и блоттер",
    panels: [
      { id: "watch", widget: "W-watch", link: BLUE, initialWidth: 280 },
      {
        id: "search",
        widget: "W-search",
        link: BLUE,
        position: { referencePanel: "watch", direction: "above" },
        initialHeight: 92,
      },
      {
        id: "chart-main",
        widget: "W-chart",
        link: BLUE,
        interval: "D",
        position: { referencePanel: "watch", direction: "right" },
      },
      {
        id: "chart-fast",
        widget: "W-chart",
        link: "none",
        interval: "5m",
        position: { referencePanel: "chart-main", direction: "right" },
      },
      {
        id: "dom",
        widget: "W-dom",
        link: BLUE,
        position: { referencePanel: "chart-fast", direction: "within" },
        initialWidth: 260,
      },
      {
        id: "tape",
        widget: "W-tape",
        link: BLUE,
        position: { referencePanel: "dom", direction: "below" },
        initialHeight: 200,
      },
      {
        id: "ticket",
        widget: "W-ticket",
        link: BLUE,
        position: { referencePanel: "chart-main", direction: "below" },
        initialHeight: 296,
      },
      {
        id: "blotter",
        widget: "W-blotter",
        link: "none",
        position: { referencePanel: "chart-fast", direction: "below" },
        initialHeight: 170,
      },
    ],
    activePanel: "chart-main",
  },
  portfolio: {
    id: "portfolio",
    title: "Портфель и аналитика",
    description:
      "Сводка аналитики и риск, кривая капитала и атрибуция P&L, аллокация и портфель",
    panels: [
      { id: "analytics-summary", widget: "W-analytics-summary", link: "none", initialWidth: 320 },
      {
        id: "risk",
        widget: "W-risk",
        link: "none",
        position: { referencePanel: "analytics-summary", direction: "below" },
        initialHeight: 340,
      },
      {
        id: "equity-curve",
        widget: "W-equity-curve",
        link: "none",
        position: { referencePanel: "analytics-summary", direction: "right" },
      },
      {
        id: "pnl-attribution",
        widget: "W-pnl-attribution",
        link: "none",
        position: { referencePanel: "equity-curve", direction: "below" },
        initialHeight: 340,
      },
      {
        id: "allocation",
        widget: "W-allocation",
        link: "none",
        position: { referencePanel: "equity-curve", direction: "right" },
        initialWidth: 380,
      },
      {
        id: "portfolio",
        widget: "W-portfolio",
        link: "none",
        position: { referencePanel: "allocation", direction: "below" },
        initialHeight: 340,
      },
    ],
    activePanel: "analytics-summary",
  },
};

export const PRESET_LIST: Preset[] = PRESET_IDS.map((id) => PRESETS[id]);

type Leaf = {
  type: "leaf";
  data: { id: string; views: string[]; activeView?: string };
  size?: number;
};
type Branch = { type: "branch"; data: Node[]; size?: number };
type Node = Leaf | Branch;

/**
 * Builds a SerializedDockview for a preset without touching the DOM.
 * Horizontal root holds columns; a vertical branch stacks groups inside a
 * column; "within" adds a tab to an existing group.
 */
export function buildPresetLayout(
  preset: Preset,
  viewport: { width: number; height: number } = { width: 1440, height: 860 },
): SerializedDockview {
  const panels: SerializedDockview["panels"] = {};
  type Group = { id: string; views: string[] };
  const columns: Group[][] = [];
  const groupOf = new Map<string, Group>();
  const groupHeights = new Map<string, number>();
  const columnWidthOf = new Map<Group, number>();
  let groupSeq = 0;

  const columnIndexOf = (group: Group) =>
    columns.findIndex((column) => column.includes(group));

  preset.panels.forEach((panel, index) => {
    const meta = WIDGET_REGISTRY[panel.widget];
    panels[panel.id] = {
      id: panel.id,
      contentComponent: panel.widget,
      title: meta.title,
      minimumWidth: meta.minWidth,
      minimumHeight: meta.minHeight,
      params: {
        widget: panel.widget,
        link: panel.link,
        ...(panel.interval ? { interval: panel.interval } : {}),
        ...(panel.instrument ? { instrument: panel.instrument } : {}),
      },
    };
    const newGroup = (): Group => {
      groupSeq += 1;
      return { id: String(groupSeq), views: [panel.id] };
    };
    if (index === 0 || !panel.position) {
      const g = newGroup();
      columns.push([g]);
      groupOf.set(panel.id, g);
      if (panel.initialWidth) columnWidthOf.set(g, panel.initialWidth);
      return;
    }
    const refGroup = groupOf.get(panel.position.referencePanel);
    if (!refGroup) {
      throw new Error(
        `preset ${preset.id}: unknown reference ${panel.position.referencePanel}`,
      );
    }
    const column = columnIndexOf(refGroup);
    const row = columns[column].indexOf(refGroup);
    const dir = panel.position.direction;
    if (dir === "within") {
      refGroup.views.push(panel.id);
      groupOf.set(panel.id, refGroup);
      return;
    }
    const g = newGroup();
    groupOf.set(panel.id, g);
    if (dir === "above" || dir === "below") {
      columns[column].splice(dir === "above" ? row : row + 1, 0, g);
      if (panel.initialHeight) groupHeights.set(g.id, panel.initialHeight);
    } else {
      const at = dir === "left" ? column : column + 1;
      columns.splice(at, 0, [g]);
      if (panel.initialWidth) columnWidthOf.set(g, panel.initialWidth);
    }
  });

  const columnNodes: Node[] = columns.map((groups) => {
    const leaves: Leaf[] = groups.map((g) => ({
      type: "leaf",
      data: {
        id: g.id,
        views: [...g.views],
        activeView:
          preset.activePanel && g.views.includes(preset.activePanel)
            ? preset.activePanel
            : g.views[0],
      },
      size: groupHeights.get(g.id),
    }));
    const fixed = leaves.reduce((sum, l) => sum + (l.size ?? 0), 0);
    const flexible = leaves.filter((l) => l.size === undefined).length;
    const rest = Math.max(viewport.height - fixed, flexible * 120);
    for (const leaf of leaves) {
      if (leaf.size === undefined) {
        leaf.size = Math.round(rest / Math.max(flexible, 1));
      }
    }
    const node: Node =
      leaves.length === 1 ? leaves[0] : { type: "branch", data: leaves };
    const width = columnWidthOf.get(groups[0]);
    if (width) node.size = width;
    return node;
  });

  const fixedW = columnNodes.reduce((sum, n) => sum + (n.size ?? 0), 0);
  const flexW = columnNodes.filter((n) => n.size === undefined).length;
  const restW = Math.max(viewport.width - fixedW, flexW * 320);
  for (const node of columnNodes) {
    if (node.size === undefined) {
      node.size = Math.round(restW / Math.max(flexW, 1));
    }
  }

  const root: Node =
    columnNodes.length === 1
      ? columnNodes[0]
      : { type: "branch", data: columnNodes };

  const activeGroup = preset.activePanel
    ? groupOf.get(preset.activePanel)?.id
    : undefined;

  return {
    grid: {
      root: root as SerializedDockview["grid"]["root"],
      width: viewport.width,
      height: viewport.height,
      orientation: "HORIZONTAL" as SerializedDockview["grid"]["orientation"],
    },
    panels,
    ...(activeGroup ? { activeGroup } : {}),
  };
}
