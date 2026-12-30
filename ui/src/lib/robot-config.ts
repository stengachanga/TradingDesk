export type AllowedTicker = { ticker: string; venue: string };

export function formatRobotTickers(items: AllowedTicker[] | undefined): string {
  return (items ?? []).map((item) => `${item.ticker} ${item.venue}`).join("\n");
}

export function parseRobotTickers(text: string): AllowedTicker[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const [ticker, venue] = line.split(/\s+/);
      return {
        ticker: (ticker ?? "").toUpperCase(),
        venue: (venue ?? "").toUpperCase(),
      };
    });
}

export function parseRobotMaxQty(text: string): number | null {
  const trimmed = text.trim();
  if (!/^[1-9][0-9]*$/.test(trimmed)) return null;
  return Number(trimmed);
}
