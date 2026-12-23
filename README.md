# Desk Terminal (TradingDesk)

Open-source desktop trading terminal for Windows, macOS, and Linux. Apache-2.0.

Public clone: [github.com/stengachanga/TradingDesk](https://github.com/stengachanga/TradingDesk).

This is **our** UI and product shell (watchlist, chart pane, later ticket, MCP).
It is **not** a QUIK, TWS, or MetaTrader clone, and it does not fork StockSharp.

Live trading is **off**. Orders default to dry-run. A production T-Invest
token is not used in this MVP. A sandbox token stays on your machine.

Полная спецификация полей и возможностей (домен, MCP, UI, режимы live/dry-run):
[docs/spec-ru.md](docs/spec-ru.md).

Ревью спеки ведётся в OpenSpec, не в Speckit. Выполненные ревью, включая
`review-mvp-start` и `sandbox-live-orders`, лежат в `openspec/changes/archive/`,
а их требования — в `openspec/specs/`. Список дыр до первой строки адаптера:
[docs/start-gap-ru.md](docs/start-gap-ru.md). Проверка: `npx openspec validate --all --strict`.

## How to run

### Web UI preview (no native window)

The React shell can run in a browser. This is the same UI Tauri loads.

```bash
cd ui
npm install
npm run dev
```

Opens [http://127.0.0.1:3847](http://127.0.0.1:3847): dark watchlist + empty
chart pane. Quotes are placeholders. No broker connection.

### Desktop app (Tauri 2)

Prerequisites: Rust 1.92+ (CI uses 1.100.1), Node 22+, and the [Tauri 2 OS webview
libraries](https://tauri.app/start/prerequisites/). On Debian/Ubuntu:

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev patchelf pkg-config
```

Window icons live in `apps/desktop/icons/*.b64`. `apps/desktop/build.rs` writes
the PNG/ICO/ICNS files beside those sidecars before Tauri bundles them.

Then, from `ui/` after `npm install`:

```bash
npx tauri dev --config ../apps/desktop/tauri.conf.json
```

Or install `tauri-cli` and run `cargo tauri dev --manifest-path apps/desktop/Cargo.toml` from the repo root.

`cargo test --workspace` runs the Rust crates without opening a window.

## Sandbox token

The adapter can open a TLS channel to the sandbox without a token. Search,
candles, and orders need a sandbox token that only you can issue.

1. On a computer, open [Управление токенами Invest API](https://www.tbank.ru/invest/settings/api/) and sign in. The phone site often sends you to the app, where this page is missing. The page is on `tbank.ru`. If the certificate warning appears, install the Russian Trusted Root CA (Минцифры) or use a browser that already trusts it.
2. You need a brokerage account with identification completed.
3. Turn off «Подтверждение сделок кодом». Trades above the broker's confirmation threshold stay unavailable through the API.
4. Issue the **sandbox** token. Leave the full-access production token for later. A sandbox token is rejected on the production host.
5. Copy the token immediately. The site shows it once. You can issue another one later. It stays valid for about three months after the last use.
6. Put it in a local `.env` (gitignored), copied from `.env.example`:

```bash
TINVEST_SANDBOX_TOKEN=paste-here
```

Do not commit that file, and do not paste the token into chat. Revoke a leaked token at [id.tbank.ru](https://id.tbank.ru/account).

The sandbox account is virtual. The adapter creates it with `OpenSandboxAccount` and can add rubles only. Unfilled sandbox orders disappear at the end of the session. Fills there follow the last trade, not the production order book.

Check the token without printing it:

```bash
cargo run -p desk-adapter-tinvest --example sandbox_smoke
```

The example reads `.env`, opens a sandbox account if you have none, finds `SBER` on `TQBR`, and prints the last trade plus a count of daily candles.

Live bid and ask for the sample board use one sandbox stream. In another terminal:

```bash
cargo run -p desk-adapter-tinvest --example quote_feed
```

That listens on `127.0.0.1:3921`. `npm run dev` in `ui/` proxies `/api` to it, so the watchlist shows bid, ask, and last, and the chart loads candles. Depth is 1 and is not drawn as a ladder. «Проверить» only previews a limit order. «Выставить» sends a sandbox limit when `TINVEST_SANDBOX_LIVE=1` in the local `.env`. The production host stays closed.

## What this repo is

| Path | Role |
| --- | --- |
| `crates/core` | Domain types. Instrument = `ticker` + `venue`. Limit-order preview (lot, price step, notional). |
| `crates/engine` | OMS / market-data bus stub. Live routing hardcoded off. |
| `crates/adapter-tinvest` | T-Invest **sandbox** gRPC client: search, last price, candles, one BBO stream, sandbox limit place/cancel behind `TINVEST_SANDBOX_LIVE=1`. The `quote_feed` example serves the local feed on `127.0.0.1:3921`. |
| `apps/desktop` | Tauri 2 shell (Win / macOS / Linux). |
| `ui` | React + TypeScript + Tailwind: watchlist, candle chart, order ticket («Проверить» / «Выставить»). |
| `docs/` | Russian specification (`spec-ru.md`) and the start-gap note. |
| `openspec/` | Spec review: main specs and changes. |
| `strategies/` | Future examples; not the engine. |

MCP, the blotter, portfolio, DOM, robots, and TRANSAQ/QUIK are **not** in this
slice yet. CI checks the workspace on three OSes and rejects AGPL dependencies.

## License

Apache License 2.0. See `LICENSE` and `NOTICE` (includes the Lightweight
Charts attribution required when that library is added).
