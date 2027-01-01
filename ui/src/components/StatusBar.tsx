import { activeLiveTrading, useAccountState } from "@/lib/accounts";
import type { AppStatus } from "@/lib/status";

type StatusBarProps = {
  status: AppStatus;
  feed: "loading" | "live" | "offline";
  adapterNotice?: string | null;
};

export function StatusBar({ status, feed, adapterNotice }: StatusBarProps) {
  const accounts = useAccountState();
  const liveTrading = accounts.loaded
    ? activeLiveTrading(accounts, status.liveTrading)
    : status.liveTrading;
  return (
    <footer className="flex h-8 shrink-0 items-center justify-between gap-3 border-t border-[var(--color-line)] bg-[var(--color-panel)] px-3 font-mono text-[11px] text-[var(--color-muted)]">
      <div className="flex min-w-0 items-center gap-3">
        <span className={liveTrading ? "text-[var(--color-bid)]" : "text-[var(--color-ask)]"}>
          {liveTrading ? "SANDBOX LIVE" : "LIVE OFF"}
        </span>
        <span className="hidden sm:inline">dry-run default</span>
        <span className="truncate">{status.engine}</span>
        <span>{feed === "live" ? "sandbox stream" : feed}</span>
        {adapterNotice ? <span className="truncate text-[var(--color-ask)]">{adapterNotice}</span> : null}
      </div>
      <span className="hidden shrink-0 md:inline">no broker · no secrets in repo</span>
    </footer>
  );
}
