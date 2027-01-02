/** Shown before placing an order when the ccxt exchange has no sandbox. */
export const CCXT_NO_SANDBOX_MESSAGE =
  "Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run";

export function isCcxtSandboxUnavailable(
  account: { brokerId: string; sandboxTrading?: boolean | null } | null | undefined,
  previewSandboxTrading?: boolean | null,
): boolean {
  return (
    account?.brokerId === "ccxt" &&
    (account.sandboxTrading === false || previewSandboxTrading === false)
  );
}
