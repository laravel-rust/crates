#!/usr/bin/env python3
"""Samples the memory of groups of processes until it is stopped.

    memory.py OUT INTERVAL GROUPS_JSON

GROUPS_JSON names each group's processes: {"server": {"trees": [pid, ...]}, "supervisor": {"only": [pid]}}. A
tree is a process and all its descendants, found again at every sample, so workers that start later count. Each
sample is one JSON line in OUT: {"t": unix time, "groups": {"server": {"rss": kB, "pss": kB, "processes": n}}}.

RSS counts every page a process has in memory, so the RSS of several processes double-counts the pages they
share, such as PHP-FPM's OPcache and the code of the PHP binary. PSS divides each shared page between the
processes that share it, so the PSS of a group adds up to the memory the group really holds. Both come from
/proc/PID/smaps_rollup, which only root may read for another user's process: run it as root.
"""

import json
import os
import signal
import sys
import time

running = True


def stop(*_):
    global running
    running = False


def parents():
    """pid -> parent pid, for every process."""
    found = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/stat") as file:
                stat = file.read()
        except OSError:
            continue
        # The command name is in parentheses and may hold spaces: the fields after it are space-separated.
        fields = stat[stat.rfind(")") + 2:].split()
        found[int(entry)] = int(fields[1])
    return found


def members(group, tree_of):
    pids = set(group.get("only", []))
    for root in group.get("trees", []):
        pending = [root]
        while pending:
            pid = pending.pop()
            if pid in pids:
                continue
            pids.add(pid)
            pending.extend(tree_of.get(pid, []))
    return pids


def usage(pid):
    rss = pss = None
    try:
        with open(f"/proc/{pid}/smaps_rollup") as file:
            for line in file:
                if line.startswith("Rss:"):
                    rss = int(line.split()[1])
                elif line.startswith("Pss:"):
                    pss = int(line.split()[1])
    except OSError:
        return None
    if rss is None or pss is None:
        return None
    return rss, pss


def sample(groups):
    tree_of = {}
    for pid, parent in parents().items():
        tree_of.setdefault(parent, []).append(pid)
    result = {}
    for name, group in groups.items():
        rss = pss = count = 0
        for pid in members(group, tree_of):
            found = usage(pid)
            if found:
                rss += found[0]
                pss += found[1]
                count += 1
        result[name] = {"rss": rss, "pss": pss, "processes": count}
    return result


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    out, interval, groups = sys.argv[1], float(sys.argv[2]), json.loads(sys.argv[3])
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    with open(out, "a", buffering=1) as file:
        while running:
            started = time.time()
            file.write(json.dumps({"t": round(started, 3), "groups": sample(groups)}) + "\n")
            time.sleep(max(0.0, interval - (time.time() - started)))


if __name__ == "__main__":
    main()
