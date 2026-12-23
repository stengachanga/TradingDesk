import { useEffect, useState } from "react";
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

/** The exact order a preview was run for, so a changed ticket needs a new check. */
type PreviewKey = string;

function previewKey(ticker: string, qtyLots: string, price: string): PreviewKey {
  return JSON.stringify([ticker, qtyLots.trim(), price.trim()]);
}

export function OrderTicket({ ticker, quote, liveTrading }: OrderTicketProps) {
  const [qtyLots, setQtyLots] = useState("1");
  const [price, setPrice] = useState("");
  const [result, setResult] = useState<PreviewResponse | null>(null);
  const [checkedKey, setCheckedKey] = useState<PreviewKey | null>(null);
  const [pending, setPending] = useState(false);
  const [placed, setPlaced] = useState<string | null>(null);

  const suggested = quote?.ask || quote?.last || "";
  const effectivePrice = price || suggested;
  const currentKey = previewKey(ticker, qtyLots, effectivePrice);

  // Another instrument is another order: drop the old check and placement note.
  useEffect(() => {
    setResult(null);
    setCheckedKey(null);
    setPlaced(null);
  }, [ticker]);

  const previewOk = result?.ok === true && checkedKey === currentKey;
  const canPlace = liveTrading && previewOk && !pending;

  const placeHint = !liveTrading
    ? "«Выставить» недоступно: live песочницы выключен. Нужен quote_feed с TINVEST_SANDBOX_LIVE=1."
    : !previewOk
      ? "«Выставить» станет доступно после успешной проверки «Проверить» для текущих лотов и цены."
      : "«Выставить» отправит этот лимит в песочницу, не на боевой счёт.";

  async function check() {
    setPending(true);
    setPlaced(null);
    const key = currentKey;
    try {
      const response = await fetch("/api/preview", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          ticker,
          qtyLots: Number(qtyLots),
          price: effectivePrice,
        }),
      });
      setResult((await response.json()) as PreviewResponse);
      setCheckedKey(key);
    } catch {
      setResult({ code: "Unavailable", dryRun: true });
      setCheckedKey(null);
    } finally {
      setPending(false);
    }
  }

  async function place() {
    if (!canPlace) return;
    setPending(true);
    setPlaced(null);
    try {
      const response = await fetch("/api/place", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          ticker,
          qtyLots: Number(qtyLots),
          price: effectivePrice,
        }),
      });
      const body = (await response.json()) as PreviewResponse & {
        orderId?: string;
        status?: string;
        dryRun?: boolean;
      };
      if (body.orderId) {
        setResult(null);
        setCheckedKey(null);
        setPlaced(
          `Песочница приняла заявку ${body.orderId}, статус ${body.status ?? "new"}. Исполнение только внутри песочницы.`,
        );
      } else {
        setPlaced(null);
        setResult(body);
        setCheckedKey(null);
      }
    } catch {
      setResult({ code: "Unavailable", dryRun: true });
      setCheckedKey(null);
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
          disabled={!canPlace}
          title={placeHint}
          aria-describedby="place-hint"
          onClick={() => void place()}
          className="h-8 rounded-sm border border-[var(--color-line)] px-3 text-[var(--color-text)] disabled:cursor-not-allowed disabled:text-[var(--color-muted)]"
        >
          {pending ? "Отправляю…" : "Выставить"}
        </button>
      </div>
      <p id="place-hint" className="text-[11px] leading-snug text-[var(--color-muted)]">
        {placeHint}
      </p>
      {placed && (
        <p className="font-mono text-[11px] leading-snug text-[var(--color-text)]">{placed}</p>
      )}
      {result && (
        <p className="font-mono text-[11px] leading-snug text-[var(--color-muted)]">
          {(result.issues ?? []).length > 0
            ? result.issues!.map((issue) => `${issue.code}: ${issue.message}`).join(" ")
            : result.code
              ? `Ошибка ${result.code}. Заявка не отправлена.`
              : result.ok && checkedKey !== currentKey
                ? "Лоты, цена или бумага изменились после проверки. Нажмите «Проверить» ещё раз."
                : result.ok
                  ? `Проверка прошла. Сумма ${result.notional ?? "—"}, лот ${result.lot}, шаг ${result.priceStep}. Заявка не отправлена.${
                      liveTrading ? " Нажмите «Выставить», чтобы отправить лимит в песочницу." : ""
                    }`
                  : "Проверка не прошла."}
        </p>
      )}
    </form>
  );
}
