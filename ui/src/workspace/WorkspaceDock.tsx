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
import {
  MAIN_WINDOW_LABEL,
  applyRemoteLink,
  createSeqTracker,
  detachedPresetLayout,
  detachedWidgetLayout,
  workspaceStorageKey,
  type LinkMessage,
  type WindowContext,
} from "./windows";
import {
  backendLinksToMessages,
  openLinkTransport,
  type LinkTransport,
} from "./crossWindow";
import { WORKSPACE_STORAGE_KEY } from "./persistence";
import type { ApiErrorEnvelope } from "@/lib/errors";
import type { LiveQuote } from "@/lib/quotes";
import { mergeQuoteOverlay, useCcxtQuoteOverlay } from "@/lib/ccxt-quotes";
import { useAccountState } from "@/lib/accounts";
import {
  BlotterWidget,
  BrokerWidget,
  ConnectionsWidget,
  AllocationWidget,
  AnalyticsSummaryWidget,
  EquityCurveWidget,
  PnlAttributionWidget,
  RiskWidget,
  RobotsWidget,
  RobotConfigWidget,
  KillWidget,
  RobotLogWidget,
  BacktestWidget,
  TradeJournalWidget,
  CardWidget,
  ChartWidget,
  HotkeysWidget,
  IndicatorsWidget,
  PluginWidget,
  PortfolioWidget,
  SearchWidget,
  TicketWidget,
  DomWidget,
  TapeWidget,
  WatchWidget,
  panelLink,
  type WidgetParams,
} from "./widgets";

const components = {
  "W-watch": WatchWidget,
  "W-search": SearchWidget,
  "W-card": CardWidget,
  "W-chart": ChartWidget,
  "W-indicators": IndicatorsWidget,
  "W-plugin": PluginWidget,
  "W-ticket": TicketWidget,
  "W-dom": DomWidget,
  "W-tape": TapeWidget,
  "W-hotkeys": HotkeysWidget,
  "W-blotter": BlotterWidget,
  "W-portfolio": PortfolioWidget,
  "W-connections": ConnectionsWidget,
  "W-broker": BrokerWidget,
  "W-analytics-summary": AnalyticsSummaryWidget,
  "W-allocation": AllocationWidget,
  "W-equity-curve": EquityCurveWidget,
  "W-pnl-attribution": PnlAttributionWidget,
  "W-risk": RiskWidget,
  "W-robots": RobotsWidget,
  "W-robot-config": RobotConfigWidget,
  "W-kill": KillWidget,
  "W-robot-log": RobotLogWidget,
  "W-trade-journal": TradeJournalWidget,
  "W-backtest": BacktestWidget,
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
  /** Serialized workspace of this window (for detaching the whole workspace). */
  currentPreset: () => PresetId | null;
  detachActivePanel: () => DetachTarget | null;
};

export type WorkspaceStatus = {
  presetId: PresetId | null;
  notice: string | null;
};

export type DetachTarget = {
  panelId: string;
  widget: WidgetId;
  title: string;
  link: LinkChannel;
  interval?: string;
  instrument?: WatchlistRow;
};

type Props = {
  windowContext?: WindowContext;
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
    const windowContext = props.windowContext;
    const windowLabel = windowContext?.label ?? MAIN_WINDOW_LABEL;
    const storageKey = workspaceStorageKey(WORKSPACE_STORAGE_KEY, { label: windowLabel });
    const selfId = useRef<string>(
      windowLabel + "." + Math.random().toString(36).slice(2, 8),
    ).current;
    const transport = useRef<LinkTransport | null>(null);
    const seqRef = useRef(0);
    const acceptSeq = useRef(createSeqTracker()).current;
    const lastLocalPublish = useRef(0);
    const apiRef = useRef<DockviewApi | null>(null);
    const [ticketPriceHint, setTicketPriceHint] = useState<{
      ticker: string;
      price: string;
      nonce: number;
    } | null>(null);
    const pushTicketPrice = useCallback((ticker: string, price: string) => {
      setTicketPriceHint({ ticker, price, nonce: Date.now() });
    }, []);
    const [ticketQtyHint, setTicketQtyHint] = useState<{
      ticker: string;
      qtyLots: string;
      nonce: number;
    } | null>(null);
    const pushTicketQty = useCallback((ticker: string, qtyLots: string) => {
      setTicketQtyHint({ ticker, qtyLots, nonce: Date.now() });
    }, []);
    const [links, setLinks] = useState<LinkState>(
      () => loadWorkspace(browserStorage(), defaultInstrument, storageKey).document.links,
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
        if (doc) saveWorkspace(browserStorage(), doc, storageKey);
      }, SAVE_DEBOUNCE_MS);
    }, [snapshot, storageKey]);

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
        const storage = browserStorage();
        let loaded = loadWorkspace(storage, defaultInstrument, storageKey);
        const detached = windowContext?.detached ?? null;
        const hasOwn = (() => {
          try {
            return storage?.getItem(storageKey) != null;
          } catch {
            return false;
          }
        })();
        if (!hasOwn && windowLabel !== MAIN_WINDOW_LABEL && detached) {
          if (detached.kind === "widget") {
            loaded = {
              document: {
                schemaVersion: WORKSPACE_SCHEMA_VERSION,
                presetId: null,
                links: loaded.document.links,
                layout: detachedWidgetLayout(detached),
              },
              source: "stored",
            };
          } else {
            const preset = detachedPresetLayout(detached);
            loaded = {
              document: {
                schemaVersion: WORKSPACE_SCHEMA_VERSION,
                presetId: preset.presetId,
                links: loaded.document.links,
                layout: preset.layout,
              },
              source: "stored",
            };
          }
        }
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
          if (doc) saveWorkspace(browserStorage(), doc, storageKey);
        }
      },
      [snapshot, storageKey],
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
          if (doc) saveWorkspace(browserStorage(), doc, storageKey);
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
          if (doc) saveWorkspace(browserStorage(), doc, storageKey);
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
        currentPreset: () => presetRef.current,
        detachActivePanel: () => {
          const api = apiRef.current;
          const panel = api?.activePanel;
          if (!panel) return null;
          const widget = panel.view.contentComponent;
          if (!isWidgetId(widget)) return null;
          const params = (panel.params ?? {}) as WidgetParams;
          return {
            panelId: panel.id,
            widget,
            title: panel.api.title ?? WIDGET_REGISTRY[widget].title,
            link: panelLink(params),
            interval: params.interval,
            instrument: params.instrument,
          };
        },
        importWorkspace: (text) => {
          const parsed = parseWorkspace(text, defaultInstrument);
          if (parsed.source !== "stored") {
            return { ok: false, reason: parsed.reason ?? "пустой файл" };
          }
          applyDocument(parsed.document);
          onStatus({ presetId: parsed.document.presetId, notice: null });
          const doc = snapshot();
          if (doc) saveWorkspace(browserStorage(), doc, storageKey);
          return { ok: true };
        },
      }),
      [applyDocument, defaultInstrument, markCustom, onStatus, snapshot],
    );

    const publishChannel = useCallback(
      (link: LinkChannel, row: WatchlistRow) => {
        if (link === "none") return;
        seqRef.current += 1;
        const message: LinkMessage = {
          type: "link",
          origin: selfId,
          channel: link,
          instrument: row,
          seq: seqRef.current,
        };
        lastLocalPublish.current = Date.now();
        transport.current?.publish(message);
      },
      [selfId],
    );

    const select = useCallback(
      (panelId: string, link: LinkChannel, row: WatchlistRow) => {
        setLinks((prev) => selectInstrument(prev, { panelId, link }, row));
        publishChannel(link, row);
      },
      [publishChannel],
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
        publishChannel(link, row);
      },
      [props, publishChannel],
    );

    // Cross-window colour channels (V2-4): receive remote changes without echoing.
    useEffect(() => {
      const applyMessage = (message: LinkMessage) => {
        if (!acceptSeq(message)) return;
        setLinks((prev) => applyRemoteLink(prev, message, selfId));
      };
      const t = openLinkTransport(selfId, applyMessage);
      transport.current = t;
      const pull = () => {
        void t.pull().then((links) => {
          if (!links) return;
          // A pull that raced with our own POST could carry the previous
          // instrument; skip backend snapshots right after a local change.
          if (Date.now() - lastLocalPublish.current < 2000) return;
          for (const message of backendLinksToMessages(links, selfId)) {
            setLinks((prev) => applyRemoteLink(prev, message, selfId));
          }
        });
      };
      pull();
      // Fallback sync through the backend link bus (covers windows without
      // BroadcastChannel or Tauri events). Cheap GET, every 1.5 s.
      const timer = window.setInterval(pull, 1500);
      const onVisible = () => {
        if (document.visibilityState === "visible") pull();
      };
      document.addEventListener("visibilitychange", onVisible);
      return () => {
        window.clearInterval(timer);
        document.removeEventListener("visibilitychange", onVisible);
        t.close();
        transport.current = null;
      };
    }, [acceptSeq, selfId]);

    // P6-1 review: when a ccxt account is active, poll ccxt get_quote for watchlist
    // rows on that exchange and the selected instruments, merged into the quote map.
    const accounts = useAccountState();
    const selectedInstruments = useMemo(
      () => [...Object.values(links.channels), ...Object.values(links.local)],
      [links],
    );
    const ccxtOverlay = useCcxtQuoteOverlay(accounts.activeKey, props.rows, selectedInstruments);
    const quotes = useMemo(
      () => mergeQuoteOverlay(props.quotes, ccxtOverlay.quotes),
      [props.quotes, ccxtOverlay.quotes],
    );

    const context = useMemo<WorkspaceContextValue>(
      () => ({
        rows: props.rows,
        quotes,
        feed: props.feed,
        feedError: props.feedError,
        liveTrading: props.liveTrading,
        ordersRefresh: props.ordersRefresh,
        bumpOrders: props.bumpOrders,
        links,
        defaultInstrument,
        ticketPriceHint,
        ticketQtyHint,
        pushTicketPrice,
        pushTicketQty,
        addAndSelect,
        select,
      }),
      [
        props.rows,
        quotes,
        props.feed,
        props.feedError,
        props.liveTrading,
        props.ordersRefresh,
        props.bumpOrders,
        links,
        defaultInstrument,
        ticketPriceHint,
        ticketQtyHint,
        pushTicketPrice,
        pushTicketQty,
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
