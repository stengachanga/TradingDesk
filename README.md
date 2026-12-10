# Desk Terminal (TradingDesk)

Open-source desktop trading terminal for Windows, macOS, and Linux. Apache-2.0.

Public clone: [github.com/stengachanga/TradingDesk](https://github.com/stengachanga/TradingDesk).

This is **our** UI and product shell (watchlist, chart pane, later ticket, MCP).
It is **not** a QUIK, TWS, or MetaTrader clone, and it does not fork StockSharp.

Live trading is **off**. Orders will default to dry-run. A sandbox token is
required later for T-Invest — **do not** put tokens in this repository.

Полная спецификация полей и возможностей (домен, MCP, UI, режимы live/dry-run):
[docs/spec-ru.md](docs/spec-ru.md).

Ревью спеки ведётся в OpenSpec, не в Speckit. Текущее ревью старта:
`openspec/changes/review-mvp-start`. Список дыр до первой строки адаптера:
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

`cargo test --workspace` runs the Rust stubs without opening a window.

## What this repo is (bootstrap)

| Path | Role |
| --- | --- |
| `crates/core` | Domain types. Instrument = `ticker` + `venue`. |
| `crates/engine` | OMS / market-data bus stub. Live routing hardcoded off. |
| `apps/desktop` | Tauri 2 shell (Win / macOS / Linux). |
| `ui` | React + TypeScript + Tailwind. |
| `strategies/` | Future examples; not the engine. |

T-Invest adapter, MCP, DOM, robots, and TRANSAQ/QUIK are **not** in this
slice. CI checks the workspace on three OSes and rejects AGPL dependencies.

## License

Apache License 2.0. See `LICENSE` and `NOTICE` (includes the Lightweight
Charts attribution required when that library is added).
