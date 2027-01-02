#!/usr/bin/env node
/**
 * Local HTTP bridge for TradingDesk P6-1 / P6-2 / P6-2b (ccxt market data + TESTNET-ONLY limit orders).
 *
 * Security & safety model:
 * - Listens ONLY on loopback (127.0.0.1:3931 by default; override via CCXT_BRIDGE_PORT).
 * - Rejects non-loopback Host headers (DNS-rebinding protection).
 * - Rejects browser cross-site POSTs (Origin/Referer forbidden, requires X-TradingDesk-Bridge: 1,
 *   no CORS headers; optional shared secret via CCXT_BRIDGE_TOKEN + X-TradingDesk-Bridge-Token).
 * - Public GET market-data routes use unauthenticated ccxt endpoints.
 * - Authenticated POST order routes ALWAYS run with exchange.setSandboxMode(true).
 *   There is NO flag or code path to disable sandbox mode: mainnet placement is impossible.
 *   If an exchange has no ccxt sandbox/testnet URL, the request is refused with HTTP 501.
 * - API keys are read ONLY from process env vars at startup:
 *     CCXT_TESTNET_<EXCHANGE>_API_KEY
 *     CCXT_TESTNET_<EXCHANGE>_SECRET
 *     CCXT_TESTNET_<EXCHANGE>_PASSWORD (optional, e.g. OKX)
 *   Keys are never accepted over HTTP, never logged, never returned, and redacted in all error text.
 * - `ccxt` (MIT) is an optional runtime peer installed by the user (`npm install ccxt`),
 *   so TradingDesk's repository itself stays dependency-free and license-clean.
 */

import crypto from "node:crypto";
import { realpathSync } from "node:fs";
import http from "node:http";
import { fileURLToPath, pathToFileURL } from "node:url";

const HOST = "127.0.0.1";
const PORT = Number(process.env.CCXT_BRIDGE_PORT || 3931);
const MAX_BODY_BYTES = 64 * 1024;

// Snapshot env vars once at bridge startup so keys are never mutated over HTTP.
const STARTUP_ENV = Object.freeze({ ...process.env });

const FORBIDDEN_BODY_SECRET_KEYS = new Set([
  "apikey",
  "api_key",
  "secret",
  "apisecret",
  "api_secret",
  "password",
  "passphrase",
  "token",
  "privatekey",
  "private_key",
]);

let ccxtModule = null;
const exchangeCache = new Map();
const testnetExchangeCache = new Map();

async function loadCcxt() {
  if (ccxtModule) return ccxtModule;
  try {
    const mod = await import("ccxt");
    ccxtModule = mod.default ?? mod;
    return ccxtModule;
  } catch {
    const err = new Error(
      "Пакет ccxt (MIT) не установлен. Установите его локально: npm install ccxt"
    );
    err.status = 503;
    throw err;
  }
}

export function normalizeExchangeId(rawId) {
  const id = String(rawId || "").trim().toLowerCase();
  if (!/^[a-z0-9]{2,12}$/.test(id) || id === "moex" || id === "spbx") {
    const err = new Error(`Некорректный идентификатор биржи ccxt: ${rawId}`);
    err.status = 400;
    throw err;
  }
  return id;
}

/** Collects every configured testnet/bridge secret from env for redaction. */
export function collectSecrets(env = STARTUP_ENV) {
  const secrets = [];
  for (const [k, v] of Object.entries(env || {})) {
    if (!v || typeof v !== "string") continue;
    const trimmed = v.trim();
    if (!trimmed) continue;
    if (
      k === "CCXT_BRIDGE_TOKEN" ||
      /^CCXT_TESTNET_[A-Z0-9]+_(API_KEY|SECRET|PASSWORD)$/.test(k)
    ) {
      secrets.push(trimmed);
    }
  }
  // Longest first so partial substrings don't leave remnants.
  secrets.sort((a, b) => b.length - a.length);
  return secrets;
}

/** Replaces every configured secret (and its URL-encoded form) with [REDACTED]. */
export function redactSecrets(text, secrets = collectSecrets(STARTUP_ENV)) {
  let out = String(text ?? "");
  for (const secret of secrets) {
    if (!secret) continue;
    out = out.split(secret).join("[REDACTED]");
    try {
      const encoded = encodeURIComponent(secret);
      if (encoded && encoded !== secret) {
        out = out.split(encoded).join("[REDACTED]");
      }
    } catch {
      /* ignore */
    }
  }
  return out;
}

/** Reads testnet API credentials for one exchange exclusively from env vars. */
export function readTestnetCredentials(exchangeId, env = STARTUP_ENV) {
  const upper = normalizeExchangeId(exchangeId).toUpperCase();
  const keyVar = `CCXT_TESTNET_${upper}_API_KEY`;
  const secretVar = `CCXT_TESTNET_${upper}_SECRET`;
  const passwordVar = `CCXT_TESTNET_${upper}_PASSWORD`;
  const apiKey = typeof env?.[keyVar] === "string" ? env[keyVar].trim() : "";
  const secret = typeof env?.[secretVar] === "string" ? env[secretVar].trim() : "";
  const password = typeof env?.[passwordVar] === "string" ? env[passwordVar].trim() : "";
  if (!apiKey || !secret) {
    const err = new Error(
      `Не заданы ключи тестовой сети для ${upper}. Задайте переменные окружения ${keyVar} и ${secretVar} в процессе моста ccxt.`
    );
    err.status = 401;
    err.code = "AuthRequired";
    throw err;
  }
  return { apiKey, secret, ...(password ? { password } : {}) };
}

/** Checks whether a ccxt exchange instance actually declares a sandbox/test URL. */
export function hasSandboxUrl(instance) {
  const testUrls = instance?.urls?.test;
  if (!testUrls) return false;
  if (typeof testUrls === "string") return testUrls.trim().length > 0;
  if (typeof testUrls === "object") {
    return Object.values(testUrls).some((v) =>
      typeof v === "string" ? v.trim().length > 0 : Boolean(v && typeof v === "object" && Object.keys(v).length > 0)
    );
  }
  return false;
}

/** Local capability check: no credentials and no exchange network requests. */
export function supportsSandboxTrading(instance) {
  return typeof instance?.setSandboxMode === "function" && hasSandboxUrl(instance);
}

/**
 * Instantiates a ccxt exchange strictly in sandbox/testnet mode.
 * Mainnet is structurally impossible: setSandboxMode(true) is unconditional and
 * exchanges without a sandbox URL are refused with HTTP 501.
 */
export function createTestnetExchange(Ctor, rawId, env = STARTUP_ENV) {
  const id = normalizeExchangeId(rawId);
  const venue = id.toUpperCase();
  const creds = readTestnetCredentials(id, env);
  const instance = new Ctor({
    enableRateLimit: true,
    apiKey: creds.apiKey,
    secret: creds.secret,
    ...(creds.password ? { password: creds.password } : {}),
  });
  if (typeof instance.setSandboxMode !== "function" || !hasSandboxUrl(instance)) {
    const err = new Error(
      `Биржа ${venue} не поддерживает тестовую сеть (ccxt sandbox); выставление заявок на mainnet запрещено.`
    );
    err.status = 501;
    err.code = "Unsupported";
    throw err;
  }
  try {
    instance.setSandboxMode(true);
  } catch (cause) {
    const err = new Error(
      `Не удалось включить режим тестовой сети (ccxt sandbox) для ${venue}: ${redactSecrets(cause?.message || String(cause), collectSecrets(env))}`
    );
    err.status = 501;
    err.code = "Unsupported";
    throw err;
  }
  return instance;
}

async function getExchange(rawId) {
  const id = normalizeExchangeId(rawId);
  if (exchangeCache.has(id)) return exchangeCache.get(id);
  const ccxt = await loadCcxt();
  const Ctor = ccxt[id];
  if (typeof Ctor !== "function") {
    const err = new Error(`Биржа ${id} не найдена в установленной версии ccxt.`);
    err.status = 404;
    throw err;
  }
  const instance = new Ctor({ enableRateLimit: true });
  exchangeCache.set(id, instance);
  return instance;
}

async function getTestnetExchange(rawId) {
  const id = normalizeExchangeId(rawId);
  if (testnetExchangeCache.has(id)) return testnetExchangeCache.get(id);
  const ccxt = await loadCcxt();
  const Ctor = ccxt[id];
  if (typeof Ctor !== "function") {
    const err = new Error(`Биржа ${id} не найдена в установленной версии ccxt.`);
    err.status = 404;
    throw err;
  }
  const instance = createTestnetExchange(Ctor, id, STARTUP_ENV);
  testnetExchangeCache.set(id, instance);
  return instance;
}

function isLoopbackHost(hostHeader) {
  if (!hostHeader || typeof hostHeader !== "string") return false;
  const h = hostHeader.trim().toLowerCase();
  return (
    h === "127.0.0.1" ||
    /^127\.0\.0\.1:\d{1,5}$/.test(h) ||
    h === "localhost" ||
    /^localhost:\d{1,5}$/.test(h) ||
    h === "[::1]" ||
    /^\[::1\]:\d{1,5}$/.test(h)
  );
}

function timingSafeMatch(actual, expected) {
  const a = Buffer.from(String(actual || ""), "utf8");
  const b = Buffer.from(String(expected || ""), "utf8");
  if (a.length !== b.length) return false;
  return crypto.timingSafeEqual(a, b);
}

/**
 * CSRF & DNS-rebinding check for every bridge request.
 * - Host must be loopback (blocks DNS-rebinding).
 * - POST requests forbid browser Origin/Referer headers, require X-TradingDesk-Bridge: 1,
 *   and if CCXT_BRIDGE_TOKEN is configured, require matching X-TradingDesk-Bridge-Token.
 */
export function checkBridgeSecurity(req, opts = {}) {
  const headers = req?.headers || {};
  const method = String(req?.method || "GET").toUpperCase();
  const expectedToken =
    opts.expectedToken !== undefined
      ? opts.expectedToken
      : (STARTUP_ENV.CCXT_BRIDGE_TOKEN || "").trim();

  if (!isLoopbackHost(headers.host)) {
    return {
      ok: false,
      status: 403,
      error: "Доступ к мосту ccxt разрешён только по loopback Host (127.0.0.1 / localhost).",
    };
  }

  if (method === "POST") {
    if (headers.origin || headers.referer) {
      return {
        ok: false,
        status: 403,
        error: "Запросы с браузерным Origin/Referer к мосту ccxt запрещены (защита от CSRF).",
      };
    }
    if (String(headers["x-tradingdesk-bridge"] || "").trim() !== "1") {
      return {
        ok: false,
        status: 403,
        error: "Отсутствует заголовок X-TradingDesk-Bridge: 1.",
      };
    }
    if (expectedToken) {
      const provided = String(headers["x-tradingdesk-bridge-token"] || "").trim();
      if (!provided || !timingSafeMatch(provided, expectedToken)) {
        return {
          ok: false,
          status: 403,
          error: "Неверный локальный токен моста (X-TradingDesk-Bridge-Token).",
        };
      }
    }
  }

  return { ok: true };
}

function sendJson(res, status, payload) {
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "content-length": Buffer.byteLength(body),
    "cache-control": "no-store",
  });
  res.end(body);
}

async function readJsonBody(req) {
  const chunks = [];
  let total = 0;
  for await (const chunk of req) {
    total += chunk.length;
    if (total > MAX_BODY_BYTES) {
      const err = new Error("Тело запроса превышает допустимый размер.");
      err.status = 413;
      throw err;
    }
    chunks.push(chunk);
  }
  const raw = Buffer.concat(chunks).toString("utf8").trim();
  if (!raw) return {};
  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch {
    const err = new Error("Тело запроса должно быть корректным JSON.");
    err.status = 400;
    throw err;
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    const err = new Error("Тело запроса должно быть JSON-объектом.");
    err.status = 400;
    throw err;
  }
  for (const key of Object.keys(parsed)) {
    if (FORBIDDEN_BODY_SECRET_KEYS.has(key.toLowerCase())) {
      const err = new Error(
        "Ключи API нельзя передавать по HTTP: задайте их через переменные окружения моста CCXT_TESTNET_<EXCHANGE>_API_KEY / _SECRET."
      );
      err.status = 400;
      throw err;
    }
  }
  return parsed;
}

function priceStepFromMarket(m) {
  const p = m?.precision?.price;
  if (typeof p === "number" && Number.isFinite(p)) {
    if (p > 0 && p < 1) return String(p);
    if (Number.isInteger(p) && p >= 0 && p <= 8) return (10 ** -p).toFixed(p);
  }
  return "0.01";
}

/** Quote assets preferred when the query is a base asset (BTC -> BTC/USDT, BTC/USD, BTC/USDC). */
export const PREFERRED_QUOTES = ["USDT", "USD", "USDC"];

function marketBase(m) {
  const sym = String(m.symbol || "").toUpperCase();
  return String(m.base || sym.split("/")[0] || "").toUpperCase();
}

function marketQuote(m) {
  const sym = String(m.symbol || "").toUpperCase();
  const raw = String(m.quote || sym.split("/")[1] || "").toUpperCase();
  return raw.split(":")[0];
}

/**
 * Search rank (lower is better):
 * 0 - exact symbol (BTC/USDT for query BTC/USDT);
 * 1 - pair whose base equals the query, preferred quotes USDT, USD, USDC first;
 * 2 - pair whose base equals the query with another quote;
 * 3 - other substring matches (AAVE/BTC, TBTC/USD).
 */
export function searchRank(query, m) {
  const q = String(query || "").trim().toUpperCase();
  const sym = String(m.symbol || "").toUpperCase();
  if (!q) return [3, 0];
  if (sym === q) return [0, 0];
  if (marketBase(m) === q) {
    const idx = PREFERRED_QUOTES.indexOf(marketQuote(m));
    return idx >= 0 ? [1, idx] : [2, 0];
  }
  return [3, 0];
}

/**
 * Collects ALL spot markets matching the query, ranks them and only then truncates to limit.
 * Stable within the same rank (exchange order is kept).
 */
export function searchMarkets(loaded, query, limit, venue) {
  const q = String(query || "").trim().toUpperCase();
  const cap = Math.min(50, Math.max(1, Number(limit) || 25));
  const matches = [];
  let order = 0;
  for (const m of Object.values(loaded || {})) {
    if (!m || !m.symbol || m.spot === false) continue;
    const sym = String(m.symbol).toUpperCase();
    const base = marketBase(m);
    const quote = marketQuote(m);
    if (!q || sym.includes(q) || base.includes(q) || quote.includes(q)) {
      const [rank, quoteRank] = searchRank(q, m);
      matches.push({ rank, quoteRank, order: order++, m, sym, quote });
    }
  }
  matches.sort((a, b) => a.rank - b.rank || a.quoteRank - b.quoteRank || a.order - b.order);
  return matches.slice(0, cap).map(({ m, sym, quote }) => ({
    symbol: sym,
    venue,
    name: `${sym} (${venue})`,
    quote: quote || "USDT",
    priceStep: priceStepFromMarket(m),
    active: m.active !== false,
  }));
}

/** Exact spot market lookup by symbol (case-insensitive), or null. */
export function findExactMarket(loaded, symbol, venue) {
  const target = String(symbol || "").trim().toUpperCase();
  if (!target) return null;
  let found = null;
  if (loaded && loaded[target] && loaded[target].spot !== false) {
    found = loaded[target];
  } else {
    for (const m of Object.values(loaded || {})) {
      if (!m || !m.symbol || m.spot === false) continue;
      if (String(m.symbol).toUpperCase() === target) {
        found = m;
        break;
      }
    }
  }
  if (!found) return null;
  const sym = String(found.symbol).toUpperCase();
  return {
    symbol: sym,
    venue,
    name: `${sym} (${venue})`,
    quote: marketQuote(found) || "USDT",
    priceStep: priceStepFromMarket(found),
    active: found.active !== false,
  };
}

function decimalOrNull(value) {
  if (value === null || value === undefined) return null;
  if (typeof value === "string") return value.trim() || null;
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  return null;
}

/** Converts ccxt market.precision (decimal places or tick size) to a decimal step string. */
export function stepFromPrecision(precision, mode) {
  if (typeof precision !== "number" || !Number.isFinite(precision) || precision < 0) return null;
  if (mode === 3) return null;
  if (mode === 2 || (mode == null && Number.isInteger(precision) && precision > 0 && precision >= 1)) {
    if (!Number.isInteger(precision) || precision > 18) return null;
    return precision === 0 ? "1" : "0." + "0".repeat(precision - 1) + "1";
  }
  return decimalOrNull(precision);
}

/** Trading rules of one spot market for dry-run validation (P6-2). */
export function marketRules(m, venue, ex) {
  const mode = ex && typeof ex.precisionMode === "number" ? ex.precisionMode : null;
  const limits = m.limits || {};
  const amount = limits.amount || {};
  const price = limits.price || {};
  const cost = limits.cost || {};
  const sym = String(m.symbol).toUpperCase();
  return {
    symbol: sym,
    venue,
    base: String(m.base || sym.split("/")[0] || "").toUpperCase(),
    quote: String(m.quote || sym.split("/")[1] || "USDT").toUpperCase(),
    active: m.active !== false,
    amountStep: stepFromPrecision(m.precision && m.precision.amount, mode),
    priceStep: stepFromPrecision(m.precision && m.precision.price, mode),
    minAmount: decimalOrNull(amount.min),
    maxAmount: decimalOrNull(amount.max),
    minPrice: decimalOrNull(price.min),
    maxPrice: decimalOrNull(price.max),
    minCost: decimalOrNull(cost.min),
    maxCost: decimalOrNull(cost.max),
    taker: decimalOrNull(m.taker != null ? m.taker : ex && ex.fees && ex.fees.trading && ex.fees.trading.taker),
    maker: decimalOrNull(m.maker != null ? m.maker : ex && ex.fees && ex.fees.trading && ex.fees.trading.maker),
  };
}

/** Normalizes a ccxt order object into a clean, secret-free JSON structure (P6-2b). */
export function normalizeCcxtOrder(raw, venue) {
  const sym = String(raw?.symbol || "").toUpperCase();
  const rawStatus = String(raw?.status || "open").toLowerCase();
  const filled = Number(raw?.filled || 0);
  const amount = Number(raw?.amount || 0);
  let status = "new";
  if (rawStatus === "closed" || (amount > 0 && filled >= amount)) {
    status = "filled";
  } else if (rawStatus === "canceled" || rawStatus === "cancelled" || rawStatus === "expired") {
    status = "cancelled";
  } else if (rawStatus === "rejected") {
    status = "rejected";
  } else if (filled > 0 && amount > 0 && filled < amount) {
    status = "partially_filled";
  }
  const cancellable = status === "new" || status === "partially_filled";
  return {
    orderId: String(raw?.id ?? ""),
    clientOrderId: raw?.clientOrderId ? String(raw.clientOrderId) : null,
    symbol: sym,
    venue,
    side: String(raw?.side || "buy").toLowerCase() === "sell" ? "sell" : "buy",
    orderType: String(raw?.type || "limit").toLowerCase(),
    amount: decimalOrNull(raw?.amount) ?? "0",
    filled: decimalOrNull(raw?.filled) ?? "0",
    price: decimalOrNull(raw?.price) ?? decimalOrNull(raw?.average) ?? "0",
    status,
    cancellable,
    createdAt: raw?.datetime || (raw?.timestamp ? new Date(raw.timestamp).toISOString() : null),
    testnet: true,
  };
}

const server = http.createServer(async (req, res) => {
  try {
    const sec = checkBridgeSecurity(req);
    if (!sec.ok) {
      return sendJson(res, sec.status, { error: sec.error });
    }

    const method = String(req.method || "GET").toUpperCase();
    const url = new URL(req.url || "/", `http://${HOST}:${PORT}`);
    if (method === "GET" && url.pathname === "/health") {
      return sendJson(res, 200, {
        ok: true,
        readOnly: false,
        testnetOnly: true,
        mainnetDisabled: true,
      });
    }

    const parts = url.pathname.replace(/^\/+/, "").split("/");

    // P6-2b: Authenticated TESTNET-ONLY order endpoints (POST only).
    if (
      method === "POST" &&
      parts.length >= 5 &&
      parts[0] === "v1" &&
      parts[1] === "exchanges" &&
      parts[3] === "testnet" &&
      parts[4] === "orders"
    ) {
      const exchangeId = normalizeExchangeId(parts[2]);
      const venue = exchangeId.toUpperCase();
      const action = parts[5] || "";
      const body = await readJsonBody(req);
      const ex = await getTestnetExchange(exchangeId);

      if (parts.length === 5) {
        // POST /v1/exchanges/:id/testnet/orders — create limit order on testnet only.
        const orderType = String(body.type || body.orderType || "limit").trim().toLowerCase();
        if (orderType !== "limit") {
          return sendJson(res, 501, {
            error: "Рыночные заявки для счетов ccxt не поддерживаются: доступны только лимитные заявки в тестовой сети.",
          });
        }
        const symbol = String(body.symbol || "").trim().toUpperCase();
        const side = String(body.side || "").trim().toLowerCase();
        const amount = Number(body.amount);
        const price = Number(body.price);
        if (!symbol) {
          return sendJson(res, 400, { error: "Не указан symbol (например BTC/USDT)." });
        }
        if (side !== "buy" && side !== "sell") {
          return sendJson(res, 400, { error: "side должен быть buy или sell." });
        }
        if (!Number.isFinite(amount) || amount <= 0) {
          return sendJson(res, 400, { error: "amount должен быть положительным числом." });
        }
        if (!Number.isFinite(price) || price <= 0) {
          return sendJson(res, 400, { error: "price должен быть положительным числом." });
        }
        const params = {};
        if (typeof body.clientOrderId === "string" && body.clientOrderId.trim()) {
          params.clientOrderId = body.clientOrderId.trim();
        }
        const created = await ex.createLimitOrder(symbol, side, amount, price, params);
        return sendJson(res, 200, {
          order: normalizeCcxtOrder(created, venue),
          testnet: true,
          sandbox: true,
        });
      }

      if (parts.length === 6 && action === "cancel") {
        // POST /v1/exchanges/:id/testnet/orders/cancel
        const orderId = String(body.orderId || "").trim();
        const symbol = typeof body.symbol === "string" && body.symbol.trim()
          ? body.symbol.trim().toUpperCase()
          : undefined;
        if (!orderId) {
          return sendJson(res, 400, { error: "Не указан orderId." });
        }
        await ex.cancelOrder(orderId, symbol);
        return sendJson(res, 200, {
          ok: true,
          orderId,
          symbol: symbol || null,
          status: "cancelled",
          testnet: true,
        });
      }

      if (parts.length === 6 && action === "list") {
        // POST /v1/exchanges/:id/testnet/orders/list
        const symbol = typeof body.symbol === "string" && body.symbol.trim()
          ? body.symbol.trim().toUpperCase()
          : undefined;
        const rawOrders = await ex.fetchOpenOrders(symbol);
        const orders = Array.isArray(rawOrders)
          ? rawOrders.map((o) => normalizeCcxtOrder(o, venue))
          : [];
        return sendJson(res, 200, { orders, testnet: true });
      }

      if (parts.length === 6 && action === "status") {
        // POST /v1/exchanges/:id/testnet/orders/status
        const orderId = String(body.orderId || "").trim();
        const symbol = typeof body.symbol === "string" && body.symbol.trim()
          ? body.symbol.trim().toUpperCase()
          : undefined;
        if (!orderId) {
          return sendJson(res, 400, { error: "Не указан orderId." });
        }
        const rawOrder = await ex.fetchOrder(orderId, symbol);
        return sendJson(res, 200, {
          order: normalizeCcxtOrder(rawOrder, venue),
          testnet: true,
        });
      }

      return sendJson(res, 404, { error: "Маршрут testnet не найден." });
    }

    if (method !== "GET") {
      return sendJson(res, 405, {
        error: "Метод не поддерживается: рыночные данные доступны по GET, ордера тестовой сети — по POST /v1/exchanges/<биржа>/testnet/orders.",
      });
    }

    if (parts.length !== 4 || parts[0] !== "v1" || parts[1] !== "exchanges") {
      return sendJson(res, 404, { error: "Маршрут не найден." });
    }
    const [, , exchangeId, resource] = parts;
    const ex = await getExchange(exchangeId);
    const venue = normalizeExchangeId(exchangeId).toUpperCase();

    if (resource === "capabilities") {
      return sendJson(res, 200, {
        exchange: normalizeExchangeId(exchangeId),
        venue,
        sandboxTrading: supportsSandboxTrading(ex),
      });
    }

    if (resource === "markets") {
      const q = (url.searchParams.get("query") || "").trim().toUpperCase();
      const limit = Math.min(50, Math.max(1, Number(url.searchParams.get("limit") || 25)));
      const loaded = await ex.loadMarkets();
      return sendJson(res, 200, {
        markets: searchMarkets(loaded, q, limit, venue),
        sandboxTrading: supportsSandboxTrading(ex),
      });
    }

    if (resource === "market") {
      const exact = (url.searchParams.get("symbol") || "").trim().toUpperCase();
      if (!exact) {
        return sendJson(res, 400, { error: "Нужен параметр symbol (например BTC/USDT)." });
      }
      const loaded = await ex.loadMarkets();
      const market = findExactMarket(loaded, exact, venue);
      if (!market) {
        return sendJson(res, 404, { error: "Криптопара " + exact + " на бирже " + venue + " не найдена." });
      }
      const raw = (loaded && (loaded[exact] || Object.values(loaded).find((m) => m && String(m.symbol).toUpperCase() === exact))) || null;
      return sendJson(res, 200, {
        market: {
          ...(raw ? { ...market, rules: marketRules(raw, venue, ex) } : market),
          sandboxTrading: supportsSandboxTrading(ex),
        },
        sandboxTrading: supportsSandboxTrading(ex),
      });
    }

    const symbol = (url.searchParams.get("symbol") || "").trim().toUpperCase();
    if (!symbol) {
      return sendJson(res, 400, { error: "Нужен параметр symbol (например BTC/USDT)." });
    }

    if (resource === "ticker") {
      const t = await ex.fetchTicker(symbol);
      return sendJson(res, 200, {
        symbol,
        venue,
        bid: t.bid != null ? String(t.bid) : null,
        ask: t.ask != null ? String(t.ask) : null,
        last: t.last != null ? String(t.last) : null,
        asOf: t.datetime || new Date().toISOString(),
      });
    }

    if (resource === "orderbook") {
      const depth = Math.min(50, Math.max(1, Number(url.searchParams.get("depth") || 10)));
      const ob = await ex.fetchOrderBook(symbol, depth);
      return sendJson(res, 200, {
        symbol,
        venue,
        bids: (ob.bids || []).slice(0, depth).map(([p, q]) => [String(p), String(q)]),
        asks: (ob.asks || []).slice(0, depth).map(([p, q]) => [String(p), String(q)]),
        asOf: ob.datetime || new Date().toISOString(),
      });
    }

    if (resource === "ohlcv") {
      const timeframe = url.searchParams.get("timeframe") || "1d";
      const limit = Math.min(500, Math.max(1, Number(url.searchParams.get("limit") || 100)));
      const rows = await ex.fetchOHLCV(symbol, timeframe, undefined, limit);
      return sendJson(res, 200, {
        candles: (rows || []).map(([ts, o, h, l, c, v]) => ({
          time: new Date(ts).toISOString(),
          open: String(o),
          high: String(h),
          low: String(l),
          close: String(c),
          volume: String(v ?? 0),
        })),
      });
    }

    return sendJson(res, 404, { error: "Неизвестный ресурс моста ccxt." });
  } catch (err) {
    const status = typeof err?.status === "number" ? err.status : 502;
    const safeMsg = redactSecrets(err?.message || "Ошибка локального моста ccxt.");
    return sendJson(res, status, { error: safeMsg });
  }
});

// Start listening only when executed directly (node scripts/ccxt-bridge.mjs),
// so unit tests can import helpers without binding a port.
function isDirectRunEntry() {
  const entry = process.argv[1];
  if (!entry) return false;
  if (import.meta.url === pathToFileURL(entry).href) return true;
  // Node resolves symlinks in import.meta.url, but process.argv[1] keeps the
  // path used by the caller (e.g. macOS /var/folders -> /private/var/folders).
  try {
    return realpathSync.native(fileURLToPath(import.meta.url)) === realpathSync.native(entry);
  } catch {
    return false;
  }
}
if (isDirectRunEntry()) {
  server.listen(PORT, HOST, () => {
    console.log("TradingDesk ccxt bridge (market data + testnet-only orders) listening on http://" + HOST + ":" + PORT);
  });
}
