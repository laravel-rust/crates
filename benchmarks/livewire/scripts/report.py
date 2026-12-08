#!/usr/bin/env python3
"""Writes a benchmark run's results as Markdown.

    report.py RESULTS_JSON

bench.py calls `markdown` for results.md. Every number is a median of the run's rounds.
"""

import json
import sys

SERVERS = ["fpm", "octane", "rust"]
SHORT = {"fpm": "PHP-FPM + nginx", "octane": "Octane + FrankenPHP", "rust": "laravel-livewire (Rust)"}


def rate(value):
    if value is None:
        return "–"
    return f"{value:,.0f}" if value >= 100 else f"{value:,.1f}"


def ms(value):
    if value is None:
        return "–"
    return f"{value:.2f}" if value < 10 else f"{value:.1f}"


def mb(value):
    return "–" if value is None else f"{value:,.0f}"


def servers_of(results):
    return [key for key in SERVERS if key in results.get("summary", {})]


def table(header, rows, numeric=True):
    align = "---:" if numeric else "---"
    lines = ["| " + " | ".join(header) + " |", "| " + " | ".join(["---"] + [align] * (len(header) - 1)) + " |"]
    lines += ["| " + " | ".join(row) + " |" for row in rows]
    return "\n".join(lines)


def throughput_table(results, connections):
    keys = servers_of(results)
    summary = results["summary"]
    header = ["Scenario"] + [SHORT[key] for key in keys]
    php = [key for key in keys if key != "rust"]
    if "rust" in keys and php:
        header.append("Rust ÷ faster PHP")
    rows = []
    for scenario in results["scenarios"]:
        name = scenario["key"]
        values = {key: summary[key]["load"][name][str(connections)]["rps"] for key in keys}
        row = [scenario["title"]] + [rate(values[key]) for key in keys]
        if "rust" in keys and php:
            best = max((values[key] for key in php if values[key]), default=None)
            row.append(f"{values['rust'] / best:.1f}×" if best and values["rust"] else "–")
        rows.append(row)
    return table(header, rows)


def latency_table(results, connections):
    keys = servers_of(results)
    summary = results["summary"]
    header = ["Scenario"] + [SHORT[key] for key in keys]
    rows = []
    for scenario in results["scenarios"]:
        row = [scenario["title"]]
        for key in keys:
            found = summary[key]["load"][scenario["key"]][str(connections)]
            row.append(f"{ms(found['p50_ms'])} / {ms(found['p90_ms'])} / {ms(found['p99_ms'])}")
        rows.append(row)
    return table(header, rows)


def size_table(results):
    keys = servers_of(results)
    header = ["Scenario"] + [SHORT[key] for key in keys]
    rows = []
    for scenario in results["scenarios"]:
        row = [scenario["title"]]
        for key in keys:
            found = results.get("checks", {}).get(key, {}).get(scenario["key"], {})
            row.append(f"{found['bytes']:,}" if "bytes" in found else "–")
        rows.append(row)
    return table(header, rows)


def memory_table(results):
    rows = []
    for key in servers_of(results):
        memory = results["summary"][key]["memory"]
        idle = memory.get("idle", {}).get("server") or {}
        peak = memory.get("peak_32", {}).get("server") or {}
        rows.append([SHORT[key], mb(idle.get("pss_mb")), mb(peak.get("pss_mb")), mb(idle.get("rss_mb")),
                     mb(peak.get("rss_mb")), str(peak.get("processes", "–"))])
    return table(["Server", "Idle, PSS", "Peak at 32 connections, PSS", "Idle, RSS summed",
                  "Peak at 32 connections, RSS summed", "Processes"], rows)


def rounds_table(results, connections):
    keys = servers_of(results)
    rows = []
    for scenario in results["scenarios"]:
        row = [scenario["title"]]
        for key in keys:
            found = results["summary"][key]["load"][scenario["key"]][str(connections)]["rps_rounds"]
            row.append(", ".join(rate(value) for value in found))
        rows.append(row)
    return table(["Scenario"] + [SHORT[key] for key in keys], rows)


def environment_table(results):
    environment = results.get("environment", {})
    crates = environment.get("crates", {})
    rows = [
        ("Runner image", environment.get("runner_image")),
        ("OS, kernel", f"{environment.get('os')}, {environment.get('kernel')}"),
        ("CPU", f"{environment.get('cpu_model')}, {environment.get('nproc')} vCPUs "
                f"({environment.get('cores_per_socket')} cores × {environment.get('threads_per_core')} threads)"),
        ("Memory", f"{environment.get('memory_gb')} GB"),
        ("PHP-FPM", environment.get("php_fpm")),
        ("nginx", environment.get("nginx")),
        ("FrankenPHP", environment.get("frankenphp")),
        ("FrankenPHP's PHP", environment.get("frankenphp_php")),
        ("FrankenPHP image", environment.get("frankenphp_image")),
        ("Laravel", environment.get("laravel/framework")),
        ("Livewire", environment.get("livewire/livewire")),
        ("Octane", environment.get("laravel/octane")),
        ("SQLite in PHP", environment.get("php_sqlite")),
        ("Rust", environment.get("rustc")),
        ("laravel-livewire", crates.get("laravel-livewire")),
        ("laravel-rust", crates.get("laravel-rust")),
        ("libsqlite3-sys", crates.get("libsqlite3-sys")),
        ("oha", environment.get("oha")),
        ("Commit", environment.get("commit")),
        ("Run", environment.get("run_url")),
        ("Date", environment.get("date")),
    ]
    return table(["", "Version"], [[label, str(value)] for label, value in rows if value and value != "None"],
                 numeric=False)


def markdown(results):
    settings = results["settings"]
    environment = results.get("environment", {})
    calibration = results.get("calibration")
    parts = [
        f"# Livewire benchmark, {results['profile']} run of {environment.get('date', '')}",
        "",
        f"{settings['rounds']} round(s); in each, every server served every scenario for {settings['duration']} s at "
        f"1 and at 32 connections, after {settings['warmup']} s of warm-up. Numbers are the median of the rounds. "
        + ("Every check passed, and every measured request answered 200." if results.get("valid")
           else "**This run had problems:** " + "; ".join(results.get("problems", []))),
        "",
        "## Requests per second, 32 connections",
        "",
        throughput_table(results, 32),
        "",
        "## Requests per second, 1 connection",
        "",
        throughput_table(results, 1),
        "",
        "## Latency at 1 connection, p50 / p90 / p99 in ms",
        "",
        latency_table(results, 1),
        "",
        "## Latency at 32 connections, p50 / p90 / p99 in ms",
        "",
        latency_table(results, 32),
        "",
        "## Memory, MB",
        "",
        "Idle: after the warm-up, with no requests. Peak: the highest sample (every 0.25 s) during the 32-connection "
        "runs. PSS shares each page between the processes that hold it, so it adds up across PHP-FPM's processes; "
        "RSS summed counts shared pages, such as OPcache, once per process.",
        "",
        memory_table(results),
        "",
        "## Response sizes, bytes",
        "",
        size_table(results),
        "",
    ]
    if calibration:
        rows = [[str(children), rate(found["geometric_mean_rps"])] + [rate(found["rps"][scenario["key"]])
                                                                     for scenario in results["scenarios"]]
                for children, found in sorted(calibration["candidates"].items(), key=lambda item: int(item[0]))]
        parts += [
            "## PHP-FPM calibration",
            "",
            f"Requests per second at 32 connections, {calibration['seconds']} s per scenario. pm.max_children = "
            f"{calibration['chosen']} served the rounds.",
            "",
            table(["pm.max_children", "Geometric mean"] + [scenario["key"] for scenario in results["scenarios"]],
                  rows),
            "",
        ]
    if settings["rounds"] > 1:
        parts += ["## Requests per second of each round, 32 connections", "", rounds_table(results, 32), ""]
    parts += ["## Environment", "", environment_table(results), ""]
    return "\n".join(parts)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with open(sys.argv[1]) as file:
        print(markdown(json.load(file)))
