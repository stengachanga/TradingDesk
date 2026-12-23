import type { ApiErrorEnvelope } from "@/lib/errors";
import { cn } from "@/lib/utils";

type ErrorBannerProps = {
  error: ApiErrorEnvelope;
  onRetry?: () => void;
  className?: string;
};

export function ErrorBanner({ error, onRetry, className }: ErrorBannerProps) {
  return (
    <div
      role="alert"
      className={cn(
        "flex items-center justify-between gap-2 border-b border-[var(--color-ask)]/30 bg-[var(--color-ask)]/10 px-3 py-1.5 text-[11px] leading-snug",
        className,
      )}
    >
      <div className="flex min-w-0 items-baseline gap-2">
        <span className="shrink-0 rounded-sm border border-[var(--color-ask)]/50 bg-[var(--color-ask)]/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--color-ask)]">
          {error.code}
        </span>
        <span className="text-[var(--color-text)]">{error.message}</span>
      </div>
      {error.retryable && onRetry && (
        <button
          type="button"
          onClick={onRetry}
          className="shrink-0 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 py-0.5 text-[10px] font-medium text-[var(--color-text)] hover:bg-[var(--color-panel-2)]"
        >
          Повторить
        </button>
      )}
    </div>
  );
}
