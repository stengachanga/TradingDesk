/** Pure display/validation helpers for W-broker, W-kill, W-robot-log and W-connections (R-5). */

export type BrokerCatalogRow = {
  brokerId: string;
  name: string;
  available: boolean;
  reason?: string | null;
};

export function formatBrokerStatus(row: Pick<BrokerCatalogRow, "available" | "reason">): string {
  return row.available ? "доступен" : (row.reason ?? "недоступен");
}

export function formatKillSummary(items: Array<{ status?: string; dryRun?: boolean }>): string {
  const stopped = items.filter((item) => item.status === "stopped").length;
  const dry = items.some((item) => item.dryRun);
  return dry
    ? `Остановлено роботов: ${stopped}. Снятие заявок без live не ушло к брокеру.`
    : `Остановлено роботов: ${stopped}.`;
}

export type RobotLogEvent = {
  at?: string;
  robotId: string;
  kind: string;
  message: string;
  method?: string;
  code?: string;
  ticker?: string;
  qtyLots?: number | string;
  dryRun?: boolean;
  reason?: string;
};

export const ROBOT_KIND_LABEL: Record<string, string> = {
  start: "старт",
  preview: "проверка",
  place: "заявка",
  cancel: "снятие",
  reject: "отказ",
  stop: "остановка",
};

export function formatRobotEventKind(kind: string): string {
  return ROBOT_KIND_LABEL[kind] ?? kind;
}

export function formatRobotEventDetail(event: RobotLogEvent): string {
  const parts = [
    event.method,
    event.code,
    event.ticker,
    event.qtyLots !== undefined ? `${event.qtyLots} лот.` : undefined,
    event.dryRun === undefined ? undefined : event.dryRun ? "dry-run" : "live",
    event.reason,
  ].filter((part): part is string => Boolean(part));
  return parts.join(" · ");
}

export function validateFinamDemoConfirm(
  connectionId: string,
  enteredAccountId: string,
  accounts: Array<{ connectionId: string; accountId: string }>,
): { ok: true; accountId: string } | { ok: false; message: string } {
  const id = enteredAccountId.trim();
  const known = accounts.some((a) => a.connectionId === connectionId && a.accountId === id);
  if (!id || !known) {
    return {
      ok: false,
      message: `Счёта ${id} нет среди счетов подключения ${connectionId}.`,
    };
  }
  return { ok: true, accountId: id };
}
