import { Unplug, Wifi } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { ReactNode } from "react";
import type { AppStatus } from "@/lib/status";

type TopBarProps = {
  status: AppStatus;
  feed: "loading" | "live" | "offline";
  tokenConfigured: boolean | null;
  /** Workspace controls (V2-2), rendered between the title and status badges. */
  children?: ReactNode;
};

export function TopBar({ status, feed, tokenConfigured, children }: TopBarProps) {
  const connected = feed === "live";
  return (
    <header className="flex h-11 shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3">
      <div className="flex items-center gap-3">
        {connected ? (
          <Wifi className="size-4 text-[var(--color-bid)]" aria-hidden />
        ) : (
          <Unplug className="size-4 text-[var(--color-accent)]" aria-hidden />
        )}
        <span className="text-sm font-semibold tracking-tight">
          {status.product}
        </span>
        <span className="hidden text-[11px] text-[var(--color-muted)] sm:inline">
          ticker + venue · not a broker id
        </span>
      </div>
      {children}
      <div className="flex items-center gap-2">
        <Badge variant="accent">Sandbox</Badge>
        <Badge variant="live">
          {status.liveTrading ? "Sandbox live" : "Live off"}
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
