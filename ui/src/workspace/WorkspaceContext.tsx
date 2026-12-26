import { createContext, useContext } from "react";
import type { ApiErrorEnvelope } from "@/lib/errors";
import type { LiveQuote } from "@/lib/quotes";
import type { WatchlistRow } from "@/lib/watchlist";
import type { InstrumentRef, LinkChannel, LinkState } from "./linking";

export type FeedState = "loading" | "live" | "offline";

export type WorkspaceContextValue = {
  rows: WatchlistRow[];
  quotes: Map<string, LiveQuote>;
  feed: FeedState;
  feedError: ApiErrorEnvelope | null;
  liveTrading: boolean;
  ordersRefresh: number;
  bumpOrders: () => void;
  links: LinkState;
  defaultInstrument: InstrumentRef;
  /** Add to watchlist if new, then publish to the panel's link channel. */
  addAndSelect: (panelId: string, link: LinkChannel, row: WatchlistRow) => void;
  select: (panelId: string, link: LinkChannel, row: WatchlistRow) => void;
};

export const WorkspaceContext = createContext<WorkspaceContextValue | null>(
  null,
);

export function useWorkspace(): WorkspaceContextValue {
  const value = useContext(WorkspaceContext);
  if (!value) throw new Error("WorkspaceContext is missing");
  return value;
}
