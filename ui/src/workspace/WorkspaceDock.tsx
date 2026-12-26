import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  DockviewReact,
  themeAbyss,
  type DockviewApi,
  type IDockviewHeaderActionsProps,
  type IDockviewPanelHeaderProps,
  type SerializedDockview,
} from "dockview-react";
import "dockview-react/dist/styles/dockview.css";
import "./workspace.css";
import type { WatchlistRow } from "@/lib/watchlist";
import {
  LINK_CHANNELS,
  LINK_CHANNEL_COLORS,
  LINK_CHANNEL_LABELS,
  changePanelChannel,
  isLinkChannel,
  pruneLocal,
  selectInstrument,
  type LinkChannel,
  type LinkState,
} from "./linking";
import {
  WORKSPACE_SCHEMA_VERSION,
  loadWorkspace,
  parseWorkspace,
  saveWorkspace,
  serializeWorkspace,
  stripSecrets,
  type StorageLike,
  type WorkspaceDocument,
} from "./persistence";
import {
  DEFAULT_PRESET_ID,
  PRESETS,
  buildPresetLayout,
  type PresetId,
} from "./presets";
import { WIDGET_REGISTRY, isWidgetId, type WidgetId } from "./registry";
import { WorkspaceContext, type FeedState, type WorkspaceContextValue } from "./WorkspaceContext";
import type { ApiErrorEnvelope } from "@/lib/errors";
import type { LiveQuote } from "@/lib/quotes";
import {
  BlotterWidget,
  ConnectionsWidget,
  CardWidget,
  ChartWidget,
  PortfolioWidget,
  SearchWidget,
  TicketWidget,
  WatchWidget,
  panelLink,
  type WidgetParams,
} from "./widgets";

const components = {
  "W-watch": WatchWidget,
  "W-search": SearchWidget,
  "W-card": CardWidget,
  "W-chart": ChartWidget,
  "W-ticket": TicketWidget,
  "W-blotter": BlotterWidget,
  "W-portfolio": PortfolioWidget,
  "W-connections": ConnectionsWidget,
};

const SAVE_DEBOUNCE_MS = 400;

function browserStorage(): StorageLike | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export type WorkspaceHandle = {
  applyPreset: (id: PresetId) => void;
  resetLayout: () => void;
  addWidget: (widget: WidgetId) => void;
  exportWorkspace: () => void;
  importWorkspace: (text: string) => { ok: boolean; reason?: string };
};

export type WorkspaceStatus = {
  presetId: PresetId | null;
  notice: string | null;
};

type Props = {
  rows: WatchlistRow[];
  setRows: React.Dispatch<React.SetStateAction<WatchlistRow[]>>;
  quotes: Map<string, LiveQuote>;
  feed: FeedState;
  feedError: ApiErrorEnvelope | null;
  liveTrading: boolean;
  ordersRefresh: number;
  bumpOrders: () => void;
  defaultInstrument: WatchlistRow;
  onStatus: (status: WorkspaceStatus) => void;
};

function safeLinks(layout: SerializedDockview, links: LinkState): LinkState {
  return pruneLocal(links, new Set(Object.keys(layout.panels)));
}

export const WorkspaceDock = forwardRef<WorkspaceHandle, Props>(
  function WorkspaceDock(props, ref) {
    const { defaultInstrument, onStatus } = props;
    const apiRef = useRef<DockviewApi | null>(null);
    const [links, setLinks] = useState<LinkState>(
      () => loadWorkspace(browserStorage(), defaultInstrument).document.links,
    );
    const linksRef = useRef(links);
    linksRef.current = links;
    const presetRef = useRef<PresetId | null>(null);
    const saveTimer = useRef<number | null>(null);
    const restoring = useRef(false);
    const [ready, setReady] = useState(false);

    const snapshot = useCallback((): WorkspaceDocument | null => {
      const api = apiRef.current;
      if (!api) return null;
      const layout = stripSecrets(api.toJSON());
      return {
        schemaVersion: WORKSPACE_SCHEMA_VERSION,
        presetId: presetRef.current,
        links: safeLinks(layout, linksRef.current),
        layout,
      };
    }, []);

    const scheduleSave = useCallback(() => {
      if (restoring.current) return;
      if (saveTimer.current !== null) window.clearTimeout(saveTimer.current);
      saveTimer.current = window.setTimeout(() => {
        saveTimer.current = null;
        const doc = snapshot();
        if (doc) saveWorkspace(browserStorage(), doc);
      }, SAVE_DEBOUNCE_MS);
    }, [snapshot]);

    const applyDocument = useCallback(
      (doc: WorkspaceDocument) => {
        const api = apiRef.current;
        if (!api) return;
        restoring.current = true;
        try {
          api.fromJSON(doc.layout);
        } catch {
          api.fromJSON(buildPresetLayout(PRESETS[DEFAULT_PRESET_ID]));
          doc = { ...doc, presetId: DEFAULT_PRESET_ID };
        } finally {
          restoring.current = false;
        }
        presetRef.current = doc.presetId;
        linksRef.current = doc.links;
        setLinks(doc.links);
      },
      [],
    );

    const onReady = useCallback(
      (event: { api: DockviewApi }) => {
        const api = event.api;
        apiRef.current = api;
        const loaded = loadWorkspace(browserStorage(), defaultInstrument);
        applyDocument(loaded.document);
        onStatus({
          presetId: loaded.document.presetId,
          notice:
            loaded.source === "default" && loaded.reason
              ? `Сохранённая раскладка не прочитана (${loaded.reason}). Открыт пресет «${PRESETS[DEFAULT_PRESET_ID].title}».`
              : null,
        });
        api.onDidLayoutChange(() => scheduleSave());
        setReady(true);
      },
      [applyDocument, defaultInstrument, onStatus, scheduleSave],
    );

    useEffect(() => {
      if (ready) scheduleSave();
    }, [links, ready, scheduleSave]);

    useEffect(
      () => () => {
        if (saveTimer.current !== null) {
          window.clearTimeout(saveTimer.current);
          const doc = snapshot();
          if (doc) saveWorkspace(browserStorage(), doc);
        }
      },
      [snapshot],
    );

    const markCustom = useCallback(() => {
      if (presetRef.current !== null) {
        presetRef.current = null;
        onStatus({ presetId: null, notice: null });
      }
    }, [onStatus]);

    useImperativeHandle(
      ref,
      () => ({
        applyPreset: (id) => {
          applyDocument({
            schemaVersion: WORKSPACE_SCHEMA_VERSION,
            presetId: id,
            links: linksRef.current,
            layout: buildPresetLayout(PRESETS[id]),
          });
          onStatus({ presetId: id, notice: null });
          restoring.current = false;
          const doc = snapshot();
          if (doc) saveWorkspace(browserStorage(), doc);
        },
        resetLayout: () => {
          applyDocument({
            schemaVersion: WORKSPACE_SCHEMA_VERSION,
            presetId: DEFAULT_PRESET_ID,
            links: linksRef.current,
            layout: buildPresetLayout(PRESETS[DEFAULT_PRESET_ID]),
          });
          onStatus({ presetId: DEFAULT_PRESET_ID, notice: null });
          const doc = snapshot();
          if (doc) saveWorkspace(browserStorage(), doc);
        },
        addWidget: (widget) => {
          const api = apiRef.current;
          if (!api) return;
          const meta = WIDGET_REGISTRY[widget];
          let n = 1;
          while (api.getPanel(`${widget}-${n}`)) n += 1;
          const id = `${widget}-${n}`;
          const reference = api.activePanel?.id;
          const link: LinkChannel = meta.symbolAware ? "blue" : "none";
          api.addPanel({
            id,
            component: widget,
            title: meta.title,
            minimumWidth: meta.minWidth,
            minimumHeight: meta.minHeight,
            params: {
              widget,
              link,
              ...(widget === "W-chart" ? { interval: "D" } : {}),
              instrument: defaultInstrument,
            },
            ...(reference
              ? {
                  position: {
                    referencePanel: reference,
                    direction: widget === "W-chart" ? "right" : "within",
                  },
                }
              : {}),
          });
          markCustom();
        },
        exportWorkspace: () => {
          const doc = snapshot();
          if (!doc) return;
          const blob = new Blob([serializeWorkspace(doc)], {
            type: "application/json",
          });
          const url = URL.createObjectURL(blob);
          const a = document.createElement("a");
          a.href = url;
          a.download = "tradingdesk-workspace.json";
          a.click();
          window.setTimeout(() => URL.revokeObjectURL(url), 1000);
        },
        importWorkspace: (text) => {
          const parsed = parseWorkspace(text, defaultInstrument);
          if (parsed.source !== "stored") {
            return { ok: false, reason: parsed.reason ?? "пустой файл" };
          }
          applyDocument(parsed.document);
          onStatus({ presetId: parsed.document.presetId, notice: null });
          const doc = snapshot();
          if (doc) saveWorkspace(browserStorage(), doc);
          return { ok: true };
        },
      }),
      [applyDocument, defaultInstrument, markCustom, onStatus, snapshot],
    );

    const select = useCallback(
      (panelId: string, link: LinkChannel, row: WatchlistRow) => {
        setLinks((prev) => selectInstrument(prev, { panelId, link }, row));
      },
      [],
    );

    const addAndSelect = useCallback(
      (panelId: string, link: LinkChannel, row: WatchlistRow) => {
        props.setRows((prev) =>
          prev.some(
            (item) => item.ticker === row.ticker && item.venue === row.venue,
          )
            ? prev
            : [row, ...prev],
        );
        setLinks((prev) => selectInstrument(prev, { panelId, link }, row));
      },
      [props],
    );

    const context = useMemo<WorkspaceContextValue>(
      () => ({
        rows: props.rows,
        quotes: props.quotes,
        feed: props.feed,
        feedError: props.feedError,
        liveTrading: props.liveTrading,
        ordersRefresh: props.ordersRefresh,
        bumpOrders: props.bumpOrders,
        links,
        defaultInstrument,
        addAndSelect,
        select,
      }),
      [
        props.rows,
        props.quotes,
        props.feed,
        props.feedError,
        props.liveTrading,
        props.ordersRefresh,
        props.bumpOrders,
        links,
        defaultInstrument,
        addAndSelect,
        select,
      ],
    );

    const setChannel = useCallback(
      (panelId: string, next: LinkChannel) => {
        const api = apiRef.current;
        const panel = api?.getPanel(panelId);
        if (!panel) return;
        const current = panelLink(panel.params as WidgetParams | undefined);
        setLinks((prev) =>
          changePanelChannel(
            prev,
            { panelId, link: current },
            next,
            defaultInstrument,
          ),
        );
        panel.api.updateParameters({ link: next });
        markCustom();
      },
      [defaultInstrument, markCustom],
    );

    const headerActions = useMemo(
      () =>
        function LinkChannelActions(actions: IDockviewHeaderActionsProps) {
          const panel = actions.activePanel;
          const [, force] = useState(0);
          useEffect(() => {
            if (!panel) return;
            const d = panel.api.onDidParametersChange(() => force((n) => n + 1));
            return () => d.dispose();
          }, [panel]);
          if (!panel) return null;
          const widget = panel.view.contentComponent;
          if (!isWidgetId(widget) || !WIDGET_REGISTRY[widget].symbolAware) {
            return null;
          }
          const link = panelLink(panel.params as WidgetParams | undefined);
          return (
            <label
              className="desk-link-picker"
              title={`Канал связи: ${LINK_CHANNEL_LABELS[link]}`}
            >
              <span
                className="desk-link-dot"
                style={{
                  background: LINK_CHANNEL_COLORS[link],
                  borderColor:
                    link === "none" ? "var(--color-muted)" : LINK_CHANNEL_COLORS[link],
                }}
                aria-hidden
              />
              <select
                aria-label="Канал связи инструмента"
                data-testid="link-channel"
                data-panel-id={panel.id}
                value={link}
                onChange={(event) => {
                  const next = event.target.value;
                  if (isLinkChannel(next)) setChannel(panel.id, next);
                }}
              >
                {LINK_CHANNELS.map((channel) => (
                  <option key={channel} value={channel}>
                    {LINK_CHANNEL_LABELS[channel]}
                  </option>
                ))}
              </select>
            </label>
          );
        },
      [setChannel],
    );

    return (
      <WorkspaceContext.Provider value={context}>
        <div className="desk-workspace min-h-0 flex-1" data-testid="workspace">
          <DockviewReact
            components={components}
            defaultTabComponent={DeskTab}
            rightHeaderActionsComponent={headerActions}
            onReady={onReady}
            theme={themeAbyss}
            disableFloatingGroups
            defaultRenderer="onlyWhenVisible"
            getTabContextMenuItems={() => [
              "close",
              "closeOthers",
              "closeAll",
              "separator",
              "maximize",
            ]}
          />
        </div>
      </WorkspaceContext.Provider>
    );
  },
);

function DeskTab(props: IDockviewPanelHeaderProps<WidgetParams>) {
  const [title, setTitle] = useState(props.api.title ?? "");
  const linkRef = useRef<WidgetParams>(props.params ?? {});
  const [link, setLink] = useState<LinkChannel>(panelLink(props.params));
  useEffect(() => {
    const a = props.api.onDidTitleChange((e) => setTitle(e.title));
    const b = props.api.onDidParametersChange((p) => {
      linkRef.current = { ...linkRef.current, ...(p as WidgetParams) };
      setLink(panelLink(linkRef.current));
    });
    return () => {
      a.dispose();
      b.dispose();
    };
  }, [props.api]);
  const widget = props.api.id;
  return (
    <div className="desk-tab" data-panel-tab={widget}>
      {link !== "none" && (
        <span
          className="desk-link-dot"
          style={{
            background: LINK_CHANNEL_COLORS[link],
            borderColor: LINK_CHANNEL_COLORS[link],
          }}
          title={`Канал: ${LINK_CHANNEL_LABELS[link]}`}
          aria-hidden
        />
      )}
      <span className="desk-tab-title">{title}</span>
      <button
        type="button"
        className="desk-tab-close"
        aria-label={`Закрыть панель «${title}»`}
        onPointerDown={(event) => event.stopPropagation()}
        onClick={(event) => {
          event.stopPropagation();
          props.api.close();
        }}
      >
        ×
      </button>
    </div>
  );
}
