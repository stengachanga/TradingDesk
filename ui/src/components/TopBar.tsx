import { Unplug } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { AppStatus } from "@/lib/status";

type TopBarProps = {
  status: AppStatus;
};

export function TopBar({ status }: TopBarProps) {
  return (
    <header className="flex h-11 shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3">
      <div className="flex items-center gap-3">
        <Unplug className="size-4 text-[var(--color-accent)]" aria-hidden />
        <span className="text-sm font-semibold tracking-tight">
          {status.product}
        </span>
        <span className="hidden text-[11px] text-[var(--color-muted)] sm:inline">
          ticker + venue · not a broker id
        </span>
      </div>
      <div className="flex items-center gap-2">
        <Badge variant="accent">Sandbox</Badge>
        <Badge variant="live">{status.liveTrading ? "Sandbox live" : "Live off"}</Badge>
        <Badge>Disconnected</Badge>
      </div>
    </header>
  );
}
