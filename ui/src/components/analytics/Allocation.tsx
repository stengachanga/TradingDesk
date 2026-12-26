/** W-allocation: allocation donut and concentration (V2-7), own SVG, no extra deps. */
import { useState } from "react";
import { ASSET_CLASS_LABELS, formatDecimal, formatMoney, formatPct } from "@/lib/analytics";
import { AnalyticsToolbar, Notices, WidgetState, useAnalyticsData } from "./shared";

type Slice = { key: string; label: string; value: string | null; weightPct: string | null; currency?: string | null };
type Group = { dimension: string; items: Slice[]; total: string | null; weightSumPct: string | null; complete: boolean };
type Allocation = {
  accountKeys: string[];
  baseCurrency: string;
  asOf?: string | null;
  byAssetClass: Group;
  bySector: Group;
  byCurrency: Group;
  byAccount: Group;
  byBroker: Group;
  byTicker: Group;
  hhi: string | null;
  topN: number;
  topNWeightPct: string | null;
  positionsCount: number;
  fxComplete?: boolean;
  missingFx?: Array<{ currency: string; baseCurrency: string; date: string }>;
};

const DIMENSIONS = [
  ["byAssetClass", "Класс"],
  ["bySector", "Сектор"],
  ["byCurrency", "Валюта"],
  ["byTicker", "Тикер"],
  ["byAccount", "Счёт"],
  ["byBroker", "Брокер"],
] as const;
type Dimension = (typeof DIMENSIONS)[number][0];

const COLORS = ["#3d9cf0", "#3ecf8e", "#f0b43d", "#b07cf0", "#e05d5d", "#4fd1c5", "#f08c3d", "#8b95a5", "#d66fb0", "#7f9cf5"];

function sliceLabel(dim: Dimension, s: Slice): string {
  if (dim === "byAssetClass") return ASSET_CLASS_LABELS[s.key] ?? s.label ?? s.key;
  return s.label || s.key;
}

export function Allocation() {
  const { data, error, loading } = useAnalyticsData<Allocation>("allocation");
  const [dim, setDim] = useState<Dimension>("byAssetClass");
  const [hover, setHover] = useState<number | null>(null);
  const group = data ? data[dim] : null;
  const items = (group?.items ?? []).filter((s) => s.weightPct !== null);
  const cur = data?.baseCurrency ?? "RUB";

  // Donut geometry.
  const R = 42;
  const C = 2 * Math.PI * R;
  let offset = 0;
  const arcs = items.map((s, i) => {
    const w = Math.max(0, Number(s.weightPct)) / 100;
    const arc = { i, dash: w * C, offset, color: COLORS[i % COLORS.length] };
    offset += w * C;
    return arc;
  });
  const hovered = hover !== null ? items[hover] : null;

  return (
    <section className="flex h-full min-h-0 flex-col" data-analytics-widget="allocation">
      <AnalyticsToolbar />
      <Notices payload={data ? { ...data, accountKeys: data.accountKeys } : null} />
      <WidgetState loading={loading} error={error}>
        {data && (
          <>
            <div className="flex h-6 shrink-0 items-center gap-0.5 overflow-hidden px-2">
              {DIMENSIONS.map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  data-allocation-dimension={id}
                  onClick={() => {
                    setDim(id);
                    setHover(null);
                  }}
                  className={
                    "shrink-0 rounded-sm px-1.5 text-[10px] font-semibold " +
                    (dim === id ? "bg-[var(--color-panel-2)] text-[var(--color-text)]" : "text-[var(--color-muted)] hover:text-[var(--color-text)]")
                  }
                >
                  {label}
                </button>
              ))}
            </div>
            <div className="@container flex min-h-0 flex-1 gap-2 overflow-hidden px-2 pb-1">
              <div className="relative flex w-[96px] shrink-0 items-center justify-center @[300px]:w-[112px]">
                <svg viewBox="0 0 112 112" className="h-auto max-h-full w-full" role="img" aria-label="Диаграмма аллокации">
                  <circle cx="56" cy="56" r={R} fill="none" stroke="#161c25" strokeWidth="14" />
                  {arcs.map((a) => (
                    <circle
                      key={a.i}
                      cx="56"
                      cy="56"
                      r={R}
                      fill="none"
                      stroke={a.color}
                      strokeWidth={hover === a.i ? 18 : 14}
                      strokeDasharray={a.dash + " " + (C - a.dash)}
                      strokeDashoffset={-a.offset}
                      transform="rotate(-90 56 56)"
                      opacity={hover === null || hover === a.i ? 1 : 0.45}
                      onMouseEnter={() => setHover(a.i)}
                      onMouseLeave={() => setHover(null)}
                      style={{ cursor: "default" }}
                    />
                  ))}
                  <text x="56" y="53" textAnchor="middle" fill="#e7edf5" fontSize="9.5" fontFamily="monospace">
                    {hovered ? formatPct(hovered.weightPct, false) : formatMoney(group?.total ?? null, cur)}
                  </text>
                  <text x="56" y="66" textAnchor="middle" fill="#8b95a5" fontSize="8">
                    {hovered ? sliceLabel(dim, hovered).slice(0, 16) : group?.total ? "итого" : "нет данных"}
                  </text>
                </svg>
              </div>
              <div className="min-h-0 min-w-0 flex-1 overflow-auto">
                {items.length === 0 ? (
                  <div className="py-2 text-[12px] text-[var(--color-muted)]">
                    {group && !group.complete ? "Аллокация неполная: нет курса валют." : "Нет данных аллокации."}
                  </div>
                ) : (
                  <ul className="flex flex-col text-[11px]">
                    {items.map((s, i) => (
                      <li
                        key={s.key}
                        onMouseEnter={() => setHover(i)}
                        onMouseLeave={() => setHover(null)}
                        className={
                          "flex items-center gap-1.5 border-b border-[var(--color-line)]/50 py-0.5 " +
                          (hover === i ? "bg-[var(--color-panel-2)]" : "")
                        }
                        title={sliceLabel(dim, s) + ": " + formatMoney(s.value, cur) + ", " + formatPct(s.weightPct, false)}
                      >
                        <span className="inline-block h-2 w-2 shrink-0 rounded-[2px]" style={{ background: COLORS[i % COLORS.length] }} />
                        <span className="min-w-0 flex-1 truncate text-[var(--color-text)]">{sliceLabel(dim, s)}</span>
                        <span className="hidden shrink-0 whitespace-nowrap font-mono text-[var(--color-muted)] @[460px]:inline">{formatMoney(s.value, cur)}</span>
                        <span className="w-[52px] shrink-0 whitespace-nowrap text-right font-mono text-[var(--color-text)]">
                          {formatPct(s.weightPct, false)}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
            <div className="flex h-6 shrink-0 items-center gap-3 overflow-hidden border-t border-[var(--color-line)] px-2 text-[10px] text-[var(--color-muted)]">
              <span className="truncate">
                HHI <span className="font-mono text-[var(--color-text)]">{formatDecimal(data.hhi, { maxFraction: 4 })}</span>
              </span>
              <span className="truncate">
                Top-{data.topN}{" "}
                <span className="font-mono text-[var(--color-text)]">
                  {data.topNWeightPct ? formatPct(data.topNWeightPct, false) : "—"}
                </span>
              </span>
              {data.asOf && <span className="ml-auto shrink-0">снимок {data.asOf}</span>}
            </div>
          </>
        )}
      </WidgetState>
    </section>
  );
}
