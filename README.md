# Desk Terminal (TradingDesk)

Open-source desktop trading terminal for Windows, macOS, and Linux. Apache-2.0.

Одна из главных целей — **удобный универсальный агрегатор брокерских счетов пользователя**: все счета у любых российских и зарубежных брокеров в одном терминале, с единым портфелем, позициями, заявками, сделками, аналитикой и одинаковыми защитными механизмами. Брокеры подключаются через общий `BrokerAdapter` и проходят общий набор тестов соответствия; см. [план, фаза 9](docs/plan-ru.md#фаза-9--универсальный-агрегатор-брокерских-счетов-и-новые-брокеры--не-начато).

Public repository: [github.com/stengachanga/TradingDesk](https://github.com/stengachanga/TradingDesk).

This is **our** UI and product shell (watchlist, candle chart, Buy/Sell order ticket, order book and trade tape, blotter, accounts & portfolio, and an MCP server).
It is **not** a QUIK, TWS, or MetaTrader clone, and it does not fork StockSharp.

TRANSAQ (P5-2) loads `TXmlConnector.dll` from a path on the user's Windows machine. The DLL is not in this repository. QUIK (P5-3) sends orders to an already installed terminal through `TRANS2QUIK.DLL` from that installation. A build without those libraries returns `AdapterUnavailable`; T-Invest, Finam, and Alor keep working. `W-broker` and `W-status` show the refusal.

Live trading is **off** by default. Orders default to dry-run. A production T-Invest
token is not used in this MVP and is refused before opening a socket. A sandbox token stays on your machine.

## v2.0.0

- Несколько мониторов: нативные дополнительные окна Tauri 2, сохранение геометрии окон и общий хаб котировок для всех окон.
- Гибкие рабочие столы: docking-раскладка, реестр виджетов, пресеты, экспорт и импорт раскладок без секретов.
- Несколько аккаунтов и три брокера: T-Invest, Финам и Алор (Alor OpenAPI) через единый `accountKey`, токены только в `SecretStore`, live opt-in по подключению, сводный режим «Все счета».
- Аналитика портфеля: локальная история SQLite WAL, TWR, XIRR, P&L, просадка, риск и аллокация; пять виджетов аналитики и read-only инструменты MCP.

## Documentation

- **Полная спецификация (домен, UI, MCP, режимы live/dry-run, прогресс MVP):** [docs/spec-ru.md](docs/spec-ru.md) (MVP M1–M12, план v2 V2-1…V2-8, фаза 2: хоткеи, SMA/RSI, слот плагина, `firstCandleAt`; фаза 3: стакан и лента)
- **План проекта (статусы по фазам, что дальше, границы, риски, обоснования решений):** [docs/plan-ru.md](docs/plan-ru.md)
- **Справочник локального HTTP-feed и модели безопасности (`/api/*`, схемы JSON, `curl`):** [docs/local-feed-api-ru.md](docs/local-feed-api-ru.md)
- **Руководство по MCP v1 серверу (`desk-mcp`, stdio JSON-RPC 2.0, 20 tools: 15 основных (включая `modify_order`) + 4 аналитических + журнал сделок, конфиги клиентов):** [docs/mcp-ru.md](docs/mcp-ru.md)
- **Заметка о старте и сравнении площадок:** [docs/start-gap-ru.md](docs/start-gap-ru.md)
- **Рыночные данные (условия бирж и брокеров, проверка репозитория, черновики оговорок для пользователя):** [docs/market-data-ru.md](docs/market-data-ru.md)
- **План регресса и модель поведения трейдера (персоны, сквозной путь от первого запуска до аналитики, матрица регресса, чеклист нового брокера):** [docs/regression-plan-ru.md](docs/regression-plan-ru.md)
- **План развития v2 (V2-1…V2-8: мониторы, рабочие столы, несколько аккаунтов и брокеров, аналитика; зависимости, противоречия, производительность и надёжность):** [docs/roadmap-v2-ru.md](docs/roadmap-v2-ru.md)
- **Ревью спецификаций в OpenSpec:** завершённые change лежат в `openspec/changes/archive/`, актуальные требования — в `openspec/specs/`. Проверка: `npx openspec validate --all --strict`.

## Рыночные данные

TradingDesk — программа и не содержит рыночных данных. Котировки, стаканы, лента сделок и история свечей появляются только после того, как вы подключите свой брокерский счёт или другой источник.

Данные вы получаете от своего брокера или источника на условиях ваших договоров с брокером и правил биржи или площадки. Соблюдение этих условий — ваша ответственность. Многие биржи и брокеры разрешают использовать полученные данные для себя, но ограничивают их передачу другим лицам, публикацию и распространение.

Локальный API и MCP работают на вашем компьютере. Не открывайте их для других людей или сервисов и не передавайте выгруженные рыночные данные третьим лицам, если это не разрешено условиями вашего брокера и площадки.

При первом запуске и при добавлении подключения брокера терминал показывает уведомление о рыночных данных. Снова открыть его можно кнопкой «Рыночные данные» в виджете «Подключения».

Примеры в документации приведены для описания формата. Проект не связан с биржами и брокерами и не действует от их имени. Этот раздел не является юридической консультацией.

## Prerequisites

- **Rust:** 1.92+ (pinned in `rust-toolchain.toml` / CI: `1.100.1`)
- **Node.js:** 22+
- **Desktop (Tauri 2) only:** [Tauri 2 OS webview libraries](https://tauri.app/start/prerequisites/). On Debian/Ubuntu:

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev patchelf pkg-config
```

## Sandbox token & safety opt-in (`.env`)

The adapter can open a TLS channel to the T-Invest sandbox without a token. Search,
candles, quotes, order listing, and sandbox orders need a **sandbox** token that only you can issue:

1. On a computer, open [Управление токенами Invest API](https://www.tbank.ru/invest/settings/api/) and sign in. (The phone site often redirects to the app, where this page is missing. If a certificate warning appears, install the Russian Trusted Root CA / Минцифры or use a browser that already trusts it.)
2. Make sure your brokerage account has completed identification and turn off «Подтверждение сделок кодом».
3. Issue a **sandbox** token (do not use a production token — it is rejected by the adapter).
4. Copy `.env.example` to a local `.env` (gitignored) and paste the token:

```bash
cp .env.example .env
# Edit .env:
TINVEST_SANDBOX_TOKEN=paste-here
# Optional: set to 1 only when you want to place/cancel limit orders in the sandbox.
# Leave empty for dry-run only. Production stays closed regardless.
TINVEST_SANDBOX_LIVE=
```

Do not commit `.env` and do not paste the token into chat. Revoke a leaked token at [id.tbank.ru](https://id.tbank.ru/account).

Smoke-test the token without printing it:

```bash
cargo run -p desk-adapter-tinvest --example sandbox_smoke
```

## How to run

### 1. Start the local sandbox feed

```bash
cargo run -p desk-adapter-tinvest --example quote_feed
```

Listens on `http://127.0.0.1:3921` (loopback only). Serves live BBO (`/api/stream`, depth 1 — not a DOM), instrument search (`/api/instruments/search`), full instrument cards (`/api/instrument`), candles (`/api/candles`), sandbox accounts & portfolio (`/api/accounts`, `/api/portfolio`), sandbox orders (`/api/orders`), local order preview (`/api/preview`), and sandbox limit place/cancel (`/api/place`, `/api/cancel` behind `TINVEST_SANDBOX_LIVE=1`), all using the unified `ApiError` envelope.

### Live check against real broker APIs

Places one resting 1-lot SBER buy at the lower session limit, or 2% below the best bid when only Finam is configured; retries once at the minimum price Finam names. Then it finds the order in the blotter, cancels it, and turns live off. Run it during trading hours, with `quote_feed` stopped:

```bash
node scripts/live-check.mjs
```

Tokens come from the environment or the gitignored `.env`; an account without a token is skipped:

- `TINVEST_SANDBOX_TOKEN`: T-Invest sandbox token.
- `FINAM_API_TOKEN` and `FINAM_DEMO_ACCOUNT_ID`: token and **demo** account id from [api.finam.ru/tokens](https://api.finam.ru/tokens/). Without the account id the Finam check is read-only.

Finam serves demo and real accounts from the same API. Enabling live for Finam asks for the demo account number, and live then covers only that account.

### 2. Start the Web UI preview (browser)

In a second terminal:

```bash
cd ui
npm install
npm run dev
```

Opens [http://127.0.0.1:3847](http://127.0.0.1:3847). Vite proxies `/api/*` to `http://127.0.0.1:3921`.

### 3. Or run the Desktop app (Tauri 2)

Window icons live in `apps/desktop/icons/*.b64`; `apps/desktop/build.rs` materializes them before bundling.

```bash
cd ui && npm install
npx tauri dev --config ../apps/desktop/tauri.conf.json
```

Or from the repo root with `tauri-cli`: `cargo tauri dev --manifest-path apps/desktop/Cargo.toml`.

## Using the Order Ticket (Buy/Sell) & Blotter

1. **Select an instrument** in the watchlist (e.g. `SBER · MOEX`). The chart loads candles (`1m`, `5m`, `1h`, `D`) and shows the live BBO strip.
2. **Choose side («Купить» / «Продать»)** in the order ticket, enter **lots** and **limit price** (placeholder suggests `ask` for Buy and `bid` for Sell).
3. **Click «Проверить»** (`POST /api/preview`) or press **Enter** while the ticket is focused: checks lot size, price step, and notional locally without touching the broker book.
4. **Click «Выставить покупку» / «Выставить продажу»** (`POST /api/place`) or press **Ctrl+Enter** (⌘+Enter) while the ticket is focused:
   - Enabled **only** when `TINVEST_SANDBOX_LIVE=1` is set in the feed process **and** the last preview succeeded for the exact current ticker, side, lots, price, and account.
   - Changing any field (ticker, side, lots, price) or finishing a placement resets the preview so you cannot accidentally submit an unchecked order.
   - A hint line under the buttons always explains why the button is disabled or what it will send.
   - Keyboard place and cancel use the same live/preview lock as the buttons. OS shortcuts (copy/paste, Alt+Tab, F5) are not captured.
5. **Inspect & cancel orders in the Blotter** («Заявки» tab, `GET /api/orders`):
   - Displays active/recent sandbox orders (time, instrument, side, type, filled/requested lots, price, status, order ID).
   - Refreshes automatically right after placing an order, polls every 5 seconds while the quote stream is live, and has a manual **«Обновить»** button.
   - Click **«Отменить»** on any `new` or `partiallyFilled` order (`POST /api/cancel`, requires `TINVEST_SANDBOX_LIVE=1`) to cancel it in the sandbox and refresh the table.
   - With the ticket focused, **Ctrl+Shift+Backspace** cancels the last cancellable order on the active account (same live opt-in). The shortcut list is in the ticket and in the **Горячие клавиши** (`W-hotkeys`) widget.

6. **Inspect Accounts & Portfolio** («Портфель» tab, `GET /api/accounts` + `GET /api/portfolio`):
   - Shows the sandbox account (with a selector when more than one account exists), total valuation, expected yield %, cash balances (`available` / `blocked` per currency), and open positions (instrument, kind, qty, average price, current price, expected yield in green/red).
   - Polls every 10 seconds while the quote stream is live, refreshes automatically after placing an order, and has a manual **«Обновить»** button.

## Testing & verification

```bash
# Rust unit tests (workspace or individual crates if WebKitGTK is not installed)
cargo test --workspace --locked

# UI unit tests (workspace registry, presets, layout persistence, link channels)
npm run test:ui
cargo fmt --all -- --check

# UI typecheck + production bundle
npm run build:ui

# License check (fails on AGPL npm packages)
npm run check:licenses

# OpenSpec validation
npx openspec validate --all --strict
```

## Repository layout

| Path | Role |
| --- | --- |
| `crates/core` | Domain types (`InstrumentId` = `ticker` + `venue`, `Instrument`, `Side`, `DecimalString`, `ApiError`/`ErrorCode`) and local limit-order preview (`preview_limit_order_with_side`). |
| `crates/engine` | OMS state machine (`OmsStore`, §14.1 transitions, `reconcile_snapshot` from authoritative broker snapshots). Live routing hardcoded off. |
| `crates/mcp` | MCP v1 stdio JSON-RPC 2.0 server (`desk-mcp`) exposing all 14 MVP tools with dry-run defaults, `LiveDisabled` gate, and `ApiError` (`isError: true`). |
| `crates/adapter-tinvest` | T-Invest **sandbox** gRPC client: search, last price, candles, single BBO stream, order listing (`GetSandboxOrders`), and sandbox limit place/cancel (Buy/Sell) behind `TINVEST_SANDBOX_LIVE=1`. Includes `quote_feed` and `sandbox_smoke` examples. |
| `apps/desktop` | Tauri 2 shell (Windows / macOS / Linux). |
| `ui` | React + TypeScript + Tailwind: TopBar connection status, instrument search + watchlist, full instrument card, Lightweight Charts candle pane, Buy/Sell order ticket, blotter with status filters/details/cancel, portfolio tab, and unified `ErrorBanner`. |
| `docs/` | Russian specification (`spec-ru.md`), project plan (`plan-ru.md`), local feed API guide (`local-feed-api-ru.md`), and start-gap note. |
| `openspec/` | Spec review: active `openspec/specs/` and archived changes. |
| `crates/robots` | Isolated robot sidecar (`desk-robot`) and IPC v1. No broker adapters. |
| `strategies/` | Example strategies; not the engine. `preview_once.py` talks IPC v1 and calls only the engine. |

All MVP milestones (**M1–M12**) are complete. v2 progress: V2-1 (multi-account domain) and V2-2 (flexible workspaces: `dockview-react` docking, widget registry `W-*`, colour link channels, presets, versioned layout in `localStorage` with export/import) and V2-3 (shared `desk-backend`, connection manager with OS keychain/env secret store, `/api/connections`, mandatory `accountKey` for place/cancel in HTTP and MCP, SQLite order journal, `W-connections` and account selector) and V2-4 (multi-monitor: native Tauri 2 windows `desk-win-*`, `window-layout.json` with disconnected-monitor fallback, shared `QuoteHub` with bounded per-window queues, cross-window colour-channel sync) and V2-5 (second broker: `desk-adapter-finam` over the Finam Trade API REST gateway with secret → JWT auth, ISIN-based cross-broker instrument mapping, Finam routing by `accountKey` in HTTP and MCP, broker badges and the «Все счета» multi-broker portfolio) and V2-6 (local SQLite WAL history in `desk-analytics`: operations ledger, daily NAV and position snapshots, FX rates; TWR, MWR/XIRR, FIFO P&L, drawdown, volatility/Sharpe/Sortino, allocation/HHI; read-only `/api/analytics/*` endpoints and `POST /api/analytics/sync`) and V2-7 (five portfolio analytics widgets `W-analytics-summary`, `W-allocation`, `W-equity-curve`, `W-pnl-attribution`, `W-risk` in the «Портфель и аналитика» preset with shared period, base currency and account scope and a «Синхронизировать» button; four read-only MCP tools `get_portfolio_analytics`, `get_allocation`, `get_equity_curve`, `get_operations_summary`) are implemented. Phase 2 is complete: P2-3 ticket hotkeys (`W-hotkeys`), P2-4 SMA/RSI on the chart via TA-Lib (`W-indicators`, BSD `ta-lib`, not a hand-rolled RSI), P2-5 local plugin slot (`W-plugin`), and P2-6 chart history bound (`firstCandleAt`). Phase 3 is on `main`: order book (`W-dom`) and trade tape (`W-tape`) from the T-Invest sandbox, click-to-ticket price and size, and cancel-all behind the live opt-in. P4-1 through P4-5 are in: the `desk-robot` sidecar talks to the engine over IPC, `W-robots` shows name, status and account, `W-robot-config` sets the ticker whitelist and `maxQtyLots`, `W-kill` stops every robot, `W-robot-log` shows robot events, and `strategies/preview_once.py` is an example that calls only the engine. `maxLoss` stops a robot when account loss reaches the limit, including when the broker leaves `expectedYield` empty. P5-1 adds `GET /api/brokers` and `W-broker`: TRANSAQ and QUIK stay unavailable outside Windows, and a connection to them returns `AdapterUnavailable`. TRANSAQ/QUIK trading adapters stay later; see [docs/plan-ru.md](docs/plan-ru.md). Build the sidecar with `cargo build -p desk-robots` before starting a robot. CI checks the workspace on Ubuntu, Windows, and macOS and rejects AGPL dependencies.

## License

Apache License 2.0. See `LICENSE` and `NOTICE` (includes the Lightweight
Charts attribution).

## Крипто-заявки в тестовой сети (ccxt sandbox, P6-2b)

Локальный мост `scripts/ccxt-bridge.mjs` слушает только `127.0.0.1:3931` и работает с `ccxt` (MIT), установленным пользователем отдельно (`npm install ccxt`). Выставление и снятие лимитных крипто-заявок поддерживается **только в тестовой сети биржи** (`exchange.setSandboxMode(true)`); mainnet в этом срезе невозможен.

Ключи тестовой сети задаются **только** через переменные окружения процесса моста (не хранятся в репозитории, не передаются по HTTP, не логируются и маскируются в ошибках):

```bash
# Пример для Binance Spot Testnet (https://testnet.binance.vision/)
export CCXT_TESTNET_BINANCE_API_KEY="ваш_ключ_тестовой_сети"
export CCXT_TESTNET_BINANCE_SECRET="ваш_секрет_тестовой_сети"
# Опционально (для бирж с passphrase, например OKX):
# export CCXT_TESTNET_OKX_PASSWORD="ваш_пароль_тестовой_сети"
# Опционально (общий локальный секрет между backend и мостом):
# export CCXT_BRIDGE_TOKEN="случайный_локальный_токен"

node scripts/ccxt-bridge.mjs
```

В интерфейсе: добавьте подключение «Крипта (ccxt)» в `W-connections`, при необходимости включите `live` именно для этого подключения (бейдж «ТЕСТОВАЯ СЕТЬ»), выберите криптопару, проверьте заявку кнопкой «Проверить (dry-run)» и выставьте лимитную заявку в тестовую сеть.

### Какие биржи поддерживают заявки в тестовой сети

| Биржа (id ccxt) | Лимитные заявки в тестовой сети |
| --- | --- |
| Binance (`binance`) | Да |
| Bybit (`bybit`) | Да |
| OKX (`okx`) | Да |
| Kraken (`kraken`) | Нет — только рыночные данные и dry-run |

Таблица проверена локально, без обращений к биржам, для ccxt 4.6.0. Мост определяет возможность по установленной версии ccxt: у биржи должен быть адрес тестовой сети (`urls.test`) и метод `setSandboxMode`. Поэтому список может отличаться в другой версии ccxt. Если тестовой сети нет, `W-ticket` и `W-connections` сразу показывают «Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run», а кнопка выставления неактивна; рыночные данные и dry-run продолжают работать.

В ccxt 4.6.0 тестовый режим доступен у следующих бирж, поддерживаемых мостом: `alpaca`, `apex`, `bequant`, `binance`, `binancecoinm`, `binanceus`, `binanceusdm`, `bingx`, `bitso`, `blofin`, `btse`, `bullish`, `bybit`, `bybiteu`, `bybitid`, `cryptocom`, `delta`, `deribit`, `derive`, `dydx`, `extended`, `fmfwio`, `gate`, `gateeu`, `gemini`, `grvt`, `hashkey`, `hitbtc`, `hollaex`, `hyperliquid`, `kalshi`, `lighter`, `modetrade`, `myokx`, `nado`, `ndax`, `okx`, `okxus`, `pacifica`, `paradex`, `phemex`, `poloniex`, `weex`, `woo`, `woofipro`, `zebpay`. Это означает только наличие тестового адреса в ccxt; реальные заявки не проверялись, и часть бирж ориентирована на другие рынки, кроме спотовых. Тестового режима нет, например, у `kraken`, `coinbase`, `kucoin` и `bitget`.

## Исторический бэктест (`W-backtest`, P6-3)

Встроенный движок `desk-backtest` запускает стратегии (`sma_cross`, `rsi_reversion`, `buy_and_hold`, `limit_grid`, а также роботов фазы 4 по `robot IPC v1`) на исторических свечах подключённых адаптеров или из CSV без выставления реальных заявок. Подробная модель исполнения, формула Sharpe и бенчмарк (525 600 минутных свечей за 21 мс в release) описаны в [`docs/backtest-ru.md`](docs/backtest-ru.md).

Лицензионная политика: **NautilusTrader (LGPL-3.0)** запрещён и не используется; **QuantConnect LEAN (Apache-2.0)** не встраивается в сборку (опциональный внешний follow-up через CSV/JSON экспорт).
