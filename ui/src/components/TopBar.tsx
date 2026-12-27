import { Unplug, Wifi } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { ReactNode } from "react";
import type { AppStatus } from "@/lib/status";
import {
  activeAccount,
  activeLiveTrading,
  brokerLabel,
  setActiveAccount,
  useAccountState,
} from "@/lib/accounts";

function AccountSelector() {
  const state = useAccountState();
  const active = activeAccount(state);
  return (
    <label className="flex items-center gap-1.5 text-[11px]" title={active?.accountKey ?? "Все счета"}>
      <span className="text-[var(--color-muted)]">Счёт</span>
      <select
        aria-label="Активный счёт"
        className="h-6 max-w-[168px] rounded-sm border border-[var(--color-line)] bg-[var(--color-panel-2)] px-1 text-[11px]"
        value={state.activeKey ?? ""}
        onChange={(event) => setActiveAccount(event.target.value || null)}
      >
        <option value="">Все счета</option>
        {state.accounts.map((a) => (
          <option key={a.accountKey} value={a.accountKey}>
            {brokerLabel(a.brokerId)} · {a.name}
          </option>
        ))}
      </select>
      {active && (
        <span
          data-testid="topbar-broker"
          className="whitespace-nowrap rounded-sm border border-[var(--color-line)] px-1 text-[10px] text-[var(--color-muted)]"
        >
          {brokerLabel(active.brokerId)}
        </span>
      )}
      {active && (
        <span
          className={
            active.mode === "live"
              ? "rounded-sm border border-[var(--color-ask)]/60 px-1 text-[10px] font-semibold text-[var(--color-ask)]"
              : "rounded-sm border border-[var(--color-accent)]/60 px-1 text-[10px] font-semibold text-[var(--color-accent)]"
          }
        >
          {active.mode === "live" ? "LIVE" : "SANDBOX"}
        </span>
      )}
    </label>
  );
}

type TopBarProps = {
  status: AppStatus;
  feed: "loading" | "live" | "offline";
  tokenConfigured: boolean | null;
  /** Workspace controls (V2-2), rendered between the title and status badges. */
  children?: ReactNode;
};

export function TopBar({ status, feed, tokenConfigured, children }: TopBarProps) {
  const connected = feed === "live";
  const accounts = useAccountState();
  // Per-connection live opt-in (V2-3) of the selected account, not the legacy process flag.
  const liveTrading = accounts.loaded
    ? activeLiveTrading(accounts, status.liveTrading)
    : status.liveTrading;
  return (
    <header className="flex h-11 shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3">
      <div className="flex shrink-0 items-center gap-3">
        {connected ? (
          <Wifi className="size-4 text-[var(--color-bid)]" aria-hidden />
        ) : (
          <Unplug className="size-4 text-[var(--color-accent)]" aria-hidden />
        )}
        <span className="whitespace-nowrap text-sm font-semibold tracking-tight">
          {status.product}
        </span>
        <span className="hidden text-[11px] text-[var(--color-muted)] xl:inline">
          ticker + venue · not a broker id
        </span>
      </div>
      {children}
      <div className="flex shrink-0 items-center gap-1.5">
        <AccountSelector />
        <Badge variant="accent" className="hidden 2xl:inline-flex">Sandbox</Badge>
        <Badge variant="live">
          {liveTrading ? "Sandbox live" : "Live off"}
        </Badge>
        {tokenConfigured === false && (
          <Badge variant="live">No token</Badge>
        )}
        <Badge variant={connected ? "accent" : "default"}>
          {connected
            ? "Connected"
            : feed === "loading"
              ? "Connecting"
              : "Disconnected"}
        </Badge>
      </div>
    </header>
  );
}
