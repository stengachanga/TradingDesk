import { useEffect, useRef, useState } from "react";
import { StatusBar } from "@/components/StatusBar";
import { TopBar } from "@/components/TopBar";
import { refreshAccounts } from "@/lib/accounts";
import { WorkspaceToolbar } from "@/components/WorkspaceToolbar";
import {
  WorkspaceDock,
  type WorkspaceHandle,
  type WorkspaceStatus,
} from "@/workspace/WorkspaceDock";
import { DEFAULT_PRESET_ID } from "@/workspace/presets";
import type { ApiErrorEnvelope } from "@/lib/errors";
import { indexQuotes, type LiveQuote, type QuoteBoard } from "@/lib/quotes";
import { readAppStatus, type AppStatus } from "@/lib/status";
import {
  DEFAULT_WATCHLIST_ROW,
  SAMPLE_WATCHLIST,
  type WatchlistRow,
} from "@/lib/watchlist";

const FALLBACK_STATUS: AppStatus = {
  liveTrading: false,
  engine: "loading",
  product: "Desk Terminal",
};

export default function App() {
  const [status, setStatus] = useState<AppStatus>(FALLBACK_STATUS);
  const [rows, setRows] = useState<WatchlistRow[]>(SAMPLE_WATCHLIST);
  const [selected] = useState<WatchlistRow>(DEFAULT_WATCHLIST_ROW);
  const [quotes, setQuotes] = useState<Map<string, LiveQuote>>(new Map());
  const [feed, setFeed] = useState<"loading" | "live" | "offline">("loading");
  const [feedError, setFeedError] = useState<ApiErrorEnvelope | null>(null);
  const [liveTrading, setLiveTrading] = useState(false);
  const [tokenConfigured, setTokenConfigured] = useState<boolean | null>(null);
  const [ordersRefresh, setOrdersRefresh] = useState(0);
  const [workspace, setWorkspace] = useState<WorkspaceStatus>({
    presetId: DEFAULT_PRESET_ID,
    notice: null,
  });
  const [importNotice, setImportNotice] = useState<string | null>(null);
  const dock = useRef<WorkspaceHandle>(null);

  useEffect(() => {
    let cancelled = false;
    readAppStatus().then((next) => {
      if (!cancelled) setStatus(next);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    void refreshAccounts();
    const timer = window.setInterval(() => void refreshAccounts(), 10000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    let cancelled = false;
    const pull = () => {
      fetch("/api/status")
        .then((response) => response.json())
        .then((body: { liveTrading?: boolean; tokenConfigured?: boolean }) => {
          if (!cancelled) {
            setLiveTrading(Boolean(body.liveTrading));
            if (typeof body.tokenConfigured === "boolean") {
              setTokenConfigured(body.tokenConfigured);
            }
          }
        })
        .catch(() => {
          if (!cancelled) {
            setLiveTrading(false);
            setTokenConfigured(null);
          }
        });
    };
    pull();
    const timer = window.setInterval(pull, 2000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, []);

  useEffect(() => {
    const source = new EventSource("/api/stream");
    const apply = (raw: string) => {
      const board = JSON.parse(raw) as QuoteBoard;
      setQuotes(indexQuotes(board.items));
      setFeed(board.items.length > 0 ? "live" : "loading");
      setFeedError(
        board.error
          ? {
              isError: true,
              code: "Unavailable",
              message: board.error,
              retryable: true,
            }
          : null,
      );
    };
    source.onmessage = (event) => apply(event.data);
    source.onerror = () => {
      setFeed("offline");
      setFeedError({
        isError: true,
        code: "Unavailable",
        message:
          "Поток котировок недоступен. Запустите quote_feed и проверьте токен в локальном .env.",
        retryable: true,
      });
    };
    return () => source.close();
  }, []);

  const notice = importNotice ?? workspace.notice;

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-[var(--color-bg)] text-[var(--color-text)]">
      <TopBar
        status={{ ...status, liveTrading }}
        feed={feed}
        tokenConfigured={tokenConfigured}
      >
        <WorkspaceToolbar
          presetId={workspace.presetId}
          onPreset={(id) => {
            setImportNotice(null);
            dock.current?.applyPreset(id);
          }}
          onReset={() => {
            setImportNotice(null);
            dock.current?.resetLayout();
          }}
          onAddWidget={(id) => dock.current?.addWidget(id)}
          onExport={() => dock.current?.exportWorkspace()}
          onImportFile={(file) => {
            file
              .text()
              .then((text) => {
                const result = dock.current?.importWorkspace(text);
                setImportNotice(
                  result && !result.ok
                    ? `Импорт отклонён (${result.reason ?? "неверный формат"}). Текущая раскладка не изменена.`
                    : null,
                );
              })
              .catch(() =>
                setImportNotice("Импорт отклонён: файл не прочитан."),
              );
          }}
        />
      </TopBar>
      {notice && (
        <div
          role="status"
          data-testid="workspace-notice"
          className="flex shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel-2)] px-3 py-1 text-[11px] text-[var(--color-muted)]"
        >
          <span>{notice}</span>
          <button
            type="button"
            className="px-2 text-[var(--color-text)]"
            onClick={() => {
              setImportNotice(null);
              setWorkspace((prev) => ({ ...prev, notice: null }));
            }}
          >
            Скрыть
          </button>
        </div>
      )}
      <WorkspaceDock
        ref={dock}
        rows={rows}
        setRows={setRows}
        quotes={quotes}
        feed={feed}
        feedError={feedError}
        liveTrading={liveTrading}
        ordersRefresh={ordersRefresh}
        bumpOrders={() => setOrdersRefresh((n) => n + 1)}
        defaultInstrument={selected}
        onStatus={setWorkspace}
      />
      <StatusBar status={{ ...status, liveTrading }} feed={feed} />
    </div>
  );
}
