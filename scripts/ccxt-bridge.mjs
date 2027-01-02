#!/usr/bin/env node
/**
 * Local read-only HTTP bridge for TradingDesk P6-1 (ccxt market data).
 *
 * - Listens ONLY on loopback (127.0.0.1:3931 by default; override via CCXT_BRIDGE_PORT).
 * - Uses public unauthenticated ccxt market-data endpoints only (no API keys, no orders).
 * - `ccxt` (MIT) is an optional runtime peer installed by the user (`npm install ccxt`),
 *   so TradingDesk's repository itself stays dependency-free and license-clean.
 */

import http from "node:http";
import { pathToFileURL } from "node:url";

const HOST = "127.0.0.1";
const PORT = Number(process.env.CCXT_BRIDGE_PORT || 3931);

let ccxtModule = null;
const exchangeCache = new Map();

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

async function getExchange(rawId) {
  const id = String(rawId || "").trim().toLowerCase();
  if (!/^[a-z0-9]{2,12}$/.test(id) || id === "moex" || id === "spbx") {
    const err = new Error(`Некорректный идентификатор биржи ccxt: ${rawId}`);
    err.status = 400;
    throw err;
  }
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

function sendJson(res, status, payload) {
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "content-length": Buffer.byteLength(body),
  });
  res.end(body);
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
    const name = (m.base || sym) + " / " + (m.quote || "USDT") + " (" + venue + ")";
    if (q && !sym.includes(q) && !name.toUpperCase().includes(q)) continue;
    const [tier, sub] = searchRank(q, m);
    matches.push({
      tier,
      sub,
      order: order++,
      row: {
        symbol: sym,
        venue,
        name,
        quote: String(m.quote || "USDT").toUpperCase(),
        priceStep: priceStepFromMarket(m),
        active: m.active !== false,
      },
    });
  }
  matches.sort((a, b) => a.tier - b.tier || a.sub - b.sub || a.order - b.order);
  return matches.slice(0, cap).map((x) => x.row);
}

/** Exact spot market lookup by symbol (case-insensitive), or null. */
export function findExactMarket(loaded, symbol, venue) {
  const target = String(symbol || "").trim().toUpperCase();
  if (!target) return null;
  for (const m of Object.values(loaded || {})) {
    if (!m || !m.symbol || m.spot === false) continue;
    if (String(m.symbol).toUpperCase() !== target) continue;
    return {
      symbol: target,
      venue,
      name: (m.base || target) + " / " + (m.quote || "USDT") + " (" + venue + ")",
      quote: String(m.quote || "USDT").toUpperCase(),
      priceStep: priceStepFromMarket(m),
      active: m.active !== false,
    };
  }
  return null;
}

const server = http.createServer(async (req, res) => {
  try {
    if (req.method !== "GET") {
      return sendJson(res, 405, { error: "Поддерживаются только read-only GET-запросы (P6-1)." });
    }
    const url = new URL(req.url || "/", `http://${HOST}:${PORT}`);
    if (url.pathname === "/health") {
      return sendJson(res, 200, { ok: true, readOnly: true });
    }
    const parts = url.pathname.replace(/^\/+/, "").split("/");
    if (parts.length !== 4 || parts[0] !== "v1" || parts[1] !== "exchanges") {
      return sendJson(res, 404, { error: "Маршрут не найден." });
    }
    const [, , exchangeId, resource] = parts;
    const ex = await getExchange(exchangeId);
    const venue = exchangeId.toUpperCase();

    if (resource === "markets") {
      const q = (url.searchParams.get("query") || "").trim().toUpperCase();
      const limit = Math.min(50, Math.max(1, Number(url.searchParams.get("limit") || 25)));
      const loaded = await ex.loadMarkets();
      return sendJson(res, 200, { markets: searchMarkets(loaded, q, limit, venue) });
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
      return sendJson(res, 200, { market });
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
      const tf = url.searchParams.get("timeframe") || "1h";
      const limit = Math.min(200, Math.max(1, Number(url.searchParams.get("limit") || 100)));
      const rows = await ex.fetchOHLCV(symbol, tf, undefined, limit);
      const candles = (rows || []).map(([ts, o, h, l, c, v]) => ({
        time: new Date(ts).toISOString(),
        open: String(o),
        high: String(h),
        low: String(l),
        close: String(c),
        volume: String(v ?? 0),
      }));
      return sendJson(res, 200, { candles });
    }

    return sendJson(res, 404, { error: "Неизвестный ресурс ccxt." });
  } catch (err) {
    const status = typeof err?.status === "number" ? err.status : 503;
    return sendJson(res, status, { error: err?.message || String(err) });
  }
});

// Start listening only when executed directly (node scripts/ccxt-bridge.mjs),
// so tests can import the ranking helpers without opening a port.
const isMain = process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;
if (isMain) {
  server.listen(PORT, HOST, () => {
    console.log("TradingDesk ccxt read-only bridge listening on http://" + HOST + ":" + PORT);
  });
}

export { server };
