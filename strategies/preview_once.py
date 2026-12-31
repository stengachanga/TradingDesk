#!/usr/bin/env python3
"""Example robot strategy (P4-5).

Talks to the terminal only over robot IPC v1 on stdin/stdout.
Calls engine methods: get_status, preview, place.
Does not open a broker socket and does not read broker tokens.

Dry-run is the default. A live place is not requested.
If DESK_STRATEGY_PRICE is set and the whitelist is not empty, the strategy
previews and dry-run places one limit order for the first allowed ticker.
"""

from __future__ import annotations

import json
import os
import sys

IPC_VERSION = 1


class BadFrame(Exception):
    """Stdin line is not a JSON object."""


def write_msg(message: dict) -> None:
    sys.stdout.write(json.dumps(message, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def read_msg() -> dict | None:
    line = sys.stdin.readline()
    if line == "":
        return None
    try:
        message = json.loads(line)
    except json.JSONDecodeError as err:
        raise BadFrame from err
    if not isinstance(message, dict):
        raise BadFrame
    return message


def call_engine(call_id: int, method: str, params: dict) -> dict | None:
    write_msg(
        {
            "type": "call",
            "v": IPC_VERSION,
            "id": call_id,
            "method": method,
            "params": params,
        }
    )
    while True:
        message = read_msg()
        if message is None:
            return None
        kind = message.get("type")
        if kind == "shutdown":
            return None
        if kind == "result" and message.get("id") == call_id:
            return message


def strategy_price() -> str | None:
    raw = os.environ.get("DESK_STRATEGY_PRICE", "").strip()
    return raw or None


def preview_accepted(reply: dict | None) -> bool:
    if reply is None or reply.get("ok") is not True:
        return False
    result = reply.get("result")
    return isinstance(result, dict) and result.get("ok") is True


def run_once(status: dict) -> None:
    tickers = status.get("allowedTickers") or []
    price = strategy_price()
    if not tickers or price is None:
        return
    first = tickers[0]
    ticker = first.get("ticker")
    venue = first.get("venue")
    if not ticker or not venue:
        return
    qty = status.get("maxQtyLots") or 1
    order = {
        "ticker": ticker,
        "venue": venue,
        "qtyLots": qty,
        "price": price,
        "side": "buy",
        "dryRun": True,
    }
    preview = call_engine(2, "preview", order)
    if not preview_accepted(preview):
        return
    call_engine(3, "place", order)


def main() -> int:
    try:
        hello = read_msg()
        if not hello or hello.get("type") != "hello" or hello.get("v") != IPC_VERSION:
            return 1
        write_msg({"type": "ready", "v": IPC_VERSION})

        status_reply = call_engine(1, "get_status", {})
        if status_reply and status_reply.get("ok"):
            run_once(status_reply.get("result") or {})

        while True:
            message = read_msg()
            if message is None or message.get("type") == "shutdown":
                return 0
    except BadFrame:
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
