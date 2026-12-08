export type WatchlistRow = {
  ticker: string;
  venue: string;
  name: string;
};

/** Placeholder symbols. Quotes are empty until a broker adapter exists. */
export const SAMPLE_WATCHLIST: WatchlistRow[] = [
  { ticker: "SBER", venue: "MOEX", name: "Sberbank" },
  { ticker: "GAZP", venue: "MOEX", name: "Gazprom" },
  { ticker: "LKOH", venue: "MOEX", name: "Lukoil" },
  { ticker: "GMKN", venue: "MOEX", name: "Nornickel" },
  { ticker: "YDEX", venue: "MOEX", name: "Yandex" },
  { ticker: "T", venue: "MOEX", name: "T-Technologies" },
];

export const DEFAULT_WATCHLIST_ROW: WatchlistRow = SAMPLE_WATCHLIST[0] ?? {
  ticker: "SBER",
  venue: "MOEX",
  name: "Sberbank",
};

export function instrumentLabel(row: WatchlistRow): string {
  return `${row.ticker} · ${row.venue}`;
}
