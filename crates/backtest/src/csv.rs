//! CSV OHLCV import and backtest trades/equity CSV export (P6-3).

use chrono::{DateTime, NaiveDate, NaiveDateTime};
use desk_core::{ApiError, ErrorCode, Side};

use crate::model::{BacktestTrade, Bar, EquityPoint, OrderType};

/// Parses historical OHLCV candles from CSV text.
/// Accepts headers (time/timestamp/date, open, high, low, close, optional volume)
/// and both comma and semicolon delimiters. Validates OHLC invariants and sorts by time.
pub fn parse_candles_csv(input: &str) -> Result<Vec<Bar>, ApiError> {
    let mut lines = input
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));

    let Some(first) = lines.next() else {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "CSV пустой: нужны строки со свечами OHLCV.",
        ));
    };

    let sep = if first.contains(';') && !first.contains(',') {
        ';'
    } else {
        ','
    };

    let first_cols: Vec<&str> = first
        .split(sep)
        .map(|s| s.trim().trim_matches('"'))
        .collect();
    let has_header = first_cols
        .first()
        .map(|c| {
            let l = c.to_ascii_lowercase();
            l.contains("time") || l.contains("date") || l == "ts" || l == "t"
        })
        .unwrap_or(false);

    let (idx_time, idx_open, idx_high, idx_low, idx_close, idx_vol) = if has_header {
        let find = |names: &[&str]| -> Option<usize> {
            first_cols.iter().position(|col| {
                let l = col.to_ascii_lowercase();
                names.iter().any(|n| l == *n)
            })
        };
        let t = find(&["time", "timestamp", "date", "datetime", "ts", "t"]).ok_or_else(|| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                "В заголовке CSV не найден столбец времени (time/timestamp/date).",
            )
        })?;
        let o = find(&["open", "o"]).ok_or_else(|| {
            ApiError::new(ErrorCode::InvalidArgument, "В CSV не найден столбец open.")
        })?;
        let h = find(&["high", "h"]).ok_or_else(|| {
            ApiError::new(ErrorCode::InvalidArgument, "В CSV не найден столбец high.")
        })?;
        let l = find(&["low", "l"]).ok_or_else(|| {
            ApiError::new(ErrorCode::InvalidArgument, "В CSV не найден столбец low.")
        })?;
        let c = find(&["close", "c"]).ok_or_else(|| {
            ApiError::new(ErrorCode::InvalidArgument, "В CSV не найден столбец close.")
        })?;
        let v = find(&["volume", "vol", "v"]);
        (t, o, h, l, c, v)
    } else {
        if first_cols.len() < 5 {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Ожидается минимум 5 столбцов CSV: time,open,high,low,close[,volume].",
            ));
        }
        (
            0,
            1,
            2,
            3,
            4,
            if first_cols.len() >= 6 { Some(5) } else { None },
        )
    };

    let mut bars = Vec::new();
    let mut parse_row = |row_num: usize, line: &str| -> Result<(), ApiError> {
        let cols: Vec<&str> = line
            .split(sep)
            .map(|s| s.trim().trim_matches('"'))
            .collect();
        let req_max = idx_time
            .max(idx_open)
            .max(idx_high)
            .max(idx_low)
            .max(idx_close);
        if cols.len() <= req_max {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                format!("Строка CSV #{row_num}: недостаточно столбцов."),
            ));
        }
        let time = parse_timestamp(cols[idx_time]).ok_or_else(|| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "Строка CSV #{row_num}: некорректная дата/время '{}'.",
                    cols[idx_time]
                ),
            )
        })?;
        let parse_f = |idx: usize, name: &str| -> Result<f64, ApiError> {
            let v: f64 = cols[idx].parse().map_err(|_| {
                ApiError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "Строка CSV #{row_num}: некорректное число {name}='{}'.",
                        cols[idx]
                    ),
                )
            })?;
            if !v.is_finite() || v <= 0.0 {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "Строка CSV #{row_num}: {name} должно быть конечным положительным числом."
                    ),
                ));
            }
            Ok(v)
        };
        let open = parse_f(idx_open, "open")?;
        let high = parse_f(idx_high, "high")?;
        let low = parse_f(idx_low, "low")?;
        let close = parse_f(idx_close, "close")?;
        if high < low {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                format!("Строка CSV #{row_num}: high ({high}) меньше low ({low})."),
            ));
        }
        let volume = match idx_vol.and_then(|i| cols.get(i)) {
            Some(s) if !s.is_empty() => s.parse::<f64>().unwrap_or(0.0).max(0.0),
            _ => 0.0,
        };
        bars.push(Bar {
            time,
            open,
            high,
            low,
            close,
            volume,
        });
        Ok(())
    };

    if !has_header {
        parse_row(1, first)?;
    }
    for (i, line) in lines.enumerate() {
        parse_row(i + 2, line)?;
    }

    if bars.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "В CSV нет ни одной свечи.",
        ));
    }

    bars.sort_by_key(|b| b.time);
    bars.dedup_by_key(|b| b.time);
    Ok(bars)
}

fn parse_timestamp(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if let Ok(n) = s.parse::<i64>() {
        // Distinguish milliseconds (> 1e11) from seconds.
        return Some(if n.abs() > 100_000_000_000 {
            n / 1000
        } else {
            n
        });
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp());
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(ndt.and_utc().timestamp());
        }
    }
    for fmt in ["%Y-%m-%d", "%Y/%m/%d"] {
        if let Ok(nd) = NaiveDate::parse_from_str(s, fmt) {
            return Some(nd.and_hms_opt(0, 0, 0)?.and_utc().timestamp());
        }
    }
    None
}

/// Exports backtest trades as RFC 4180 CSV.
pub fn export_trades_csv(trades: &[BacktestTrade]) -> String {
    let mut out = String::from(
        "tradeId,orderId,barIndex,time,side,orderType,qty,price,notional,commission,realizedPnl,positionAfter
",
    );
    for t in trades {
        let side = match t.side {
            Side::Buy => "buy",
            Side::Sell => "sell",
        };
        let otype = match t.order_type {
            OrderType::Market => "market",
            OrderType::Limit => "limit",
        };
        out.push_str(&format!(
            "{},{},{},{},{},{},{:.8},{:.8},{:.8},{:.8},{:.8},{:.8}
",
            t.trade_id,
            t.order_id,
            t.bar_index,
            t.time,
            side,
            otype,
            t.qty,
            t.price,
            t.notional,
            t.commission,
            t.realized_pnl,
            t.position_after
        ));
    }
    out
}

/// Exports equity curve as RFC 4180 CSV.
pub fn export_equity_csv(curve: &[EquityPoint]) -> String {
    let mut out = String::from(
        "time,equity,cash,positionQty,drawdownPct
",
    );
    for p in curve {
        out.push_str(&format!(
            "{},{:.6},{:.6},{:.8},{:.6}
",
            p.time, p.equity, p.cash, p.position_qty, p.drawdown_pct
        ));
    }
    out
}
