/** W-pnl-attribution: FIFO P&L and income breakdown by currency and instrument (V2-7). */
import { useState } from "react";
import { formatDecimal, formatMoney, signTone } from "@/lib/analytics";
import { AnalyticsToolbar, WidgetState, toneClass, useAnalyticsData } from "./shared";

type Breakdown = {
  currency: string;
  realizedPnl: string;
  unrealizedPnl: string;
  dividends: string;
  coupons: string;
  fees: string;
  taxes: string;
  otherIncome: string;
  netIncome: string;
};
type Instrument = {
  accountKey: string;
  instrument: string;
  ticker: string;
  venue: string;
  currency: string;
  realizedPnl: string;
  unrealizedPnl: string | null;
  unrealizedMethod: string | null;
  quantityOpen: string;
  dividends: string;
  coupons: string;
  fees: string;
  taxes: string;
};
type Pnl = {
  method: string;
  byCurrency: Breakdown[];
  instruments: Instrument[];
  unmatchedSellQuantity: string;
  notes: string[];
};

const PARTS: Array<[keyof Breakdown, string]> = [
  ["realizedPnl", "Реализованный"],
  ["unrealizedPnl", "Нереализованный"],
  ["dividends", "Дивиденды"],
  ["coupons", "Купоны"],
  ["otherIncome", "Прочий доход"],
  ["fees", "Комиссии"],
  ["taxes", "Налоги"],
];

function sumDecimal(a: string, b: string): string {
  // Exact sum of two decimal strings via scaled integers.
  const scale = Math.max((a.split(".")[1] ?? "").length, (b.split(".")[1] ?? "").length);
  const toInt = (s: string) => {
    const neg = s.startsWith("-");
    const [i, f = ""] = s.replace(/^[+-]/, "").split(".");
    const v = BigInt(i + f.padEnd(scale, "0") || "0");
    return neg ? -v : v;
  };
  try {
    const v = toInt(a || "0") + toInt(b || "0");
    const neg = v < 0n;
    const digits = (neg ? -v : v).toString().padStart(scale + 1, "0");
    const int = scale ? digits.slice(0, -scale) : digits;
    const frac = scale ? digits.slice(-scale).replace(/0+$/, "") : "";
    return (neg ? "-" : "") + int + (frac ? "." + frac : "");
  } catch {
    return a;
  }
}

export function PnlAttribution() {
  const { data, error, loading } = useAnalyticsData<Pnl>("pnl");
  const [tab, setTab] = useState<"currency" | "instruments">("currency");
  const maxAbs = Math.max(
    1e-9,
    ...(data?.byCurrency ?? []).flatMap((b) => PARTS.map(([k]) => Math.abs(Number(b[k]) || 0))),
  );
  return (
    <section className="flex h-full min-h-0 flex-col" data-analytics-widget="pnl">
      <AnalyticsToolbar />
      <WidgetState loading={loading} error={error}>
        {data && (
          <>
            <div className="flex h-6 shrink-0 items-center gap-1 px-2 text-[10px]">
              {(["currency", "instruments"] as const).map((t) => (
                <button
                  key={t}
                  type="button"
                  onClick={() => setTab(t)}
                  className={
                    "rounded-sm px-1.5 font-semibold " +
                    (tab === t ? "bg-[var(--color-panel-2)] text-[var(--color-text)]" : "text-[var(--color-muted)] hover:text-[var(--color-text)]")
                  }
                >
                  {t === "currency" ? "По валютам" : "По инструментам"}
                </button>
              ))}
              <span className="ml-auto truncate text-[var(--color-muted)]">метод FIFO</span>
            </div>
            <div className="min-h-0 flex-1 overflow-auto px-2 pb-1">
              {data.byCurrency.length === 0 && data.instruments.length === 0 ? (
                <div className="py-2 text-[12px] text-[var(--color-muted)]">Нет операций для расчёта P&L.</div>
              ) : tab === "currency" ? (
                <div className="flex flex-col gap-2">
                  {data.byCurrency.map((b) => (
                    <div key={b.currency}>
                      <div className="flex items-baseline justify-between text-[11px]">
                        <span className="font-semibold">{b.currency}</span>
                        <span className={"font-mono " + toneClass(signTone(b.netIncome))} title="Чистый итог">
                          {formatMoney(b.netIncome, b.currency, true)}
                        </span>
                      </div>
                      {PARTS.map(([k, label]) => {
                        const v = b[k] as string;
                        const n = Number(v) || 0;
                        const width = (Math.abs(n) / maxAbs) * 50;
                        return (
                          <div
                            key={k}
                            className="grid grid-cols-[96px_1fr_auto] items-center gap-1 text-[11px]"
                            title={label + ": " + formatMoney(v, b.currency, true)}
                          >
                            <span className="truncate text-[var(--color-muted)]">{label}</span>
                            <span className="relative h-2">
                              <span className="absolute inset-y-0 left-1/2 w-px bg-[var(--color-line)]" />
                              <span
                                className="absolute inset-y-0 rounded-[1px]"
                                style={{
                                  left: n < 0 ? 50 - width + "%" : "50%",
                                  width: width + "%",
                                  background: n < 0 ? "#e05d5d" : "#3ecf8e",
                                }}
                              />
                            </span>
                            <span className={"whitespace-nowrap text-right font-mono " + toneClass(signTone(v))}>
                              {formatMoney(v, b.currency, true)}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  ))}
                </div>
              ) : (
                <table className="w-full text-[11px]">
                  <thead className="text-[10px] text-[var(--color-muted)]">
                    <tr>
                      <th className="py-0.5 text-left font-normal">Инструмент</th>
                      <th className="py-0.5 text-right font-normal">Реал.</th>
                      <th className="py-0.5 text-right font-normal">Нереал.</th>
                      <th className="py-0.5 text-right font-normal">Дивид./куп.</th>
                    </tr>
                  </thead>
                  <tbody>
                    {data.instruments.map((i) => (
                      <tr
                        key={i.accountKey + i.instrument}
                        className="border-t border-[var(--color-line)]/50"
                        title={
                          i.instrument +
                          " · комиссии " +
                          formatMoney(i.fees, i.currency) +
                          " · налоги " +
                          formatMoney(i.taxes, i.currency) +
                          (i.unrealizedMethod ? " · нереализованный: " + i.unrealizedMethod : "")
                        }
                      >
                        <td className="max-w-0 truncate py-0.5">
                          {i.ticker || (i.instrument && i.instrument !== "@" ? i.instrument : "Без инструмента")}
                          {i.venue && <span className="ml-1 text-[var(--color-muted)]">{i.venue}</span>}
                        </td>
                        <td className={"whitespace-nowrap py-0.5 text-right font-mono " + toneClass(signTone(i.realizedPnl))}>
                          {formatMoney(i.realizedPnl, i.currency, true)}
                        </td>
                        <td className={"whitespace-nowrap py-0.5 text-right font-mono " + toneClass(signTone(i.unrealizedPnl))}>
                          {i.unrealizedPnl === null ? "—" : formatMoney(i.unrealizedPnl, i.currency, true)}
                        </td>
                        <td className="whitespace-nowrap py-0.5 text-right font-mono">
                          {formatMoney(sumDecimal(i.dividends, i.coupons), i.currency)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
              {Number(data.unmatchedSellQuantity) !== 0 && (
                <div className="mt-1 text-[10px] text-[#f0c674]" data-analytics-notice="unmatched">
                  Продажи без лотов в истории: {formatDecimal(data.unmatchedSellQuantity)} — не входят в P&L.
                </div>
              )}
            </div>
          </>
        )}
      </WidgetState>
    </section>
  );
}
