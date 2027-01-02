import { useEffect, useState } from "react";
import { ErrorBanner } from "@/components/ErrorBanner";
import { extractApiError, isApiErrorBody, type ApiErrorEnvelope } from "@/lib/errors";
import {
  BROKER_CHOICES,
  brokerLabel,
  buildConnectionRequest,
  refreshAccounts,
  type AlorContour,
  type BrokerChoice,
  setActiveAccount,
  tokenSourceLabel,
  useAccountState,
} from "@/lib/accounts";
import { notifyBrokerConnected, requestMarketDataNotice } from "@/lib/market-data-notice";
import { CCXT_NO_SANDBOX_MESSAGE, isCcxtSandboxUnavailable } from "@/lib/ccxt-sandbox";

/** W-connections: named broker connections, token status and per-connection live opt-in. */
export function Connections() {
  const state = useAccountState();
  const [connectionId, setConnectionId] = useState("");
  const [label, setLabel] = useState("");
  const [token, setToken] = useState("");
  const [brokerId, setBrokerId] = useState<BrokerChoice>("tinvest");
  const [clientId, setClientId] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const [authEndpoint, setAuthEndpoint] = useState("");
  const [alorContour, setAlorContour] = useState<AlorContour>("sandbox");
  const [dllPath, setDllPath] = useState("");
  const [error, setError] = useState<ApiErrorEnvelope | null>(null);
  const [pending, setPending] = useState(false);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [demoAccountId, setDemoAccountId] = useState("");

  useEffect(() => {
    void refreshAccounts();
  }, []);

  async function post(url: string, body: unknown) {
    setPending(true);
    setError(null);
    try {
      const response = await fetch(url, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
      const data = (await response.json()) as unknown;
      if (!response.ok || isApiErrorBody(data)) {
        setError(extractApiError(data, "Unavailable", "Операция с подключением не выполнена."));
        return false;
      }
      await refreshAccounts();
      return true;
    } catch {
      setError({
        isError: true,
        code: "Unavailable",
        message: "Локальный feed не отвечает.",
        retryable: true,
      });
      return false;
    } finally {
      setPending(false);
    }
  }

  return (
    <div className="flex h-full min-h-0 flex-col overflow-auto text-[11px]">
      <div className="flex items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 py-1.5">
        <span className="font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
          Подключения
        </span>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            data-testid="market-data-notice-open"
            className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 hover:border-[var(--color-accent)]"
            onClick={() => requestMarketDataNotice()}
          >
            Рыночные данные
          </button>
          <button
            type="button"
            className="rounded-sm border border-[var(--color-line)] px-2 py-0.5 hover:border-[var(--color-accent)]"
            onClick={() => void refreshAccounts()}
          >
            Обновить
          </button>
        </div>
      </div>
      {error && <ErrorBanner error={error} className="m-2 rounded-sm border" />}
      <table className="w-full">
        <thead className="text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          <tr>
            <th className="px-3 py-1 text-left">Подключение</th>
            <th className="px-2 py-1 text-left">Брокер</th>
            <th className="px-2 py-1 text-left">Режим</th>
            <th className="px-2 py-1 text-left">Токен</th>
            <th className="px-2 py-1 text-left">Live</th>
            <th className="px-2 py-1" />
          </tr>
        </thead>
        <tbody>
          {state.connections.map((c) => (
            <tr key={c.connectionId} className="border-t border-[var(--color-line)]/60">
              <td className="px-3 py-1">
                <span className="font-medium">{c.label}</span>
                <span className="ml-1 font-mono text-[10px] text-[var(--color-muted)]">
                  {c.connectionId}
                </span>
                {c.brokerId === "ccxt" &&
                  state.accounts.some(
                    (a) => a.connectionId === c.connectionId && isCcxtSandboxUnavailable(a),
                  ) && (
                    <p
                      data-testid="ccxt-connection-no-sandbox"
                      className="mt-0.5 max-w-xs whitespace-normal text-[10px] leading-snug text-[var(--color-ask)]"
                    >
                      {CCXT_NO_SANDBOX_MESSAGE}
                    </p>
                  )}
              </td>
              <td className="px-2 py-1">{brokerLabel(c.brokerId)}</td>
              <td className="px-2 py-1 uppercase">
                {c.brokerId === "ccxt" ? (
                  <span
                    data-testid="ccxt-testnet-badge"
                    className="inline-block rounded-sm border border-[var(--color-accent)]/60 bg-[var(--color-accent)]/10 px-1.5 py-0.5 text-[10px] font-semibold text-[var(--color-accent)]"
                  >
                    ТЕСТОВАЯ СЕТЬ
                  </span>
                ) : (
                  c.mode
                )}
              </td>
              <td className="px-2 py-1">{c.tokenConfigured ? (c.tokenSource ? "задан · " + tokenSourceLabel(c.tokenSource) : "задан") : "нет"}</td>
              <td className="px-2 py-1">
                <button
                  type="button"
                  disabled={
                    pending ||
                    (c.brokerId === "ccxt" &&
                      !c.liveEnabled &&
                      state.accounts.some(
                        (a) => a.connectionId === c.connectionId && isCcxtSandboxUnavailable(a),
                      ))
                  }
                  aria-pressed={c.liveEnabled}
                  className={
                    c.liveTrading
                      ? "rounded-sm border border-[var(--color-bid)]/60 px-1.5 text-[var(--color-bid)]"
                      : "rounded-sm border border-[var(--color-line)] px-1.5 text-[var(--color-muted)]"
                  }
                  onClick={() => {
                    if (c.brokerId === "finam" && !c.liveEnabled) {
                      setDemoAccountId("");
                      setError(null);
                      setConfirming(c.connectionId);
                      return;
                    }
                    void post("/api/connections/live", {
                      connectionId: c.connectionId,
                      liveEnabled: !c.liveEnabled,
                    });
                  }}
                >
                  {c.liveTrading ? "live вкл" : "live выкл"}
                </button>
                {c.liveTrading && c.demoAccountId && (
                  <span className="ml-1 font-mono text-[10px] text-[var(--color-muted)]">
                    {c.demoAccountId}
                  </span>
                )}
              </td>
              <td className="px-2 py-1 text-right">
                {!c.isDefault && (
                  <button
                    type="button"
                    disabled={pending}
                    className="text-[var(--color-muted)] hover:text-[var(--color-ask)]"
                    onClick={() =>
                      void post("/api/connections/delete", { connectionId: c.connectionId })
                    }
                  >
                    Удалить
                  </button>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {confirming && (
        <form
          data-testid="finam-demo-confirm"
          className="flex flex-wrap items-center gap-1.5 border-t border-[var(--color-line)] bg-[var(--color-panel)] px-3 py-2"
          onSubmit={(event) => {
            event.preventDefault();
            const id = demoAccountId.trim();
            const known = state.accounts.some(
              (a) => a.connectionId === confirming && a.accountId === id,
            );
            if (!known) {
              setError({
                isError: true,
                code: "InvalidArgument",
                message: `Счёта ${id} нет среди счетов подключения ${confirming}.`,
                retryable: false,
              });
              return;
            }
            void post("/api/connections/live", {
              connectionId: confirming,
              liveEnabled: true,
              demoAccountId: id,
            }).then((ok) => {
              if (ok) setConfirming(null);
            });
          }}
        >
          <p className="w-full leading-snug">
            Финам не сообщает, демо это счёт или реальный. Введите номер демо-счёта со страницы
            токенов Финама: live включится только для него. На реальном счёте заявка станет
            настоящей сделкой.
          </p>
          <input
            autoFocus
            aria-label="Номер демо-счёта Финама"
            placeholder="Номер демо-счёта"
            value={demoAccountId}
            onChange={(e) => setDemoAccountId(e.target.value)}
            className="h-7 w-40 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
          />
          <button
            type="submit"
            disabled={pending || !demoAccountId.trim()}
            className="h-7 rounded-sm bg-[var(--color-panel-2)] px-2 disabled:opacity-50"
          >
            Это демо-счёт, включить live
          </button>
          <button
            type="button"
            className="h-7 px-2 text-[var(--color-muted)]"
            onClick={() => setConfirming(null)}
          >
            Отмена
          </button>
        </form>
      )}
      <div className="border-t border-[var(--color-line)] px-3 py-1.5">
        <div className="mb-1 text-[10px] uppercase tracking-wider text-[var(--color-muted)]">
          Счета
        </div>
        <ul className="flex flex-col gap-0.5">
          <li>
            <button
              type="button"
              className={state.activeKey === null ? "text-[var(--color-accent)]" : ""}
              onClick={() => setActiveAccount(null)}
            >
              Все счета
            </button>
          </li>
          {state.accounts.map((a) => (
            <li key={a.accountKey}>
              <button
                type="button"
                className={
                  state.activeKey === a.accountKey
                    ? "font-mono text-[var(--color-accent)]"
                    : "font-mono"
                }
                onClick={() => setActiveAccount(a.accountKey)}
              >
                {brokerLabel(a.brokerId)} · {a.name} · {a.mode === "live" ? "LIVE" : "SANDBOX"}
              </button>
            </li>
          ))}
        </ul>
      </div>
      <form
        className="mt-auto flex flex-wrap items-end gap-1.5 border-t border-[var(--color-line)] px-3 py-2"
        onSubmit={(event) => {
          event.preventDefault();
          void post(
            "/api/connections",
            buildConnectionRequest({
              connectionId,
              brokerId,
              label,
              token,
              clientId,
              endpoint,
              mode: alorContour,
              authEndpoint,
              hostPort: brokerId === "transaq" || brokerId === "quik" ? endpoint : undefined,
              dllPath: brokerId === "transaq" || brokerId === "quik" ? dllPath : undefined,
            }),
          ).then((ok) => {
            if (ok) {
              notifyBrokerConnected();
              setConnectionId("");
              setLabel("");
              setToken("");
              setClientId("");
              setEndpoint("");
              setAuthEndpoint("");
              setDllPath("");
            }
          });
        }}
      >
        <select
          aria-label="Брокер подключения"
          value={brokerId}
          onChange={(e) => {
            setBrokerId(e.target.value as BrokerChoice);
            setToken("");
            setClientId("");
            setEndpoint("");
            setAuthEndpoint("");
            setDllPath("");
            setError(null);
          }}
          className="h-7 shrink-0 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1"
        >
          {BROKER_CHOICES.map((b) => (
            <option key={b.id} value={b.id}>
              {b.label}
            </option>
          ))}
        </select>
        <input
          aria-label="connectionId"
          placeholder="connectionId"
          value={connectionId}
          onChange={(e) => setConnectionId(e.target.value)}
          className="h-7 shrink-0 w-32 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
        />
        <input
          aria-label="Название подключения"
          placeholder="Название"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          className="h-7 shrink-0 w-28 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2"
        />
        <input
          aria-label="Токен подключения"
          placeholder={
            brokerId === "finam"
              ? "Секретный токен Финама"
              : brokerId === "alor"
                ? "Refresh-токен Алора"
                : brokerId === "transaq"
                  ? "Пароль TRANSAQ"
                  : brokerId === "quik"
                    ? "Не нужен: QUIK уже открыт"
                    : brokerId === "ccxt"
                      ? "Не нужен (публичные данные ccxt)"
                      : "Токен (в хранилище секретов)"
          }
          type="password"
          autoComplete="off"
          value={token}
          onChange={(e) => setToken(e.target.value)}
          className="h-7 shrink-0 w-48 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2"
        />
        {brokerId === "alor" && (
          <>
            <select
              aria-label="Контур Алора"
              value={alorContour}
              onChange={(e) => setAlorContour(e.target.value as AlorContour)}
              className="h-7 shrink-0 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-1"
            >
              <option value="sandbox">dev/test (sandbox)</option>
              <option value="live">боевой (live)</option>
            </select>
            <input
              aria-label="Портфель Алора"
              placeholder="Портфель"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
              className="h-7 shrink-0 w-32 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
            <input
              aria-label="endpoint Алора"
              placeholder="endpoint"
              value={endpoint}
              onChange={(e) => setEndpoint(e.target.value)}
              className="h-7 shrink-0 w-36 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
            <input
              aria-label="auth endpoint Алора"
              placeholder="oauth endpoint"
              value={authEndpoint}
              onChange={(e) => setAuthEndpoint(e.target.value)}
              className="h-7 shrink-0 w-40 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
          </>
        )}
        {brokerId === "quik" && (
          <>
            <input
              aria-label="Торговый счёт QUIK"
              placeholder="Счёт"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
              className="h-7 shrink-0 w-32 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
            <input
              aria-label="Каталог QUIK"
              placeholder="Каталог INFO.EXE"
              value={endpoint}
              onChange={(e) => setEndpoint(e.target.value)}
              className="h-7 shrink-0 w-44 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
            <input
              aria-label="Путь к TRANS2QUIK.DLL"
              placeholder="Путь к TRANS2QUIK.DLL"
              value={dllPath}
              onChange={(e) => setDllPath(e.target.value)}
              className="h-7 shrink-0 w-52 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
          </>
        )}
        {brokerId === "transaq" && (
          <>
            <input
              aria-label="Логин TRANSAQ"
              placeholder="Логин"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
              className="h-7 shrink-0 w-28 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
            <input
              aria-label="Сервер TRANSAQ"
              placeholder="host:port"
              value={endpoint}
              onChange={(e) => setEndpoint(e.target.value)}
              className="h-7 shrink-0 w-40 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
            <input
              aria-label="Путь к TXmlConnector.dll"
              placeholder="Путь к TXmlConnector.dll"
              value={dllPath}
              onChange={(e) => setDllPath(e.target.value)}
              className="h-7 shrink-0 w-52 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
          </>
        )}
        {brokerId === "finam" && (
          <>
            <input
              aria-label="Счёт Финама (clientId)"
              placeholder="Счёт"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
              className="h-7 shrink-0 w-28 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
            <input
              aria-label="endpoint Финама"
              placeholder="endpoint"
              value={endpoint}
              onChange={(e) => setEndpoint(e.target.value)}
              className="h-7 shrink-0 w-36 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
          </>
        )}
        {brokerId === "ccxt" && (
          <>
            <input
              aria-label="Биржа ccxt"
              placeholder="Биржа (binance, bybit, okx…)"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
              className="h-7 shrink-0 w-44 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
            <input
              aria-label="URL моста ccxt"
              placeholder="URL моста (http://127.0.0.1:3931)"
              value={endpoint}
              onChange={(e) => setEndpoint(e.target.value)}
              className="h-7 shrink-0 w-52 rounded-sm border border-[var(--color-line)] bg-[var(--color-bg)] px-2 font-mono"
            />
          </>
        )}
        <button
          type="submit"
          disabled={pending || !connectionId.trim()}
          className="h-7 shrink-0 rounded-sm bg-[var(--color-panel-2)] px-2 disabled:opacity-50"
        >
          {brokerId === "finam"
            ? "Добавить Финам"
            : brokerId === "alor"
              ? "Добавить Алор"
              : brokerId === "transaq"
                ? "Добавить TRANSAQ"
                : brokerId === "quik"
                  ? "Добавить QUIK"
                  : brokerId === "ccxt"
                    ? "Добавить ccxt"
                    : "Добавить sandbox"}
        </button>
      </form>
    </div>
  );
}
