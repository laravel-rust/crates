# Livewire benchmark: PHP Livewire and laravel-livewire

This benchmark serves the same Livewire components from [PHP Livewire](https://livewire.laravel.com) 3.8.13 on Laravel 12 and from [laravel-livewire](../../crates/livewire) on Laravel Rust 0.2, on one machine, and measures how many requests each answers per second, how long the answers take, and how much memory the servers hold. PHP runs on nginx with PHP-FPM, its most common production setup, and on Laravel Octane with FrankenPHP, its fastest mainstream one. A GitHub Actions workflow builds all three servers and measures them on one runner, so anyone can run it again.

## Results

Measured on 8 December 2026 in [run 48092395954](https://github.com/laravel-rust/crates/actions/runs/48092395954), on a GitHub-hosted Ubuntu 24.04 runner with an AMD EPYC 7763 (4 vCPUs: 2 cores, 2 threads each) and 16 GB of memory, with laravel-livewire 0.2.0 on Laravel Rust 0.2.0 and Rust 1.100.1, and PHP 8.3.37, Laravel 12.75.0, Livewire 3.8.13, Octane 2.26.0, FrankenPHP 1.14.1 and nginx 1.24.0. Each number is the median of three rounds, and the rounds agree with each other within a few percent. Every check passed, and all 3,575,390 measured requests were answered with a 200. The [full results](results/2026-12-08-run-48092395954.md) ([JSON](results/2026-12-08-run-48092395954.json)) also have each round, the calibration and every version.

### Requests per second, 32 connections

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) | Rust ÷ faster PHP |
| --- | ---: | ---: | ---: | ---: |
| Counter: GET the page | 498 | 828 | 5,393 | 6.5× |
| Counter: update that calls increment | 541 | 902 | 5,027 | 5.6× |
| Contacts: GET the page | 413 | 660 | 3,989 | 6.0× |
| Contacts: update that sets search | 409 | 693 | 3,041 | 4.4× |
| Form: update that submits invalid input | 394 | 583 | 4,540 | 7.8× |
| Children: GET the page with 20 components | 170 | 187 | 2,300 | 12.3× |

### Requests per second, 1 connection

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) | Rust ÷ faster PHP |
| --- | ---: | ---: | ---: | ---: |
| Counter: GET the page | 186 | 343 | 1,428 | 4.2× |
| Counter: update that calls increment | 182 | 379 | 1,350 | 3.6× |
| Contacts: GET the page | 150 | 270 | 1,118 | 4.1× |
| Contacts: update that sets search | 148 | 289 | 847 | 2.9× |
| Form: update that submits invalid input | 136 | 235 | 1,246 | 5.3× |
| Children: GET the page with 20 components | 64 | 73 | 749 | 10.2× |

### Latency at 1 connection, p50 / p90 / p99 in ms

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 5.21 / 6.01 / 8.18 | 2.81 / 3.02 / 4.93 | 0.67 / 0.73 / 1.03 |
| Counter: update that calls increment | 5.36 / 6.12 / 8.17 | 2.54 / 2.77 / 4.33 | 0.71 / 0.77 / 1.11 |
| Contacts: GET the page | 6.46 / 7.44 / 9.30 | 3.55 / 4.04 / 6.03 | 0.86 / 0.92 / 1.37 |
| Contacts: update that sets search | 6.62 / 7.33 / 8.84 | 3.33 / 3.66 / 5.50 | 1.16 / 1.24 / 2.07 |
| Form: update that submits invalid input | 7.24 / 8.07 / 10.2 | 4.10 / 4.46 / 6.33 | 0.77 / 0.84 / 1.28 |
| Children: GET the page with 20 components | 15.3 / 16.5 / 21.1 | 13.4 / 14.7 / 18.2 | 1.28 / 1.38 / 2.36 |

### Latency at 32 connections, p50 / p90 / p99 in ms

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 63.6 / 73.0 / 81.4 | 37.9 / 43.1 / 48.9 | 5.79 / 8.09 / 11.0 |
| Counter: update that calls increment | 58.5 / 67.2 / 75.4 | 34.7 / 39.6 / 45.7 | 6.23 / 8.69 / 11.5 |
| Contacts: GET the page | 77.0 / 86.7 / 95.8 | 47.8 / 53.0 / 58.4 | 7.88 / 10.8 / 14.1 |
| Contacts: update that sets search | 77.7 / 86.9 / 95.6 | 45.5 / 50.7 / 57.0 | 10.4 / 14.0 / 17.9 |
| Form: update that submits invalid input | 80.4 / 91.0 / 100.1 | 54.3 / 59.6 / 65.7 | 6.89 / 9.56 / 12.7 |
| Children: GET the page with 20 components | 187.8 / 204.3 / 219.0 | 170.8 / 178.3 / 188.0 | 13.8 / 19.1 / 24.1 |

### Memory, MB

| Server | Idle, PSS | Peak at 32 connections, PSS | Idle, RSS summed | Peak at 32 connections, RSS summed | Processes |
| --- | ---: | ---: | ---: | ---: | ---: |
| PHP-FPM + nginx | 142 | 142 | 552 | 552 | 14 |
| Octane + FrankenPHP | 184 | 195 | 190 | 201 | 1 |
| laravel-livewire (Rust) | 102 | 96 | 105 | 98 | 1 |

Idle is the median while the server rests after its warm-up; peak is the highest sample during its 32-connection runs. PHP-FPM's 14 processes are nginx's master and its 4 workers, and PHP-FPM's master and its 8 workers. Their RSS adds up to 552 MB because every worker counts the pages they share, OPcache's among them, once more; their PSS, which divides those pages between them, is 142 MB. Octane's own `php artisan octane:frankenphp` process, which starts and watches FrankenPHP, holds another 42 MB (PSS) that isn't counted above. laravel-livewire's process held a few MB more right after its warm-up than at any time under load later, so its peak is below its idle figure.

### The settings the calibration chose

PHP-FPM served the rounds with `pm.max_children = 8` and the JIT off, FrankenPHP with the tracing JIT. For PHP-FPM, the tracing JIT and no JIT came out within 1% of each other (402 and 404 requests per second, as the geometric mean of the six scenarios), which is less than the noise, and no JIT was ahead; for FrankenPHP, the tracing JIT was 9% faster (585 against 538). The [full results](results/2026-12-08-run-48092395954.md) have every candidate's numbers. Apart from the JIT, both PHP servers reported the same settings while they served: OPcache on with `validate_timestamps = 0`, 256 MB for OPcache, `memory_limit = 256M`, `zend.assertions = -1` and the rest of the list in the results.

## What is measured

Four components, written once in PHP and once in Rust, with the same markup:

| Component | What it does |
| --- | --- |
| Counter | A number and a button that calls `increment` |
| Contacts | A search box bound with `wire:model.live` over a table of 25 rows out of 1,000 contacts in SQLite |
| Form | Name, email and message fields with validation rules (required, at least 3 characters; required, an email address; required, at most 1,000 characters) |
| Children | A page whose view renders 20 child components |

Each server answers six requests:

| Scenario | Request |
| --- | --- |
| Counter: GET the page | `GET /counter` |
| Counter: update that calls increment | `POST /livewire/update` with the counter's snapshot and a call to `increment` |
| Contacts: GET the page | `GET /contacts`, which shows the first 25 contacts |
| Contacts: update that sets search | `POST /livewire/update` that sets `search` to `wei`; the component queries `name like %wei% or email like %wei%` and renders the 25 matches, which are spread over the whole table |
| Form: update that submits invalid input | `POST /livewire/update` that sets the name to `Jo` and the email to `not-an-email` and calls `submit`, which fails validation on all three fields and renders the errors |
| Children: GET the page with 20 components | `GET /children`, which mounts and renders the parent and its 20 children |

The updates are sent in the shape livewire.js sends them: JSON with the session's CSRF token, the component's snapshot, the changed properties and the calls. Before the load starts, one browser session opens the four pages; every request then carries that session's cookies, and each update replays the snapshot its page rendered. Both implementations accept a snapshot again and again for the life of the session, so every replay does the same work.

Before any load, and again after it, every server must answer each request correctly, or the run fails: the counter shows 1 after one increment from 0, the contacts are exactly the rows the same query returns from the database, the three validation errors are in the answer, and the 20 children are on the page. The run also fails if any measured request is answered with anything but a 200.

## How it is measured

- The load generator is [oha](https://github.com/hatoo/oha) 1.17.0, built from crates.io in the workflow, with HTTP/1.1 keep-alive connections and compression off, so no server compresses its answers.
- First, each PHP server's setup is calibrated, and each gets the one that measured faster: PHP-FPM's `pm.max_children` (1, 2, 4 and 8 times the number of vCPUs, with the JIT off), then, with those children, the JIT off against the tracing JIT for PHP-FPM, and the same two for FrankenPHP. Each candidate serves every scenario for 10 seconds at 32 connections after 5 seconds of warm-up, and the one with the most requests per second (the geometric mean over the scenarios) serves the rounds. The results show every candidate's numbers.
- Then come three rounds. In each round the three servers run one after the other, in an order that rotates from round to round. Each server starts with no stored sessions, passes the checks, warms up for 10 seconds on each scenario at 32 connections, rests while its idle memory is measured, and then serves each scenario for 30 seconds at 1 connection (latency) and for 30 seconds at 32 connections (throughput). It passes the checks again and stops.
- The numbers reported are the median of the three rounds, metric by metric. The JSON file of a run also has each round's numbers.
- Memory is sampled every 0.25 seconds from `/proc/PID/smaps_rollup`: idle is the median while the server rests after the warm-up, peak is the highest sample during the 32-connection runs. For nginx + PHP-FPM it is the sum over nginx's and PHP-FPM's processes; for Octane, the FrankenPHP process (Octane's own `php artisan octane:frankenphp` process, which only starts and watches FrankenPHP, is in the JSON apart); for Rust, the server's process. PSS is reported next to RSS because PHP-FPM's workers share pages, OPcache's above all, and adding up their RSS counts those pages once per worker.

## The setups

### PHP

- A fresh `laravel/laravel` 12 skeleton (`composer create-project laravel/laravel:^12.0`), `livewire/livewire` 3.8.13 and `laravel/octane` 2, with the components, views and routes of [`php/`](php) laid over it by [`php/setup.sh`](php/setup.sh).
- Production settings: `APP_ENV=production`, `APP_DEBUG=false`, `LOG_LEVEL=error`, `composer install --no-dev --classmap-authoritative` and `php artisan optimize`, which caches the configuration, routes, events and views.
- PHP 8.3 with OPcache on and `opcache.validate_timestamps=0`, on top of `php.ini-production`; the settings are in [`php/conf/php.d/zz-bench.ini`](php/conf/php.d/zz-bench.ini) and are the same for both PHP servers, but for the JIT, which each server gets as its calibration chose: off, as PHP 8.3 ships, or the tracing JIT with a 128 MB buffer. Once started, each PHP server reports the settings its PHP really runs with (a route of [`php/routes/web.php`](php/routes/web.php) that the benchmark calls before measuring, and never measures), and the run fails if OPcache is off or the JIT isn't as chosen. The results list those settings.
- **nginx + PHP-FPM**: PHP-FPM from the runner's PHP 8.3 packages, `pm = static` with the calibrated `pm.max_children`, behind nginx with `worker_processes auto` and the server block of Laravel's deployment guide, over a Unix socket ([`php/conf/`](php/conf)).
- **Octane + FrankenPHP**: `php artisan octane:frankenphp` with one worker per vCPU, in the official `dunglas/frankenphp` image with PHP 8.3, pinned by digest ([`php/frankenphp.Dockerfile`](php/frankenphp.Dockerfile)). The container shares the host's network and runs without a seccomp filter, so neither costs it anything. `--max-requests` is raised from Octane's default of 500 to 1,000,000, so that no worker restarts during a measurement: the other servers never restart either.

### Rust

- A Laravel Rust 0.2 application made from the official skeleton, in [`rust/`](rust), with `laravel-livewire` 0.2.0 from crates.io and its own `[workspace]` table, so the repository's workspace leaves it out. The skeleton's Inertia middleware and its empty example middleware are taken out of the `web` group, since the PHP skeleton's has neither, and so are its frontend, users and migrations, which neither application uses.
- `APP_ENV=production`, `APP_DEBUG=false`, `LOG_LEVEL=error`, a release build (`cargo build --release --locked`) with the skeleton's mimalloc allocator, served by the framework's own server with its default of one Tokio worker thread per vCPU.

### The same on both sides

- The components, their markup and the layout. The answers still differ in size, for reasons [below](#answer-sizes).
- The middleware: each framework's default `web` group, which encrypts cookies, starts the session and checks the CSRF token. Neither application adds any.
- File sessions (`SESSION_DRIVER=file`), with an empty sessions directory when each server starts.
- The data: [`scripts/make_db.py`](scripts/make_db.py) writes one SQLite file of 1,000 contacts from fixed lists, and each application reads its own copy. The checks read the expected rows from that file.
- Logging at the error level, and no access logs: nginx's is off, and FrankenPHP logs at the error level only.

## Answer sizes

The two implementations send the same markup and the same validation messages, word for word, and their update answers have the same shape: the components, each with its snapshot and its effects (the HTML and what the calls returned), and the assets. Their sizes still differ, in bytes (PHP-FPM and FrankenPHP send the same bytes):

| Scenario | PHP | laravel-livewire (Rust) | Difference |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 2,485 | 2,604 | +119 |
| Counter: update that calls increment | 599 | 685 | +86 |
| Contacts: GET the page | 7,688 | 7,776 | +88 |
| Contacts: update that sets search | 6,041 | 6,017 | −24 |
| Form: update that submits invalid input | 1,786 | 1,643 | −143 |
| Children: GET the page with 20 components | 22,089 | 26,322 | +4,233 |

- **Snapshots.** laravel-livewire's snapshots carry more: every snapshot names when it was issued and the session it belongs to (a 64-character hash), which is how the crate expires old state and refuses state from another session, and a parent's snapshot holds a hash of each child's mount parameters, so a child that the page claims to have lost can only mount again as it was. PHP Livewire's snapshots carry the locale instead, which laravel-livewire doesn't, and PHP escapes the slashes of URLs in JSON. On the page with 20 children, these fields make the whole difference: the 21 snapshots take 16,248 bytes in PHP and 20,529 in Rust.
- **Markup.** Livewire's Blade compiler marks the start and end of every `@if`, `@error` and `@foreach` with comments such as `<!--[if BLOCK]><![endif]-->`, which help livewire.js morph the page; MiniJinja templates have no such marks (laravel-livewire asks for `wire:key` on elements that come and go instead). That is why PHP's answer to the form, with its three error messages, is the larger one.
- **The page around the component.** PHP Livewire links its script with a relative path, laravel-livewire with an absolute URL from `APP_URL`, and the styles differ by a comment.

None of this changes what livewire.js does with an answer: it sends each snapshot back unchanged, and the fields it reads itself, such as a component's ID, name, children and errors, are there in both.

## Notes

- A GitHub-hosted runner is a shared virtual machine: other tenants can slow it down at any moment, and two runs can differ by several percent. The three rounds, their rotating order and the median make that noise smaller, not absent.
- Runners don't all have the same CPU: while this benchmark was built, runs landed on an Intel Xeon Platinum 8573C and on an AMD EPYC 9V45. Compare the servers within one run; each results file names its CPU.
- oha runs on the same 4 vCPUs as the server it measures, and takes its share of them. That costs every server some throughput at 32 connections.
- The requests are plain HTTP/1.1 over the loopback interface: no TLS, no network between client and server.
- These components are small and synthetic. A real application spends much of its time elsewhere, in its database, its network calls and its own code, so it won't see the same ratios.
- One session serves all the requests of a run, as one busy user would. Every request reads and writes that session's file, on both sides.
- Not measured: CPU time per request, start-up and first requests, TLS and HTTP/2, databases other than SQLite, more than 32 connections or other machine sizes, and Octane's other servers (Swoole, RoadRunner).

## Running it again

Run the **Livewire benchmark** workflow from the repository's Actions tab (`workflow_dispatch`): the `full` profile is the one published here, and its measurements take about 80 minutes, after 10 minutes of building the first time. It uploads `results.json`, `results.md`, the log and every server's answers as an artifact.

To run it on a machine of your own, with PHP 8.3 and PHP-FPM, nginx, Composer, Docker, Python 3, Rust 1.99 or later and oha:

```shell
cargo build --release --locked --manifest-path benchmarks/livewire/rust/Cargo.toml
docker build -t livewire-bench-frankenphp -f benchmarks/livewire/php/frankenphp.Dockerfile benchmarks/livewire/php
benchmarks/livewire/php/setup.sh /tmp/php-app livewire-bench-frankenphp
python3 benchmarks/livewire/scripts/bench.py --profile full \
    --php-app /tmp/php-app --frankenphp-image livewire-bench-frankenphp \
    --rust-app benchmarks/livewire/rust --rust-bin benchmarks/livewire/rust/target/release/livewire-bench \
    --work /tmp/bench-work --out /tmp/bench-out
```

`--servers rust` (or any of `fpm`, `octane` and `rust`, separated by commas) measures fewer servers, and `--profile smoke` makes a short run. The memory sampler reads other users' processes through `sudo -n` when it isn't root.
