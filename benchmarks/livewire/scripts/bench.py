#!/usr/bin/env python3
"""The Livewire benchmark: PHP Livewire on nginx + PHP-FPM and on Laravel Octane with FrankenPHP, against
laravel-livewire on Laravel Rust's own server, all on one machine, one server at a time.

    bench.py --profile full --php-app DIR --frankenphp-image IMAGE --rust-app DIR --rust-bin FILE --out DIR

First PHP-FPM's pm.max_children is calibrated: each candidate serves every scenario at 32 connections, and the
fastest (by the geometric mean of requests per second) serves the rounds. Then, round after round, each server in
turn (the order rotates from round to round):

1. starts with no sessions stored, and one browser session opens the four pages;
2. answers each scenario's request, which must be right (scenarios.check), or the run fails;
3. warms up on each scenario for the profile's warm-up time at 32 connections;
4. rests, while its idle memory is measured;
5. serves each scenario for the profile's duration at 1 and then at 32 connections, with oha, while its memory
   is sampled;
6. answers each scenario's request right once more, and stops.

The results are the median of the rounds. bench.py writes results.json, results.md (report.py), log.txt and the
answers the checks saw (answers/) into --out.
"""

import argparse
import base64
import datetime
import json
import math
import os
import platform
import re
import shutil
import signal
import statistics
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

import make_db
import report
import scenarios

HERE = Path(__file__).resolve().parent
BENCH = HERE.parent

PROFILES = {
    "full": {"rounds": 3, "warmup": 10, "duration": 30, "calibration": 10},
    "preliminary": {"rounds": 1, "warmup": 5, "duration": 15, "calibration": 5},
    "smoke": {"rounds": 1, "warmup": 2, "duration": 3, "calibration": 2},
}
CONCURRENCY = [1, 32]
PORTS = {"fpm": 8896, "octane": 8897, "rust": 8898}
SERVER_ORDER = ["fpm", "octane", "rust"]
OCTANE_CONTAINER = "livewire-bench-octane"
OCTANE_MAX_REQUESTS = 1_000_000
MEMORY_INTERVAL = 0.25

LOG = None


def log(message):
    line = f"[{datetime.datetime.now(datetime.timezone.utc).strftime('%H:%M:%S')}] {message}"
    print(line, flush=True)
    if LOG:
        LOG.write(line + "\n")
        LOG.flush()


def output(command, cwd=None, stderr=False):
    """A command's output, stripped, or None when it fails."""
    try:
        done = subprocess.run(command, cwd=cwd, capture_output=True, text=True, timeout=120)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if done.returncode != 0:
        return None
    return (done.stderr if stderr else done.stdout).strip()


def as_root(command):
    return command if os.geteuid() == 0 else ["sudo", "-n", *command]


def clear_directory(path):
    """Deletes the files of a sessions directory, but its .gitignore. Some may be root's, from the container."""
    if not path.is_dir():
        return
    leftovers = False
    for entry in path.iterdir():
        if entry.name == ".gitignore":
            continue
        try:
            entry.unlink()
        except PermissionError:
            leftovers = True
    if leftovers:
        subprocess.run(as_root(["find", str(path), "-type", "f", "!", "-name", ".gitignore", "-delete"]), check=True)


def get_status(url):
    try:
        with urllib.request.urlopen(urllib.request.Request(url, headers={"Accept": "text/html"}), timeout=5) as answer:
            return answer.status
    except urllib.error.HTTPError as error:
        return error.code
    except (urllib.error.URLError, OSError):
        return None


class ServerFailed(Exception):
    pass


class Server:
    key = ""
    title = ""

    def __init__(self, args, work):
        self.args = args
        self.port = PORTS[self.key]
        self.base = f"http://127.0.0.1:{self.port}"
        self.run_dir = work / self.key
        self.run_dir.mkdir(parents=True, exist_ok=True)
        self.output_path = self.run_dir / "output.log"

    def wait_ready(self, alive):
        deadline = time.time() + 120
        while time.time() < deadline:
            if not alive():
                raise ServerFailed(f"{self.title} stopped while starting:\n{self.tail()}")
            if get_status(self.base + "/up") == 200:
                return
            time.sleep(0.25)
        raise ServerFailed(f"{self.title} didn't answer /up within 120 s:\n{self.tail()}")

    def tail(self, lines=40):
        text = ""
        for path in [self.output_path, *self.extra_logs()]:
            if path.exists():
                content = path.read_text(errors="replace").splitlines()[-lines:]
                text += f"--- {path.name}\n" + "\n".join(content) + "\n"
        return text

    def extra_logs(self):
        return []


class Fpm(Server):
    key = "fpm"
    title = "PHP-FPM + nginx"

    def __init__(self, args, work, children):
        super().__init__(args, work)
        self.app = Path(args.php_app)
        self.children = children
        self.fpm = self.nginx = None

    def settings(self):
        return {"pm": "static", "pm.max_children": self.children, "nginx worker_processes": "auto"}

    def fill(self, template, **values):
        text = (BENCH / "php" / "conf" / template).read_text()
        for key, value in values.items():
            text = text.replace(f"@{key}@", str(value))
        if re.search(r"@[A-Z]+@", text):
            raise RuntimeError(f"{template}: a placeholder is left")
        return text

    def start(self):
        clear_directory(self.app / "storage" / "framework" / "sessions")
        for name in ("php-fpm.sock", "php-fpm.pid", "nginx.pid"):
            (self.run_dir / name).unlink(missing_ok=True)
        (self.run_dir / "php-fpm.conf").write_text(self.fill("php-fpm.conf", RUN=self.run_dir, CHILDREN=self.children))
        (self.run_dir / "nginx.conf").write_text(self.fill(
            "nginx.conf", RUN=self.run_dir, PORT=self.port, APP=self.app, NGINX=self.args.nginx_conf_dir))
        out = open(self.output_path, "a")
        environment = {**os.environ, "PHP_INI_SCAN_DIR": ":" + str(BENCH / "php" / "conf" / "php.d")}
        self.fpm = subprocess.Popen([self.args.php_fpm, "-F", "-y", str(self.run_dir / "php-fpm.conf")],
                                    stdout=out, stderr=subprocess.STDOUT, env=environment)
        deadline = time.time() + 30
        while not (self.run_dir / "php-fpm.sock").exists():
            if self.fpm.poll() is not None or time.time() > deadline:
                raise ServerFailed(f"PHP-FPM didn't start:\n{self.tail()}")
            time.sleep(0.1)
        self.nginx = subprocess.Popen(
            [self.args.nginx, "-p", str(self.run_dir), "-c", str(self.run_dir / "nginx.conf"),
             "-e", str(self.run_dir / "nginx-error.log"), "-g", "daemon off;"],
            stdout=out, stderr=subprocess.STDOUT)
        self.wait_ready(lambda: self.fpm.poll() is None and self.nginx.poll() is None)

    def stop(self):
        for process, sig in ((self.nginx, signal.SIGQUIT), (self.fpm, signal.SIGQUIT)):
            if process and process.poll() is None:
                process.send_signal(sig)
                try:
                    process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
        self.fpm = self.nginx = None

    def memory_groups(self):
        return {"server": {"trees": [self.nginx.pid, self.fpm.pid]}}

    def extra_logs(self):
        return [self.run_dir / "php-fpm.log", self.run_dir / "nginx-error.log"]


class Octane(Server):
    key = "octane"
    title = "Octane + FrankenPHP"

    def __init__(self, args, work):
        super().__init__(args, work)
        self.app = Path(args.php_app)
        self.workers = os.cpu_count()
        self.running = False

    def settings(self):
        return {"workers": self.workers, "max-requests": OCTANE_MAX_REQUESTS, "log-level": "error",
                "container": "docker run --network host --security-opt seccomp=unconfined"}

    def start(self):
        clear_directory(self.app / "storage" / "framework" / "sessions")
        subprocess.run(["docker", "rm", "-f", OCTANE_CONTAINER], capture_output=True)
        command = [
            "docker", "run", "-d", "--name", OCTANE_CONTAINER, "--network", "host",
            "--security-opt", "seccomp=unconfined", "-v", f"{self.app}:{self.app}", "-w", str(self.app),
            self.args.frankenphp_image, "php", "artisan", "octane:frankenphp", "--host=127.0.0.1",
            f"--port={self.port}", f"--workers={self.workers}", f"--max-requests={OCTANE_MAX_REQUESTS}",
            "--log-level=error",
        ]
        started = subprocess.run(command, capture_output=True, text=True)
        if started.returncode != 0:
            raise ServerFailed(f"docker run failed: {started.stderr}")
        self.running = True
        self.wait_ready(self.alive)

    def alive(self):
        state = output(["docker", "inspect", "-f", "{{.State.Running}}", OCTANE_CONTAINER])
        return state == "true"

    def tail(self, lines=40):
        logs = subprocess.run(["docker", "logs", "--tail", str(lines), OCTANE_CONTAINER], capture_output=True,
                              text=True)
        return f"--- docker logs\n{logs.stdout}{logs.stderr}"

    def stop(self):
        if self.running:
            self.output_path.write_text(self.tail(200))
            subprocess.run(["docker", "stop", "-t", "30", OCTANE_CONTAINER], capture_output=True)
            subprocess.run(["docker", "rm", "-f", OCTANE_CONTAINER], capture_output=True)
            self.running = False

    def memory_groups(self):
        # The container's first process is Octane's `php artisan octane:frankenphp`, which starts and watches the
        # frankenphp process: FrankenPHP is that one process, the supervisor is reported apart.
        supervisor = int(output(["docker", "inspect", "-f", "{{.State.Pid}}", OCTANE_CONTAINER]))
        franken = []
        for entry in os.listdir("/proc"):
            if not entry.isdigit():
                continue
            try:
                stat = Path(f"/proc/{entry}/stat").read_text()
            except OSError:
                continue
            name = stat[stat.find("(") + 1:stat.rfind(")")]
            parent = int(stat[stat.rfind(")") + 2:].split()[1])
            if parent == supervisor and name.startswith("frankenphp"):
                franken.append(int(entry))
        if len(franken) != 1:
            raise ServerFailed(f"expected one frankenphp process under {supervisor}, found {franken}")
        return {"server": {"trees": franken}, "supervisor": {"only": [supervisor]}}


class Rust(Server):
    key = "rust"
    title = "laravel-livewire (Rust)"

    def __init__(self, args, work):
        super().__init__(args, work)
        self.app = Path(args.rust_app)
        self.process = None

    def settings(self):
        return {"tokio worker threads": "one per CPU (the runtime's default)"}

    def write_env(self):
        key = "base64:" + base64.b64encode(os.urandom(32)).decode()
        (self.app / ".env").write_text("\n".join([
            "APP_NAME=Laravel",
            "APP_ENV=production",
            f"APP_KEY={key}",
            "APP_DEBUG=false",
            f"APP_URL={self.base}",
            "LOG_CHANNEL=stderr",
            "LOG_LEVEL=error",
            "DB_CONNECTION=sqlite",
            "DATABASE_URL=sqlite://database/database.sqlite",
            "SESSION_DRIVER=file",
            "SESSION_LIFETIME=120",
            "QUEUE_CONNECTION=sync",
            "",
        ]))

    def start(self):
        clear_directory(self.app / "storage" / "framework" / "sessions")
        out = open(self.output_path, "a")
        self.process = subprocess.Popen(
            [self.args.rust_bin, "serve", "--host", "127.0.0.1", "--port", str(self.port)],
            cwd=self.app, stdout=out, stderr=subprocess.STDOUT)
        self.wait_ready(lambda: self.process.poll() is None)

    def stop(self):
        if self.process and self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            try:
                self.process.wait(timeout=30)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        self.process = None

    def memory_groups(self):
        return {"server": {"trees": [self.process.pid]}}


class Sampler:
    """memory.py in the background, as root, writing one line per sample."""

    def __init__(self, path, groups):
        self.path = path
        command = as_root([sys.executable, str(HERE / "memory.py"), str(path), str(MEMORY_INTERVAL),
                           json.dumps(groups)])
        self.process = subprocess.Popen(command)

    def stop(self):
        self.process.terminate()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()

    def samples(self, start, end):
        found = []
        if self.path.exists():
            for line in self.path.read_text().splitlines():
                try:
                    sample = json.loads(line)
                except ValueError:
                    continue
                if start <= sample["t"] <= end:
                    found.append(sample["groups"])
        return found


def window(samples, group, how):
    values = {"rss": [], "pss": [], "processes": []}
    for sample in samples:
        if group in sample:
            for key in values:
                values[key].append(sample[group][key])
    if not values["pss"]:
        return None
    pick = statistics.median if how == "median" else max
    return {"rss_mb": round(pick(values["rss"]) / 1024, 1), "pss_mb": round(pick(values["pss"]) / 1024, 1),
            "processes": max(values["processes"]), "samples": len(values["pss"])}


def oha(args, request, body_path, base, connections, seconds):
    command = [args.oha, "--no-tui", "--output-format", "json", "-z", f"{seconds}s", "-w", "-c", str(connections),
               "--disable-compression", *request.oha_args(body_path), base + request.path]
    done = subprocess.run(command, capture_output=True, text=True, timeout=seconds + 120)
    if done.returncode != 0:
        raise RuntimeError(f"oha failed ({done.returncode}): {done.stderr[-2000:]}")
    data = json.loads(done.stdout)
    statuses = {str(key): value for key, value in data.get("statusCodeDistribution", {}).items()}
    errors = data.get("errorDistribution", {})
    latency = data.get("latencyPercentiles", {})
    summary = data["summary"]

    def ms(key):
        value = latency.get(key)
        return None if value is None or (isinstance(value, float) and math.isnan(value)) else round(value * 1000, 3)

    return {
        "connections": connections,
        "seconds": round(summary["total"], 3),
        "requests": sum(statuses.values()) + sum(errors.values()),
        "rps": round(summary["requestsPerSec"], 1),
        "p50_ms": ms("p50"),
        "p90_ms": ms("p90"),
        "p99_ms": ms("p99"),
        "average_ms": round(summary["average"] * 1000, 3) if summary.get("average") is not None else None,
        "non_200": sum(value for key, value in statuses.items() if key != "200") + sum(errors.values()),
        "statuses": statuses,
        "errors": errors,
        "bytes_per_request": summary.get("sizePerRequest"),
    }


class Run:
    def __init__(self, args):
        self.args = args
        self.profile = PROFILES[args.profile]
        self.out = Path(args.out)
        self.work = Path(args.work)
        self.problems = []
        self.results = {
            "profile": args.profile,
            "settings": {**self.profile, "concurrency": CONCURRENCY, "tool": "oha",
                         "memory_interval_seconds": MEMORY_INTERVAL},
            "scenarios": [{"key": key, "title": title} for key, title in scenarios.SCENARIOS],
            "servers": {},
            "calibration": None,
            "checks": {},
            "rounds": [],
        }

    def make(self, key, children=None):
        if key == "fpm":
            return Fpm(self.args, self.work, children)
        if key == "octane":
            return Octane(self.args, self.work)
        return Rust(self.args, self.work)

    def database_of(self, server):
        if server.key == "rust":
            return Path(self.args.rust_app) / "database" / "database.sqlite"
        return Path(self.args.php_app) / "database" / "bench.sqlite"

    def prepare(self, server):
        session = scenarios.capture(server.base)
        requests = scenarios.build(session)
        bodies = {}
        for request in requests:
            if request.body is not None:
                path = server.run_dir / f"{request.name}.json"
                path.write_text(request.body)
                bodies[request.name] = str(path)
        return requests, bodies

    def check_all(self, server, requests, keep_answers=False):
        facts = {}
        for request in requests:
            try:
                facts[request.name], answer = scenarios.check(server.base, request, self.database_of(server))
            except scenarios.CheckFailed as failure:
                raise ServerFailed(f"{server.title}: check failed: {failure}") from None
            if keep_answers:
                folder = self.out / "answers" / server.key
                folder.mkdir(parents=True, exist_ok=True)
                headers = "".join(f"{key}: {value}\n" for key, value in answer.headers.items())
                (folder / f"{request.name}.txt").write_bytes(
                    f"{request.method} {request.path} -> {answer.status}\n{headers}\n".encode() + answer.body)
        return facts

    def load(self, server, request, bodies, connections, seconds):
        result = oha(self.args, request, bodies.get(request.name), server.base, connections, seconds)
        if result["non_200"]:
            self.problems.append(f"{server.title}, {request.name}, {connections} connections: {result['non_200']} "
                                 f"answers that weren't 200: {result['statuses']} {result['errors']}")
            log(f"  !! {self.problems[-1]}")
        return result

    def calibrate(self):
        cpus = os.cpu_count()
        candidates = sorted({cpus, 2 * cpus, 4 * cpus, 8 * cpus})
        seconds = self.profile["calibration"]
        table = {}
        log(f"Calibrating PHP-FPM's pm.max_children over {candidates}, {seconds} s per scenario at 32 connections")
        for children in candidates:
            server = self.make("fpm", children)
            try:
                server.start()
                requests, bodies = self.prepare(server)
                self.check_all(server, requests)
                rates = {}
                for request in requests:
                    self.load(server, request, bodies, 32, max(1, seconds // 2))
                    rates[request.name] = self.load(server, request, bodies, 32, seconds)["rps"]
                score = math.exp(statistics.mean(math.log(max(rate, 0.001)) for rate in rates.values()))
                table[children] = {"rps": rates, "geometric_mean_rps": round(score, 1)}
                log(f"  max_children={children}: geometric mean {score:.1f} rps {rates}")
            finally:
                server.stop()
        chosen = max(table, key=lambda children: table[children]["geometric_mean_rps"])
        log(f"  chose pm.max_children={chosen}")
        self.results["calibration"] = {"seconds": seconds, "connections": 32, "candidates": table, "chosen": chosen}
        return chosen

    def serve_round(self, number, key, children):
        server = self.make(key, children)
        self.results["servers"].setdefault(key, {"title": server.title, "port": server.port,
                                                 "settings": server.settings()})
        record = {"started": time.time()}
        sampler = None
        log(f"Round {number}: {server.title}")
        try:
            server.start()
            requests, bodies = self.prepare(server)
            record["checks"] = self.check_all(server, requests)
            log("  checks passed: " + ", ".join(f"{name} {facts['bytes']} B" for name, facts in record["checks"].items()))

            sampler = Sampler(server.run_dir / f"memory-round{number}.jsonl", server.memory_groups())
            for request in requests:
                self.load(server, request, bodies, 32, self.profile["warmup"])
            time.sleep(3)
            idle_start = time.time()
            time.sleep(3)
            idle_end = time.time()

            record["load"] = {}
            peaks = {}
            for request in requests:
                record["load"][request.name] = {}
                for connections in CONCURRENCY:
                    started = time.time()
                    result = self.load(server, request, bodies, connections, self.profile["duration"])
                    ended = time.time()
                    if connections == 32:
                        peaks[request.name] = {group: window(sampler.samples(started, ended), group, "max")
                                               for group in server.memory_groups_names}
                    record["load"][request.name][str(connections)] = result
                    log(f"  {request.name:<18} c={connections:<2} {result['rps']:>9.1f} rps  p50 {result['p50_ms']} ms"
                        f"  p90 {result['p90_ms']} ms  p99 {result['p99_ms']} ms  non-200 {result['non_200']}")

            groups = server.memory_groups_names
            idle = {group: window(sampler.samples(idle_start, idle_end), group, "median") for group in groups}
            peak = {}
            for group in groups:
                candidates = [peaks[name][group] for name in peaks if peaks[name].get(group)]
                peak[group] = max(candidates, key=lambda found: found["pss_mb"]) if candidates else None
            record["memory"] = {"idle": idle, "peak_32": peak, "peak_32_by_scenario": peaks}
            log(f"  memory: idle {idle.get('server')}, peak {peak.get('server')}")

            self.check_all(server, requests)
            log("  checks after the load passed")
        finally:
            if sampler:
                sampler.stop()
            server.stop()
        record["ended"] = time.time()
        return record

    def preflight(self):
        """Starts each server once and checks its answers before anything is measured, keeping the answers."""
        for key in self.args.servers:
            server = self.make(key, os.cpu_count())
            log(f"Preflight: {server.title}")
            try:
                server.start()
                requests, _ = self.prepare(server)
                facts = self.check_all(server, requests, keep_answers=True)
                self.results["checks"][key] = facts
                log("  checks passed: " + ", ".join(f"{name} {found['bytes']} B" for name, found in facts.items()))
            finally:
                server.stop()

    def databases(self):
        """Writes each application's copy of the database with the same script, and records the rows' digest."""
        digests = {}
        if "rust" in self.args.servers:
            path = Path(self.args.rust_app) / "database" / "database.sqlite"
            digests["rust"] = make_db.build(str(path))
        if "fpm" in self.args.servers or "octane" in self.args.servers:
            path = Path(self.args.php_app) / "database" / "bench.sqlite"
            digests["php"] = make_db.build(str(path))
        if len({found for found in digests.values()}) != 1:
            raise RuntimeError(f"the databases differ: {digests}")
        count, digest = next(iter(digests.values()))
        self.results["database"] = {"contacts": count, "rows_sha256": digest}
        log(f"Databases written: {count} contacts, rows sha256 {digest}")

    def go(self):
        self.databases()
        if "rust" in self.args.servers:
            Rust(self.args, self.work).write_env()
        self.preflight()
        if "fpm" in self.args.servers:
            children = self.args.fpm_children or self.calibrate()
        else:
            children = None
        for index in range(self.profile["rounds"]):
            order = SERVER_ORDER[index % 3:] + SERVER_ORDER[:index % 3]
            order = [key for key in order if key in self.args.servers]
            round_record = {"round": index + 1, "order": order, "servers": {}}
            self.results["rounds"].append(round_record)
            for key in order:
                round_record["servers"][key] = self.serve_round(index + 1, key, children)
        self.results["summary"] = summarize(self.results)


# Each server class names the memory groups it reports.
Fpm.memory_groups_names = ["server"]
Octane.memory_groups_names = ["server", "supervisor"]
Rust.memory_groups_names = ["server"]


def median(values):
    values = [value for value in values if value is not None]
    return round(statistics.median(values), 3) if values else None


def summarize(results):
    """The median of the rounds, metric by metric."""
    summary = {}
    for key in results["servers"]:
        rounds = [found["servers"][key] for found in results["rounds"] if key in found["servers"]]
        load = {}
        for name, _ in scenarios.SCENARIOS:
            load[name] = {}
            for connections in CONCURRENCY:
                runs = [found["load"][name][str(connections)] for found in rounds]
                load[name][str(connections)] = {
                    metric: median([run[metric] for run in runs])
                    for metric in ("rps", "p50_ms", "p90_ms", "p99_ms", "average_ms", "bytes_per_request")
                }
                load[name][str(connections)]["rps_rounds"] = [run["rps"] for run in runs]
                load[name][str(connections)]["non_200"] = sum(run["non_200"] for run in runs)
        memory = {}
        for moment in ("idle", "peak_32"):
            memory[moment] = {}
            for group in ("server", "supervisor"):
                found = [round_["memory"][moment].get(group) for round_ in rounds]
                found = [value for value in found if value]
                if found:
                    memory[moment][group] = {"rss_mb": median([value["rss_mb"] for value in found]),
                                             "pss_mb": median([value["pss_mb"] for value in found]),
                                             "processes": max(value["processes"] for value in found)}
        summary[key] = {"load": load, "memory": memory}
    return summary


def lock_versions(lock_path, names):
    found = {}
    text = Path(lock_path).read_text()
    for block in text.split("[[package]]"):
        name = re.search(r'^name = "([^"]+)"', block, re.M)
        version = re.search(r'^version = "([^"]+)"', block, re.M)
        if name and version and (name.group(1) in names or name.group(1).startswith("laravel-rust")):
            found[name.group(1)] = version.group(1)
    return found


def environment(args):
    def first_line(text):
        return text.splitlines()[0] if text else None

    cpuinfo = Path("/proc/cpuinfo").read_text()
    model = re.search(r"^model name\s*:\s*(.+)$", cpuinfo, re.M)
    meminfo = Path("/proc/meminfo").read_text()
    total = re.search(r"^MemTotal:\s*(\d+) kB", meminfo, re.M)
    lscpu = output(["lscpu"]) or ""

    def lscpu_value(label):
        match = re.search(rf"^{re.escape(label)}:\s*(.+)$", lscpu, re.M)
        return match.group(1).strip() if match else None

    release = Path("/etc/os-release").read_text() if Path("/etc/os-release").exists() else ""
    pretty = re.search(r'^PRETTY_NAME="?([^"\n]+)"?', release, re.M)
    server = os.environ.get("GITHUB_SERVER_URL")
    repository = os.environ.get("GITHUB_REPOSITORY")
    run_id = os.environ.get("GITHUB_RUN_ID")
    found = {
        "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
        "runner_image": " ".join(filter(None, [os.environ.get("ImageOS"), os.environ.get("ImageVersion")])) or None,
        "os": pretty.group(1) if pretty else None,
        "kernel": platform.release(),
        "nproc": os.cpu_count(),
        "cpu_model": model.group(1).strip() if model else None,
        "threads_per_core": lscpu_value("Thread(s) per core"),
        "cores_per_socket": lscpu_value("Core(s) per socket"),
        "memory_gb": round(int(total.group(1)) / 1024 / 1024, 1) if total else None,
        "commit": os.environ.get("GITHUB_SHA"),
        "run_url": f"{server}/{repository}/actions/runs/{run_id}" if server and repository and run_id else None,
        "python": platform.python_version(),
    }
    if "rust" in args.servers:
        found["rustc"] = output(["rustc", "-V"])
        found["crates"] = lock_versions(Path(args.rust_app) / "Cargo.lock", {
            "laravel-livewire", "laravel-livewire-macros", "tokio", "hyper", "minijinja", "sqlx", "libsqlite3-sys",
            "mimalloc"})
    if "fpm" in args.servers or "octane" in args.servers:
        app = args.php_app
        found["php_cli"] = output(["php", "-r", "echo PHP_VERSION;"])
        found["laravel"] = output(["php", "artisan", "--version"], cwd=app)
        packages = output(["composer", "show", "--format=json"], cwd=app)
        if packages:
            installed = json.loads(packages).get("installed", [])
            found["composer_packages"] = {package["name"]: package["version"] for package in installed}
            for name in ("laravel/framework", "livewire/livewire", "laravel/octane"):
                found[name] = found["composer_packages"].get(name)
        sqlite = "echo (new PDO('sqlite::memory:'))->query('select sqlite_version()')->fetchColumn();"
        found["php_sqlite"] = output(["php", "-r", sqlite])
    if "fpm" in args.servers:
        found["php_fpm"] = first_line(output([args.php_fpm, "-v"]))
        environment_ = {**os.environ, "PHP_INI_SCAN_DIR": ":" + str(BENCH / "php" / "conf" / "php.d")}
        info = subprocess.run([args.php_fpm, "-i"], capture_output=True, text=True, env=environment_).stdout
        found["php_fpm_opcache"] = {key: value for key, value in re.findall(
            r"^(opcache\.(?:enable|validate_timestamps|jit|jit_buffer_size|memory_consumption)) => (\S+)", info, re.M)}
        found["nginx"] = output([args.nginx, "-v"], stderr=True)
    if "octane" in args.servers:
        image = args.frankenphp_image
        found["frankenphp"] = first_line(output(["docker", "run", "--rm", image, "frankenphp", "--version"]))
        found["frankenphp_php"] = first_line(output(["docker", "run", "--rm", image, "php", "-v"]))
        info = output(["docker", "run", "--rm", image, "php", "-i"]) or ""
        found["frankenphp_opcache"] = {key: value for key, value in re.findall(
            r"^(opcache\.(?:enable|validate_timestamps|jit|jit_buffer_size|memory_consumption)) => (\S+)", info, re.M)}
        found["frankenphp_image"] = output(["docker", "image", "inspect", "-f", "{{index .RepoDigests 0}}",
                                            image]) or image
        found["docker"] = output(["docker", "version", "--format", "{{.Server.Version}}"])
    found["oha"] = output([args.oha, "--version"])
    return found


def main():
    global LOG
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--profile", choices=sorted(PROFILES), default="full")
    parser.add_argument("--servers", default="fpm,octane,rust")
    parser.add_argument("--php-app")
    parser.add_argument("--php-fpm", default="php-fpm8.3")
    parser.add_argument("--nginx", default="nginx")
    parser.add_argument("--nginx-conf-dir", default="/etc/nginx")
    parser.add_argument("--frankenphp-image", default="livewire-bench-frankenphp")
    parser.add_argument("--fpm-children", type=int, help="skip the calibration and use this pm.max_children")
    parser.add_argument("--rust-app", default=str(BENCH / "rust"))
    parser.add_argument("--rust-bin")
    parser.add_argument("--oha", default="oha")
    parser.add_argument("--work", required=True, help="a directory for the servers' run files")
    parser.add_argument("--out", required=True, help="where results.json, results.md and log.txt go")
    args = parser.parse_args()
    args.servers = [key for key in args.servers.split(",") if key]
    # Servers start in other directories: every path they get is absolute.
    for name in ("php_app", "rust_app", "rust_bin", "work", "out"):
        if getattr(args, name):
            setattr(args, name, str(Path(getattr(args, name)).resolve()))
    if os.sep in args.oha:
        args.oha = str(Path(args.oha).resolve())

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    Path(args.work).mkdir(parents=True, exist_ok=True)
    LOG = open(out / "log.txt", "a")

    run = Run(args)
    status = 0
    try:
        log(f"Profile {args.profile}: {run.profile}, servers {args.servers}")
        run.results["environment"] = environment(args)
        log("Environment: " + json.dumps({key: value for key, value in run.results["environment"].items()
                                          if key != "composer_packages"}))
        run.go()
    except Exception as error:  # noqa: BLE001 - every failure ends the run, with what it knows written down
        run.problems.append(f"{type(error).__name__}: {error}")
        log(f"FAILED: {type(error).__name__}: {error}")
        status = 1
    finally:
        subprocess.run(["docker", "rm", "-f", OCTANE_CONTAINER], capture_output=True)
    run.results["problems"] = run.problems
    run.results["valid"] = not run.problems
    (out / "results.json").write_text(json.dumps(run.results, indent=2) + "\n")
    if run.results.get("summary"):
        (out / "results.md").write_text(report.markdown(run.results))
    for problem in run.problems:
        # A GitHub Actions annotation, readable from the public API without a token.
        text = problem[:3000].replace("%", "%25").replace("\r", "").replace("\n", "%0A")
        print(f"::error title=Livewire benchmark::{text}", flush=True)
    if run.problems:
        status = 1
    log("Done" if status == 0 else "Done, with problems")
    return status


if __name__ == "__main__":
    sys.exit(main())
