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


JIT_NAMES = {"off": "JIT off", "tracing": "tracing JIT"}


def calibration_row(label, found, results):
    if "failed" in found and "rps" not in found:
        return [label, "failed: " + found["failed"][:120]] + ["–"] * len(results["scenarios"])
    return [label, rate(found["geometric_mean_rps"])] + [rate(found["rps"][scenario["key"]])
                                                          for scenario in results["scenarios"]]


def calibration_section(results, calibration):
    chosen = calibration.get("chosen", {})
    header = ["Setup", "Geometric mean"] + [scenario["key"] for scenario in results["scenarios"]]
    parts = [
        "## Calibration of the PHP servers",
        "",
        f"Requests per second at 32 connections, {calibration['seconds']} s per scenario after "
        f"{calibration.get('warmup_seconds', '?')} s of warm-up. Each PHP server serves the rounds with the setup "
        "that had the highest geometric mean.",
        "",
    ]
    rows = []
    for children, found in sorted(calibration.get("fpm_children", {}).items(), key=lambda item: int(item[0])):
        rows.append(calibration_row(f"1. PHP-FPM, pm.max_children = {children} (JIT off)", found, results))
    for step, key, title in ((2, "fpm_jit", "PHP-FPM"), (3, "octane_jit", "FrankenPHP")):
        for jit, found in calibration.get(key, {}).items():
            rows.append(calibration_row(f"{step}. {title}, {JIT_NAMES.get(jit, jit)}", found, results))
    parts += [
        f"First PHP-FPM's pm.max_children, with the JIT off (1); then, with the pm.max_children chosen "
        f"({chosen.get('fpm_children', '–')}), PHP-FPM with the JIT off and with the tracing JIT, back to back (2); "
        "then FrankenPHP with the JIT off and with the tracing JIT (3).",
        "",
        table(header, rows),
        "",
    ]
    chosen_text = []
    if "fpm_children" in chosen:
        chosen_text.append(f"PHP-FPM: pm.max_children = {chosen['fpm_children']}, "
                           f"{JIT_NAMES.get(chosen.get('fpm_jit'), chosen.get('fpm_jit'))}")
    if "octane_jit" in chosen:
        chosen_text.append(f"FrankenPHP: {JIT_NAMES.get(chosen['octane_jit'], chosen['octane_jit'])}")
    if chosen_text:
        parts += ["Chosen: " + "; ".join(chosen_text) + ".", ""]
    return parts


PHP_SETTINGS = ["opcache.enable", "opcache.validate_timestamps", "opcache.jit", "opcache.jit_buffer_size",
                "opcache.memory_consumption", "opcache.interned_strings_buffer", "opcache.max_accelerated_files",
                "memory_limit", "realpath_cache_size", "zend.assertions", "pcre.jit"]


def php_settings_section(results):
    found = {}
    for round_ in results.get("rounds", []):
        for key, record in round_["servers"].items():
            if record.get("php") and key not in found:
                found[key] = record["php"]
    if not found:
        return []
    keys = [key for key in ("fpm", "octane") if key in found]
    rows = [["PHP", *[f"{found[key]['version']} ({found[key]['sapi']}{', ZTS' if found[key].get('zts') else ''})"
                      for key in keys]],
            ["OPcache in use", *["yes" if found[key].get("opcache_enabled") else "no" for key in keys]],
            ["JIT in use", *["yes" if (found[key].get("jit") or {}).get("on") else "no" for key in keys]]]
    for setting in PHP_SETTINGS:
        rows.append([setting, *[str(found[key]["ini"].get(setting)) for key in keys]])
    return ["## PHP settings, as each server reported them while it served the rounds", "",
            table(["Setting", *[SHORT[key] for key in keys]], rows, numeric=False), ""]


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
        parts += calibration_section(results, calibration)
    parts += php_settings_section(results)
    if settings["rounds"] > 1:
        parts += ["## Requests per second of each round, 32 connections", "", rounds_table(results, 32), ""]
    parts += ["## Environment", "", environment_table(results), ""]
    return "\n".join(parts)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with open(sys.argv[1]) as file:
        print(markdown(json.load(file)))
