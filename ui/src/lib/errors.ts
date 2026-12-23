export type ApiErrorEnvelope = {
  isError: true;
  code: string;
  message: string;
  retryable: boolean;
  details?: Record<string, string>;
};

export function extractApiError(
  body: unknown,
  fallbackCode = "Unavailable",
  fallbackMessage = "Сервис песочницы временно недоступен.",
): ApiErrorEnvelope {
  if (body && typeof body === "object") {
    const record = body as Record<string, unknown>;
    const code =
      typeof record.code === "string" && record.code.trim().length > 0
        ? record.code
        : fallbackCode;
    const message =
      typeof record.message === "string" && record.message.trim().length > 0
        ? record.message
        : fallbackMessage;
    const retryable =
      typeof record.retryable === "boolean"
        ? record.retryable
        : code === "Unavailable" || code === "Timeout" || code === "Internal";
    const details =
      record.details && typeof record.details === "object"
        ? (record.details as Record<string, string>)
        : undefined;
    return { isError: true, code, message, retryable, details };
  }
  return {
    isError: true,
    code: fallbackCode,
    message: fallbackMessage,
    retryable: fallbackCode === "Unavailable" || fallbackCode === "Timeout",
  };
}

export function isApiErrorBody(body: unknown): boolean {
  if (!body || typeof body !== "object") return false;
  const record = body as Record<string, unknown>;
  return record.isError === true || typeof record.code === "string";
}
