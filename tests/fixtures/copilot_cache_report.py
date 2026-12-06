#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# ///
"""Read-only prompt-cache cost breakdown for local GitHub Copilot CLI sessions.

Reads ~/.copilot/session-store.db (table assistant_usage_events) using each call's
recorded token_details_json rates (so Fusion discounts and long-context tiers match
exact billed nano-AIU totals).

Examples:
    uv run scripts/copilot_cache_report.py
    uv run scripts/copilot_cache_report.py --days 7 --top 10
    uv run scripts/copilot_cache_report.py --session 44dda8a5 --all-turns
"""

import argparse
import json
import os
import sqlite3
import sys
from collections import defaultdict
from datetime import datetime, timedelta, timezone

NANO_PER_USD = 1e11  # 1 AI Credit = 1e9 nano_aiu = $0.01 USD -> $1 = 1e11 nano_aiu


def parse_ts(value: str) -> datetime:
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def provider_family(model: str, has_1h_write: bool) -> str:
    if "claude" in model:
        return "Claude 1h" if has_1h_write else "Claude 5m"
    if "gpt" in model:
        return "OpenAI"
    if "gemini" in model:
        return "Gemini"
    return "Other"


def gap_bucket(gap_sec: float) -> str:
    if gap_sec < 300:
        return "0-5m"
    if gap_sec < 1800:
        return "5-30m"
    if gap_sec < 3600:
        return "30-60m"
    return ">60m"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Prompt-cache cost breakdown for local Copilot CLI sessions."
    )
    parser.add_argument(
        "--days",
        type=int,
        default=30,
        help="Lookback window in days (0 for all history). Default: 30.",
    )
    parser.add_argument(
        "--top",
        type=int,
        default=15,
        help="Number of top sessions to list. Default: 15.",
    )
    parser.add_argument(
        "--session",
        type=str,
        default=None,
        help="Session ID prefix to inspect turn-by-turn.",
    )
    parser.add_argument(
        "--all-turns",
        action="store_true",
        help="With --session, print every call instead of only misses and large turns.",
    )
    parser.add_argument(
        "--db",
        type=str,
        default="~/.copilot/session-store.db",
        help="Path to Copilot CLI session-store.db (opened read-only).",
    )
    return parser.parse_args()


def main() -> None:
    args = parse_args()
    db_path = os.path.expanduser(args.db)
    if not os.path.exists(db_path):
        print(f"Database not found: {db_path}", file=sys.stderr)
        sys.exit(1)

    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    cur = conn.cursor()

    sessions_meta = {}
    for sid, repo, cwd, summary, created_at in cur.execute(
        "SELECT id, repository, cwd, summary, created_at FROM sessions"
    ):
        label = repo or (os.path.basename(cwd.rstrip("/")) if cwd else "unknown")
        sessions_meta[sid] = {
            "repo": label,
            "summary": (summary or "").replace("\n", " ").strip()[:50],
            "created_at": created_at or "",
        }

    where = ["token_details_json IS NOT NULL"]
    params: list[str] = []
    cutoff_label = "all history"
    if args.days > 0 and not args.session:
        cutoff = (datetime.now(timezone.utc) - timedelta(days=args.days)).strftime(
            "%Y-%m-%dT%H:%M:%SZ"
        )
        where.append("created_at >= ?")
        params.append(cutoff)
        cutoff_label = f"last {args.days} days (since {cutoff})"
    if args.session:
        where.append("session_id LIKE ?")
        params.append(f"{args.session}%")
        cutoff_label = f"session prefix {args.session!r}"

    query = f"""
        SELECT id, session_id, turn_index, agent_id, model, initiator,
               total_nano_aiu, token_details_json, created_at
        FROM assistant_usage_events
        WHERE {' AND '.join(where)}
        ORDER BY created_at ASC, id ASC
    """
    rows = cur.execute(query, params).fetchall()
    conn.close()

    if not rows:
        print(f"No usage rows found for {cutoff_label}.")
        return

    print(f"Report window: {cutoff_label} | {len(rows):,} model calls\n")

    def empty_stats() -> dict:
        return {
            "calls": 0,
            "prompt_tok": 0,
            "read_tok": 0,
            "write_tok": 0,
            "write_1h_tok": 0,
            "uncached_in_tok": 0,
            "out_tok": 0,
            "c_in": 0.0,
            "c_read": 0.0,
            "c_write": 0.0,
            "c_write_1h": 0.0,
            "c_out": 0.0,
            "c_actual": 0.0,
            "c_no_cache": 0.0,
            "misses": 0,
            "miss_extra_usd": 0.0,
        }

    model_stats = defaultdict(empty_stats)
    session_stats = defaultdict(
        lambda: {**empty_stats(), "models": defaultdict(int), "first_ts": None, "events": []}
    )
    prev_call: dict[tuple[str, str, str], tuple[datetime, int]] = {}
    gap_buckets = defaultdict(lambda: {"total": 0, "miss": 0})
    write_1h_sessions = defaultdict(
        lambda: {"calls": 0, "tokens": 0, "usd": 0.0, "models": set()}
    )

    for (
        _row_id,
        sid,
        _turn_idx,
        agent_id,
        model,
        initiator,
        total_nano,
        tdj,
        ts_str,
    ) in rows:
        items = json.loads(tdj)
        by_type: dict[str, int] = {}
        rates: dict[str, float] = {}
        for item in items:
            tt = item["tokenType"]
            by_type[tt] = by_type.get(tt, 0) + item["tokenCount"]
            rates[tt] = item["costPerBatch"] / item["batchSize"]

        t_in = by_type.get("input", 0)
        t_rd = by_type.get("cache_read", 0)
        t_wr = by_type.get("cache_write", 0)
        t_wr1h = by_type.get("cache_write_1h", 0)
        t_out = by_type.get("output", 0)
        prompt_tok = t_in + t_rd + t_wr + t_wr1h

        in_rate = rates.get("input", 0.0)
        rd_rate = rates.get("cache_read", 0.0)

        c_in = (t_in * in_rate) / NANO_PER_USD
        c_rd = (t_rd * rd_rate) / NANO_PER_USD
        c_wr = (t_wr * rates.get("cache_write", 0.0)) / NANO_PER_USD
        c_wr1h = (t_wr1h * rates.get("cache_write_1h", 0.0)) / NANO_PER_USD
        c_out = (t_out * rates.get("output", 0.0)) / NANO_PER_USD
        c_actual = (
            (total_nano / NANO_PER_USD)
            if total_nano is not None
            else (c_in + c_rd + c_wr + c_wr1h + c_out)
        )
        c_no_cache = (prompt_tok * in_rate) / NANO_PER_USD + c_out

        ts = parse_ts(ts_str)
        stream_key = (sid, agent_id or "main", model)
        is_miss = False
        miss_extra_usd = 0.0
        gap_sec = None

        if stream_key in prev_call:
            prev_ts, prev_prompt = prev_call[stream_key]
            gap_sec = (ts - prev_ts).total_seconds()
            if initiator != "compaction" and prev_prompt >= 10_000 and prompt_tok >= 10_000:
                if t_rd < 0.5 * prev_prompt:
                    is_miss = True
                    missed_prefix = max(0, min(prev_prompt, prompt_tok) - t_rd)
                    actual_prefix_rate = (
                        rates.get("cache_write_1h", in_rate)
                        if t_wr1h >= missed_prefix
                        else (
                            rates.get("cache_write", in_rate)
                            if t_wr >= missed_prefix
                            else in_rate
                        )
                    )
                    miss_extra_usd = (
                        missed_prefix * max(0.0, actual_prefix_rate - rd_rate) / NANO_PER_USD
                    )

                fam = provider_family(model, t_wr1h > 0)
                gb = gap_buckets[(fam, gap_bucket(gap_sec))]
                gb["total"] += 1
                if is_miss:
                    gb["miss"] += 1

        prev_call[stream_key] = (ts, prompt_tok)

        if t_wr1h > 0:
            w1 = write_1h_sessions[sid]
            w1["calls"] += 1
            w1["tokens"] += t_wr1h
            w1["usd"] += c_wr1h
            w1["models"].add(model)

        for target in (model_stats[model], session_stats[sid]):
            target["calls"] += 1
            target["prompt_tok"] += prompt_tok
            target["read_tok"] += t_rd
            target["write_tok"] += t_wr
            target["write_1h_tok"] += t_wr1h
            target["uncached_in_tok"] += t_in
            target["out_tok"] += t_out
            target["c_in"] += c_in
            target["c_read"] += c_rd
            target["c_write"] += c_wr
            target["c_write_1h"] += c_wr1h
            target["c_out"] += c_out
            target["c_actual"] += c_actual
            target["c_no_cache"] += c_no_cache
            if is_miss:
                target["misses"] += 1
                target["miss_extra_usd"] += miss_extra_usd

        ss = session_stats[sid]
        ss["models"][model] += 1
        if ss["first_ts"] is None:
            ss["first_ts"] = ts_str
        ss["events"].append(
            {
                "ts": ts_str,
                "model": model,
                "agent": agent_id or "main",
                "init": initiator or "",
                "prompt": prompt_tok,
                "rd": t_rd,
                "wr": t_wr + t_wr1h,
                "in": t_in,
                "out": t_out,
                "c_actual": c_actual,
                "gap_sec": gap_sec,
                "miss": is_miss,
                "miss_extra": miss_extra_usd,
            }
        )

    # 1. Breakdown by model
    print("=== 1. BREAKDOWN BY MODEL ===")
    hdr = (
        f"{'Model':20s} | {'Calls':>5s} | {'Hit%':>5s} | {'Input$':>7s} | {'Write$':>7s} | "
        f"{'Read$':>7s} | {'Out$':>7s} | {'Actual$':>8s} | {'0%Cache$':>9s} | {'Saved$':>8s} | "
        f"{'Misses':>6s} | {'Miss+$':>7s}"
    )
    print(hdr)
    print("-" * len(hdr))
    tot = empty_stats()
    for model, s in sorted(model_stats.items(), key=lambda kv: kv[1]["c_actual"], reverse=True):
        hit = (s["read_tok"] / s["prompt_tok"] * 100) if s["prompt_tok"] else 0.0
        wr_all = s["c_write"] + s["c_write_1h"]
        saved = s["c_no_cache"] - s["c_actual"]
        print(
            f"{model:20s} | {s['calls']:5d} | {hit:4.1f}% | {s['c_in']:7.2f} | {wr_all:7.2f} | "
            f"{s['c_read']:7.2f} | {s['c_out']:7.2f} | {s['c_actual']:8.2f} | "
            f"{s['c_no_cache']:9.2f} | {saved:8.2f} | {s['misses']:6d} | {s['miss_extra_usd']:7.2f}"
        )
        for key in tot:
            tot[key] += s[key]
    print("-" * len(hdr))
    tot_hit = (tot["read_tok"] / tot["prompt_tok"] * 100) if tot["prompt_tok"] else 0.0
    tot_wr = tot["c_write"] + tot["c_write_1h"]
    tot_saved = tot["c_no_cache"] - tot["c_actual"]
    print(
        f"{'TOTAL':20s} | {int(tot['calls']):5d} | {tot_hit:4.1f}% | {tot['c_in']:7.2f} | "
        f"{tot_wr:7.2f} | {tot['c_read']:7.2f} | {tot['c_out']:7.2f} | {tot['c_actual']:8.2f} | "
        f"{tot['c_no_cache']:9.2f} | {tot_saved:8.2f} | {int(tot['misses']):6d} | "
        f"{tot['miss_extra_usd']:7.2f}"
    )

    if args.session:
        print("\n=== TURN-BY-TURN BREAKDOWN ===")
        for sid, s in session_stats.items():
            meta = sessions_meta.get(sid, {"repo": "unknown", "summary": ""})
            print(f"\nSession {sid} ({meta['repo']}): {meta['summary']}")
            print(
                f"Actual=${s['c_actual']:.2f} | 0%-cache=${s['c_no_cache']:.2f} | "
                f"Saved=${s['c_no_cache']-s['c_actual']:.2f} | "
                f"Misses={s['misses']} | Extra miss cost=${s['miss_extra_usd']:.2f}"
            )
            for idx, ev in enumerate(s["events"], 1):
                show = (
                    args.all_turns
                    or idx == 1
                    or ev["miss"]
                    or (ev["gap_sec"] is not None and ev["gap_sec"] >= 300)
                    or ev["c_actual"] >= 0.40
                )
                if not show:
                    continue
                gap = f"{ev['gap_sec']/60:.1f}m" if ev["gap_sec"] is not None else "start"
                flag = " << MISS" if ev["miss"] else ""
                print(
                    f"  #{idx:3d} {ev['ts'][11:19]}Z | gap {gap:>7s} | {ev['model']:18s} | "
                    f"prompt={ev['prompt']:7,d} rd={ev['rd']:7,d} wr={ev['wr']:7,d} "
                    f"in={ev['in']:6,d} out={ev['out']:5,d} | ${ev['c_actual']:.3f}{flag}"
                )
        return

    # 2. Top sessions
    print(f"\n=== 2. TOP {args.top} MOST EXPENSIVE SESSIONS ===")
    shdr = (
        f"{'Session':8s} | {'Date':10s} | {'Repo':22s} | {'Model':18s} | {'Calls':>5s} | "
        f"{'Hit%':>5s} | {'In+Wr$':>7s} | {'Read$':>6s} | {'Out$':>6s} | {'Actual$':>7s} | "
        f"{'0%C$':>7s} | {'Miss':>4s} | {'Miss+$':>6s} | Summary"
    )
    print(shdr)
    print("-" * len(shdr))
    top_sessions = sorted(
        session_stats.items(), key=lambda kv: kv[1]["c_actual"], reverse=True
    )[: args.top]
    for sid, s in top_sessions:
        meta = sessions_meta.get(sid, {"repo": "unknown", "summary": ""})
        prim_model = max(s["models"].items(), key=lambda kv: kv[1])[0]
        if len(s["models"]) > 1:
            prim_model = prim_model[:15] + f"+{len(s['models'])-1}"
        hit = (s["read_tok"] / s["prompt_tok"] * 100) if s["prompt_tok"] else 0.0
        in_wr = s["c_in"] + s["c_write"] + s["c_write_1h"]
        dt = (s["first_ts"] or "")[:10]
        print(
            f"{sid[:8]:8s} | {dt:10s} | {meta['repo'][:22]:22s} | {prim_model[:18]:18s} | "
            f"{s['calls']:5d} | {hit:4.1f}% | {in_wr:7.2f} | {s['c_read']:6.2f} | "
            f"{s['c_out']:6.2f} | {s['c_actual']:7.2f} | {s['c_no_cache']:7.2f} | "
            f"{s['misses']:4d} | {s['miss_extra_usd']:6.2f} | {meta['summary']}"
        )

    # 3. Prefix-miss rate by idle gap
    print("\n=== 3. PREFIX-MISS RATE BY IDLE GAP (>=10K CONTEXT, <50% PREFIX RETAINED) ===")
    print(
        f"{'Family':10s} | {'0-5m (miss/tot)':18s} | {'5-30m (miss/tot)':18s} | "
        f"{'30-60m (miss/tot)':18s} | {'>60m (miss/tot)':18s}"
    )
    print("-" * 92)
    for fam in ("Claude 5m", "Claude 1h", "OpenAI", "Gemini"):
        parts = []
        for b in ("0-5m", "5-30m", "30-60m", ">60m"):
            gb = gap_buckets[(fam, b)]
            if gb["total"] == 0:
                parts.append(f"{'-':18s}")
            else:
                pct = gb["miss"] / gb["total"] * 100
                parts.append(f"{pct:5.1f}% ({gb['miss']}/{gb['total']})".ljust(18))
        print(f"{fam:10s} | " + " | ".join(parts))

    # 4. 1-hour cache writes
    if write_1h_sessions:
        print("\n=== 4. SESSIONS WITH cache_write_1h (2.0x WRITE RATE) ===")
        for sid, info in sorted(
            write_1h_sessions.items(), key=lambda kv: kv[1]["usd"], reverse=True
        ):
            meta = sessions_meta.get(sid, {"repo": "unknown", "summary": ""})
            print(
                f"{sid[:8]} | {meta['repo'][:24]:24s} | models={','.join(sorted(info['models']))} | "
                f"calls={info['calls']} | tokens={info['tokens']:,} | cost=${info['usd']:.2f} | "
                f"{meta['summary']}"
            )


if __name__ == "__main__":
    main()
