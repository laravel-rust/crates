# Livewire benchmark, preliminary run of 2026-12-08 14:58 UTC

1 round(s); in each, every server served every scenario for 15 s at 1 and at 32 connections, after 5 s of warm-up. Numbers are the median of the rounds. Every check passed, and every measured request answered 200.

## Requests per second, 32 connections

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) | Rust ÷ faster PHP |
| --- | ---: | ---: | ---: | ---: |
| Counter: GET the page | 709 | 1,357 | 9,980 | 7.4× |
| Counter: update that calls increment | 771 | 1,426 | 9,375 | 6.6× |
| Contacts: GET the page (25 of 1,000 rows) | 533 | 860 | 5,807 | 6.7× |
| Contacts: update that sets search to "wei" | 633 | 1,098 | 5,265 | 4.8× |
| Form: update that submits invalid input | 683 | 965 | 7,554 | 7.8× |
| Parent with 20 child components: GET | 334 | 362 | 4,538 | 12.5× |

## Requests per second, 1 connection

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) | Rust ÷ faster PHP |
| --- | ---: | ---: | ---: | ---: |
| Counter: GET the page | 246 | 527 | 2,114 | 4.0× |
| Counter: update that calls increment | 274 | 569 | 1,957 | 3.4× |
| Contacts: GET the page (25 of 1,000 rows) | 200 | 429 | 1,424 | 3.3× |
| Contacts: update that sets search to "wei" | 212 | 360 | 1,132 | 3.1× |
| Form: update that submits invalid input | 234 | 357 | 1,569 | 4.4× |
| Parent with 20 child components: GET | 126 | 145 | 1,074 | 7.4× |

## Latency at 1 connection, p50 / p90 / p99 in ms

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 3.79 / 4.67 / 7.92 | 1.83 / 1.95 / 3.62 | 0.46 / 0.50 / 0.59 |
| Counter: update that calls increment | 3.37 / 4.34 / 7.74 | 1.69 / 1.80 / 3.44 | 0.49 / 0.54 / 0.62 |
| Contacts: GET the page (25 of 1,000 rows) | 4.49 / 5.59 / 12.8 | 2.25 / 2.40 / 4.48 | 0.60 / 0.66 / 3.71 |
| Contacts: update that sets search to "wei" | 4.32 / 5.70 / 9.73 | 2.29 / 2.50 / 8.21 | 0.80 / 0.86 / 3.38 |
| Form: update that submits invalid input | 4.07 / 4.88 / 7.18 | 2.55 / 2.73 / 5.83 | 0.56 / 0.62 / 2.58 |
| Parent with 20 child components: GET | 7.74 / 8.37 / 10.9 | 6.72 / 7.47 / 9.59 | 0.83 / 0.89 / 3.49 |

## Latency at 32 connections, p50 / p90 / p99 in ms

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 42.5 / 53.9 / 104.5 | 22.8 / 27.5 / 32.8 | 3.06 / 4.36 / 8.31 |
| Counter: update that calls increment | 39.6 / 50.0 / 79.8 | 21.3 / 26.1 / 37.5 | 3.26 / 4.63 / 8.44 |
| Contacts: GET the page (25 of 1,000 rows) | 54.2 / 77.9 / 158.6 | 30.1 / 56.6 / 118.4 | 4.36 / 6.75 / 37.2 |
| Contacts: update that sets search to "wei" | 48.1 / 59.5 / 106.6 | 28.2 / 33.4 / 41.8 | 5.81 / 8.25 / 12.0 |
| Form: update that submits invalid input | 46.2 / 53.9 / 61.7 | 31.5 / 37.5 / 64.4 | 3.87 / 5.66 / 10.5 |
| Parent with 20 child components: GET | 95.1 / 105.9 / 115.8 | 87.8 / 94.3 / 103.3 | 6.74 / 9.62 / 14.7 |

## Memory, MB

Idle: after the warm-up, with no requests. Peak: the highest sample (every 0.25 s) during the 32-connection runs. PSS shares each page between the processes that hold it, so it adds up across PHP-FPM's processes; RSS summed counts shared pages, such as OPcache, once per process.

| Server | Idle, PSS | Peak at 32 connections, PSS | Idle, RSS summed | Peak at 32 connections, RSS summed | Processes |
| --- | ---: | ---: | ---: | ---: | ---: |
| PHP-FPM + nginx | 147 | 147 | 584 | 584 | 14 |
| Octane + FrankenPHP | 167 | 175 | 173 | 181 | 1 |
| laravel-livewire (Rust) | 108 | 101 | 111 | 104 | 1 |

## Response sizes, bytes

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 2,485 | 2,485 | 2,604 |
| Counter: update that calls increment | 599 | 599 | 685 |
| Contacts: GET the page (25 of 1,000 rows) | 7,688 | 7,688 | 7,776 |
| Contacts: update that sets search to "wei" | 6,041 | 6,041 | 6,017 |
| Form: update that submits invalid input | 1,786 | 1,786 | 1,643 |
| Parent with 20 child components: GET | 22,089 | 22,089 | 26,322 |

## PHP-FPM calibration

Requests per second at 32 connections, 5 s per scenario. pm.max_children = 8 served the rounds.

| pm.max_children | Geometric mean | counter-page | counter-increment | contacts-page | contacts-search | form-invalid | children-page |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 602 | 780 | 814 | 566 | 639 | 649 | 320 |
| 8 | 624 | 780 | 824 | 587 | 694 | 667 | 338 |
| 16 | 570 | 755 | 811 | 569 | 606 | 560 | 292 |
| 32 | 551 | 757 | 773 | 522 | 556 | 571 | 290 |

## Environment

|  | Version |
| --- | --- |
| Runner image | ubuntu24 20261129.29.1 |
| OS, kernel | Ubuntu 24.04.5 LTS, 7.0.0-1020-azure |
| CPU | AMD EPYC 9V45 96-Core Processor, 4 vCPUs (2 cores × 2 threads) |
| Memory | 15.6 GB |
| PHP-FPM | PHP 8.3.37 (fpm-fcgi) (built: Nov 21 2026 08:37:31) |
| nginx | nginx version: nginx/1.24.0 (Ubuntu) |
| FrankenPHP | FrankenPHP v1.14.1 PHP 8.3.37 Caddy v2.11.9 h1:bhZtcRKQOq0fuLvEgCdPYvUxXyGn9kzjG4lh2332DTE= |
| FrankenPHP's PHP | PHP 8.3.37 (cli) (built: Nov 24 2026 04:26:54) (ZTS) |
| FrankenPHP image | livewire-bench-frankenphp |
| Laravel | v12.75.0 |
| Livewire | v3.8.13 |
| Octane | v2.26.0 |
| SQLite in PHP | 3.45.1 |
| Rust | rustc 1.100.1 (20ddd0171 2026-11-25) |
| laravel-livewire | 0.2.0 |
| laravel-rust | 0.2.0 |
| libsqlite3-sys | 0.40.0 |
| oha | oha 1.17.0 |
| Commit | 0402146297c1e727b70365cb6c30a6952dd37463 |
| Run | https://github.com/laravel-rust/crates/actions/runs/48086549450 |
| Date | 2026-12-08 14:58 UTC |
