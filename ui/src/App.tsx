import { useEffect, useState } from "react";
import { ChartPane } from "@/components/ChartPane";
import { StatusBar } from "@/components/StatusBar";
import { TopBar } from "@/components/TopBar";
import { Watchlist } from "@/components/Watchlist";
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
  const [selected, setSelected] = useState<WatchlistRow>(DEFAULT_WATCHLIST_ROW);

  useEffect(() => {
    let cancelled = false;
    readAppStatus().then((next) => {
      if (!cancelled) setStatus(next);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <div className="flex h-full min-h-0 flex-col bg-[var(--color-bg)]">
      <TopBar status={status} />
      <div className="grid min-h-0 flex-1 grid-cols-1 md:grid-cols-[300px_minmax(0,1fr)]">
        <Watchlist
          rows={SAMPLE_WATCHLIST}
          selected={selected}
          onSelect={setSelected}
        />
        <ChartPane instrument={selected} />
      </div>
      <StatusBar status={status} />
    </div>
  );
}
