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
      return "Finam";
    case "alor":
      return "Alor";
    default:
      return brokerId;
  }
}
