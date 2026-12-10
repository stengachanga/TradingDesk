import type { AppStatus } from "@/lib/status";

type StatusBarProps = {
  status: AppStatus;
  feed: "loading" | "live" | "offline";
};

export function StatusBar({ status, feed }: StatusBarProps) {
  return (
    <footer className="flex h-8 shrink-0 items-center justify-between gap-3 border-t border-[var(--color-line)] bg-[var(--color-panel)] px-3 font-mono text-[11px] text-[var(--color-muted)]">
      <div className="flex min-w-0 items-center gap-3">
        <span className={status.liveTrading ? "text-[var(--color-bid)]" : "text-[var(--color-ask)]"}>
          {status.liveTrading ? "SANDBOX LIVE" : "LIVE OFF"}
        </span>
        <span className="hidden sm:inline">dry-run default</span>
        <span className="truncate">{status.engine}</span>
        <span>{feed === "live" ? "sandbox stream" : feed}</span>
      </div>
      <span className="hidden shrink-0 md:inline">no broker · no secrets in repo</span>
    </footer>
  );
}
