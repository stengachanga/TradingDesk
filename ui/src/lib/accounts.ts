/**
 * Active account context (V2-3). The active accountKey
 * (connectionId:brokerId:accountId) is shared by TopBar, OrderTicket, Blotter,
 * Portfolio and W-connections. It is persisted without secrets.
 */
import { useSyncExternalStore } from "react";

export type AccountChoice = {
  accountKey: string;
  connectionId: string;
  brokerId: string;
  accountId: string;
  name: string;
  mode: "sandbox" | "live" | string;
  liveTrading: boolean;
};

export type ConnectionInfo = {
  connectionId: string;
  brokerId: string;
  mode: string;
  label: string;
  isDefault: boolean;
  tokenConfigured: boolean;
  liveEnabled: boolean;
  liveTrading: boolean;
  status: string;
};

const STORAGE_KEY = "tradingdesk.activeAccount.v1";

type State = {
  accounts: AccountChoice[];
  connections: ConnectionInfo[];
  /** null = «Все счета» (read views aggregate; trading needs a concrete account). */
  activeKey: string | null;
  loaded: boolean;
};

function readStored(): string | null {
  try {
    return window.localStorage.getItem(STORAGE_KEY);
  } catch {
    return null;
  }
}

let state: State = { accounts: [], connections: [], activeKey: null, loaded: false };
const listeners = new Set<() => void>();

function emit(next: State) {
  state = next;
  for (const l of listeners) l();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useAccountState(): State {
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => state,
  );
}

export function activeAccount(s: State): AccountChoice | null {
  if (!s.activeKey) return null;
  return s.accounts.find((a) => a.accountKey === s.activeKey) ?? null;
}

export function setActiveAccount(key: string | null) {
  try {
    if (key) window.localStorage.setItem(STORAGE_KEY, key);
    else window.localStorage.removeItem(STORAGE_KEY);
  } catch {
    /* ignore */
  }
  emit({ ...state, activeKey: key });
}

export async function refreshAccounts(): Promise<void> {
  try {
    const [accResp, connResp] = await Promise.all([
      fetch("/api/accounts"),
      fetch("/api/connections"),
    ]);
    const accBody = (await accResp.json()) as {
      items?: Array<{
        accountId: string;
        name?: string;
        accountKey?: string;
        connectionId?: string;
        brokerId?: string;
        mode?: string;
        liveTrading?: boolean;
      }>;
    };
    const connBody = (await connResp.json()) as { items?: ConnectionInfo[] };
    const accounts: AccountChoice[] = (accBody.items ?? [])
      .filter((a) => a.accountKey)
      .map((a) => ({
        accountKey: a.accountKey!,
        connectionId: a.connectionId ?? a.accountKey!.split(":")[0],
        brokerId: a.brokerId ?? "tinvest",
        accountId: a.accountId,
        name: a.name || a.accountId,
        mode: a.mode ?? "sandbox",
        liveTrading: Boolean(a.liveTrading),
      }));
    let activeKey = state.loaded ? state.activeKey : readStored();
    if (activeKey && !accounts.some((a) => a.accountKey === activeKey)) {
      activeKey = accounts[0]?.accountKey ?? null;
    }
    if (!activeKey && !state.loaded && accounts.length > 0 && readStored() !== "__all__") {
      activeKey = accounts[0].accountKey;
    }
    emit({
      accounts,
      connections: connResp.ok ? (connBody.items ?? []) : state.connections,
      activeKey,
      loaded: true,
    });
  } catch {
    emit({ ...state, loaded: true });
  }
}

export function brokerLabel(brokerId: string): string {
  switch (brokerId) {
    case "tinvest":
      return "T-Invest";
    case "finam":
      return "Финам";
    case "alor":
      return "Алор";
    default:
      return brokerId;
  }
}

export type BrokerChoice = "tinvest" | "finam" | "alor";

export const BROKER_CHOICES: Array<{ id: BrokerChoice; label: string }> = [
  { id: "tinvest", label: "T-Invest" },
  { id: "finam", label: "Финам" },
  { id: "alor", label: "Алор" },
];

/** Alor contour: sandbox = dev/test (apidev.alor.ru), live = production (api.alor.ru). */
export type AlorContour = "sandbox" | "live";

/** Broker of an accountKey `connectionId:brokerId:accountId`. */
export function brokerOfAccountKey(accountKey?: string | null): string | null {
  if (!accountKey) return null;
  const parts = accountKey.split(":");
  return parts.length === 3 ? parts[1] : null;
}

export type ConnectionFormInput = {
  connectionId: string;
  brokerId: BrokerChoice;
  label: string;
  token: string;
  clientId?: string;
  endpoint?: string;
  /** Alor only. */
  mode?: AlorContour;
  authEndpoint?: string;
};

/** Body of POST /api/connections. Empty optional fields are omitted; the token is never stored by the UI. */
export function buildConnectionRequest(input: ConnectionFormInput): Record<string, string> {
  const body: Record<string, string> = {
    connectionId: input.connectionId.trim(),
    brokerId: input.brokerId,
    mode: "sandbox",
  };
  if (input.label.trim()) body.label = input.label.trim();
  if (input.token.trim()) body.token = input.token.trim();
  if (input.brokerId === "finam") {
    if (input.clientId?.trim()) body.clientId = input.clientId.trim();
    if (input.endpoint?.trim()) body.endpoint = input.endpoint.trim();
  }
  if (input.brokerId === "alor") {
    if (input.mode === "live") body.mode = "live";
    if (input.clientId?.trim()) body.portfolio = input.clientId.trim();
    if (input.endpoint?.trim()) body.endpoint = input.endpoint.trim();
    if (input.authEndpoint?.trim()) body.authEndpoint = input.authEndpoint.trim();
  }
  return body;
}

/**
 * Cross-broker canonical key (C5): ISIN + venue when ISIN is valid, else ticker + venue.
 * Finam MIC `MISX` is the public venue `MOEX`, so SBER at T-Invest and SBER@MISX at
 * Finam share `isin:RU0009029540@MOEX`.
 */
export function canonicalInstrumentKey(input: {
  ticker: string;
  venue?: string | null;
  isin?: string | null;
}): string {
  const venue = publicVenue(input.venue ?? "MOEX");
  const isin = (input.isin ?? "").trim().toUpperCase();
  if (/^[A-Z]{2}[A-Z0-9]{9}[0-9]$/.test(isin)) return `isin:${isin}@${venue}`;
  return `tv:${input.ticker.trim().toUpperCase()}@${venue}`;
}

export function publicVenue(venueOrMic: string): string {
  const v = venueOrMic.trim().toUpperCase();
  return v === "MISX" || v === "TQBR" || v === "" ? "MOEX" : v;
}

/** Finam broker symbol `ticker@mic` for a public ticker + venue. */
export function finamSymbol(ticker: string, venue?: string | null): string {
  const t = ticker.trim().toUpperCase();
  if (t.includes("@")) return t;
  const v = publicVenue(venue ?? "MOEX");
  return `${t}@${v === "MOEX" ? "MISX" : v}`;
}

/** Merge multi-account rows; rows keep their brokerId for badges. */
export function mergeByAccount<T extends { accountKey?: string | null; brokerId?: string | null }>(
  groups: T[][],
): Array<T & { brokerId: string | null }> {
  return groups.flat().map((row) => ({
    ...row,
    brokerId: row.brokerId ?? brokerOfAccountKey(row.accountKey),
  }));
}
