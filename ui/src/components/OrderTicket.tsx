import { useState } from "react";
import { formatPrice, type LiveQuote } from "@/lib/quotes";

type PreviewIssue = { code: string; message: string };

type PreviewResponse = {
  ok?: boolean;
  dryRun?: boolean;
  notional?: string | null;
  issues?: PreviewIssue[];
  lot?: number;
  priceStep?: string;
  code?: string;
};

type OrderTicketProps = {
  ticker: string;
  quote?: LiveQuote;
  liveTrading: boolean;
};

export function OrderTicket({ ticker, quote, liveTrading }: OrderTicketProps) {
  const [qtyLots, setQtyLots] = useState("1");
  const [price, setPrice] = useState("");
  const [result, setResult] = useState<PreviewResponse | null>(null);
  const [pending, setPending] = useState(false);
  const [placed, setPlaced] = useState<string | null>(null);

  const suggested = quote?.ask || quote?.last || "";

  async function check() {
    setPending(true);
    try {
      const response = await fetch("/api/preview", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          ticker,
          qtyLots: Number(qtyLots),
          price: price || suggested,
        }),
      });
      setResult((await response.json()) as PreviewResponse);
    } catch {
      setResult({ code: "Unavailable", dryRun: true });
    } finally {
      setPending(false);
    }
  }

  async function place() {
    setPending(true);
    try {
      const response = await fetch("/api/place", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          ticker,
          qtyLots: Number(qtyLots),
          price: price || suggested,
        }),
      });
      const body = (await response.json()) as PreviewResponse & {
        orderId?: string;
        status?: string;
        dryRun?: boolean;
      };
      if (body.orderId) {
        setPlaced(`Песочница приняла заявку ${body.orderId}, статус ${body.status ?? ""}.`);
      } else {
        setResult(body);
      }
    } catch {
      setResult({ code: "Unavailable", dryRun: true });
    } finally {
      setPending(false);
    }
  }

  return (
    <form
      className="flex shrink-0 flex-col gap-2 border-t border-[var(--color-line)] px-3 py-2 text-[12px]"
      onSubmit={(event) => {
        event.preventDefault();
        void check();
      }}
    >
      <div className="flex flex-wrap items-end gap-2">
        <label className="flex flex-col gap-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          Лоты
          <input
            value={qtyLots}
            onChange={(event) => setQtyLots(event.target.value)}
            inputMode="numeric"
            className="h-8 w-20 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 font-mono text-[13px] text-[var(--color-text)]"
          />
        </label>
        <label className="flex flex-col gap-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          Цена
          <input
            value={price}
            placeholder={formatPrice(suggested)}
            onChange={(event) => setPrice(event.target.value)}
            className="h-8 w-28 rounded-sm border border-[var(--color-line)] bg-[var(--color-panel)] px-2 font-mono text-[13px] text-[var(--color-text)]"
          />
        </label>
        <button
          type="submit"
          disabled={pending}
          className="h-8 rounded-sm bg-[var(--color-panel-2)] px-3 font-medium text-[var(--color-text)] disabled:opacity-50"
        >
          Проверить
        </button>
        <button
          type="button"
          disabled={!liveTrading || pending || result?.ok !== true}
          title={
            liveTrading
              ? "Лимит уйдёт в песочницу, не на боевой счёт."
              : "Live выключен. Заявка в книгу не уходит."
          }
          onClick={() => void place()}
          className="h-8 rounded-sm border border-[var(--color-line)] px-3 text-[var(--color-text)] disabled:cursor-not-allowed disabled:text-[var(--color-muted)]"
        >
          Выставить
        </button>
      </div>
      {placed && (
        <p className="font-mono text-[11px] leading-snug text-[var(--color-text)]">{placed}</p>
      )}
      {result && (
        <p className="font-mono text-[11px] leading-snug text-[var(--color-muted)]">
          {result.code
            ? `Ошибка ${result.code}. Проверка остаётся dry-run.`
            : result.ok
              ? `Проверка прошла. Сумма ${result.notional ?? "—"}, лот ${result.lot}, шаг ${result.priceStep}. Заявка не отправлена.`
              : (result.issues ?? [])
                  .map((issue) => `${issue.code}: ${issue.message}`)
                  .join(" ")}
        </p>
      )}
    </form>
  );
}
