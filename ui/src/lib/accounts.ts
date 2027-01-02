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
  /** ccxt only: false when the exchange has no testnet; null/absent when unknown. */
  sandboxTrading?: boolean | null;
};

export type ConnectionInfo = {
  connectionId: string;
  brokerId: string;
  mode: string;
  label: string;
  isDefault: boolean;
  tokenConfigured: boolean;
  /** memory | os-keychain | env; absent when no token. */
  tokenSource?: string | null;
  liveEnabled: boolean;
  liveTrading: boolean;
  /** Finam only: the confirmed demo account live is limited to. */
  demoAccountId?: string | null;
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
        sandboxTrading?: boolean | null;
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
        ...(typeof a.sandboxTrading === "boolean" || a.brokerId === "ccxt"
          ? { sandboxTrading: typeof a.sandboxTrading === "boolean" ? a.sandboxTrading : null }
          : {}),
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
    case "transaq":
      return "TRANSAQ";
    case "quik":
      return "QUIK";
    case "ccxt":
      return "Крипта (ccxt)";
    default:
      return brokerId;
  }
}

export type BrokerChoice = "tinvest" | "finam" | "alor" | "transaq" | "quik" | "ccxt";

export const BROKER_CHOICES: Array<{ id: BrokerChoice; label: string }> = [
  { id: "tinvest", label: "T-Invest" },
  { id: "finam", label: "Финам" },
  { id: "alor", label: "Алор" },
  { id: "transaq", label: "TRANSAQ" },
  { id: "quik", label: "QUIK" },
  { id: "ccxt", label: "Крипта (ccxt)" },
];

/** Alor contour: sandbox = dev/test (apidev.alor.ru), live = production (api.alor.ru). */
export type AlorContour = "sandbox" | "live";

/** Broker of an accountKey `connectionId:brokerId:accountId`. */
/**
 * Split `connectionId:brokerId:accountId`. connectionId and brokerId never contain
 * ':', so only the first two colons separate parts and accountId may contain ':'
 * (Finam ids such as TRQD05:123456, v2.0.1).
 */
export function splitAccountKey(
  accountKey?: string | null,
): { connectionId: string; brokerId: string; accountId: string } | null {
  if (!accountKey) return null;
  const value = accountKey.trim();
  const first = value.indexOf(":");
  if (first <= 0) return null;
  const second = value.indexOf(":", first + 1);
  if (second <= first + 1 || second === value.length - 1) return null;
  return {
    connectionId: value.slice(0, first),
    brokerId: value.slice(first + 1, second),
    accountId: value.slice(second + 1),
  };
}

export function brokerOfAccountKey(accountKey?: string | null): string | null {
  return splitAccountKey(accountKey)?.brokerId ?? null;
}

type LiveState = {
  accounts: Array<Pick<AccountChoice, 'accountKey' | 'connectionId' | 'liveTrading'>>;
  connections: Array<Pick<ConnectionInfo, 'connectionId' | 'liveTrading' | 'demoAccountId'>>;
  activeKey: string | null;
};

/**
 * Live-trading state of the selected account's connection (v2.0.1). For
 * «Все счета» it is on when any configured connection has live enabled.
 * Falls back to the process-level flag only before accounts are loaded.
 */
export function activeLiveTrading(s: LiveState, fallback: boolean): boolean {
  if (s.activeKey) {
    const account = s.accounts.find((a) => a.accountKey === s.activeKey);
    if (account) {
      const conn = s.connections.find((c) => c.connectionId === account.connectionId);
      // Finam live covers one account, so the connection flag says nothing about this one.
      if (conn?.demoAccountId) return account.liveTrading;
      return conn ? conn.liveTrading || account.liveTrading : account.liveTrading;
    }
    const connectionId = splitAccountKey(s.activeKey)?.connectionId;
    const conn = s.connections.find((c) => c.connectionId === connectionId);
    if (conn) return conn.liveTrading;
    return fallback;
  }
  if (s.connections.length > 0) return s.connections.some((c) => c.liveTrading);
  if (s.accounts.length > 0) return s.accounts.some((a) => a.liveTrading);
  return fallback;
}

/**
 * Whether an order may be cancelled: live is a property of the order's own
 * account. The process-level flag counts only while that account is unknown.
 */
export function orderLiveTrading(
  accounts: LiveState["accounts"],
  accountKey: string | null | undefined,
  fallback: boolean,
): boolean {
  return accounts.find((a) => a.accountKey === accountKey)?.liveTrading ?? fallback;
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
  /** TRANSAQ: host:port of the connector server. */
  hostPort?: string;
  /** TRANSAQ: path to TXmlConnector.dll on this machine. */
  dllPath?: string;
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
  if (input.brokerId === "transaq") {
    if (input.clientId?.trim()) body.clientId = input.clientId.trim();
    if (input.hostPort?.trim()) body.endpoint = input.hostPort.trim();
    if (input.dllPath?.trim()) body.dllPath = input.dllPath.trim();
  }
  if (input.brokerId === "quik") {
    if (input.clientId?.trim()) body.clientId = input.clientId.trim();
    if (input.hostPort?.trim()) body.endpoint = input.hostPort.trim();
    if (input.dllPath?.trim()) body.dllPath = input.dllPath.trim();
  }
  if (input.brokerId === "ccxt") {
    if (input.clientId?.trim()) body.clientId = input.clientId.trim().toLowerCase();
    if (input.endpoint?.trim()) body.endpoint = input.endpoint.trim();
  }
  return body;
}

/** Active TRANSAQ, QUIK or ccxt accountKey for market-data routes. Other brokers keep the T-Invest feed. */
export function transaqAccountKey(accountKey?: string | null): string | null {
  const broker = brokerOfAccountKey(accountKey);
  return broker === "transaq" || broker === "quik" || broker === "ccxt"
    ? accountKey!.trim()
    : null;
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

/** Human label of a token source for W-connections. */
export function tokenSourceLabel(source: string): string {
  switch (source) {
    case "env":
      return "env";
    case "os-keychain":
      return "keychain";
    case "memory":
      return "память";
    default:
      return source;
  }
}
