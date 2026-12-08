# Livewire benchmark, full run of 2026-12-08 15:21 UTC

3 round(s); in each, every server served every scenario for 30 s at 1 and at 32 connections, after 10 s of warm-up. Numbers are the median of the rounds. Every check passed, and every measured request answered 200.

## Requests per second, 32 connections

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) | Rust ÷ faster PHP |
| --- | ---: | ---: | ---: | ---: |
| Counter: GET the page | 498 | 828 | 5,393 | 6.5× |
| Counter: update that calls increment | 541 | 902 | 5,027 | 5.6× |
| Contacts: GET the page (25 of 1,000 rows) | 413 | 660 | 3,989 | 6.0× |
| Contacts: update that sets search to "wei" | 409 | 693 | 3,041 | 4.4× |
| Form: update that submits invalid input | 394 | 583 | 4,540 | 7.8× |
| Parent with 20 child components: GET | 170 | 187 | 2,300 | 12.3× |

## Requests per second, 1 connection

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) | Rust ÷ faster PHP |
| --- | ---: | ---: | ---: | ---: |
| Counter: GET the page | 186 | 343 | 1,428 | 4.2× |
| Counter: update that calls increment | 182 | 379 | 1,350 | 3.6× |
| Contacts: GET the page (25 of 1,000 rows) | 150 | 270 | 1,118 | 4.1× |
| Contacts: update that sets search to "wei" | 148 | 289 | 847 | 2.9× |
| Form: update that submits invalid input | 136 | 235 | 1,246 | 5.3× |
| Parent with 20 child components: GET | 64.2 | 73.4 | 749 | 10.2× |

## Latency at 1 connection, p50 / p90 / p99 in ms

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 5.21 / 6.01 / 8.18 | 2.81 / 3.02 / 4.93 | 0.67 / 0.73 / 1.03 |
| Counter: update that calls increment | 5.36 / 6.12 / 8.17 | 2.54 / 2.77 / 4.33 | 0.71 / 0.77 / 1.11 |
| Contacts: GET the page (25 of 1,000 rows) | 6.46 / 7.44 / 9.30 | 3.55 / 4.04 / 6.03 | 0.86 / 0.92 / 1.37 |
| Contacts: update that sets search to "wei" | 6.62 / 7.33 / 8.84 | 3.33 / 3.66 / 5.50 | 1.16 / 1.24 / 2.07 |
| Form: update that submits invalid input | 7.24 / 8.07 / 10.2 | 4.10 / 4.46 / 6.33 | 0.77 / 0.84 / 1.28 |
| Parent with 20 child components: GET | 15.3 / 16.5 / 21.1 | 13.4 / 14.7 / 18.2 | 1.28 / 1.38 / 2.36 |

## Latency at 32 connections, p50 / p90 / p99 in ms

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 63.6 / 73.0 / 81.4 | 37.9 / 43.1 / 48.9 | 5.79 / 8.09 / 11.0 |
| Counter: update that calls increment | 58.5 / 67.2 / 75.4 | 34.7 / 39.6 / 45.7 | 6.23 / 8.69 / 11.5 |
| Contacts: GET the page (25 of 1,000 rows) | 77.0 / 86.7 / 95.8 | 47.8 / 53.0 / 58.4 | 7.88 / 10.8 / 14.1 |
| Contacts: update that sets search to "wei" | 77.7 / 86.9 / 95.6 | 45.5 / 50.7 / 57.0 | 10.4 / 14.0 / 17.9 |
| Form: update that submits invalid input | 80.4 / 91.0 / 100.1 | 54.3 / 59.6 / 65.7 | 6.89 / 9.56 / 12.7 |
| Parent with 20 child components: GET | 187.8 / 204.3 / 219.0 | 170.8 / 178.3 / 188.0 | 13.8 / 19.1 / 24.1 |

## Memory, MB

Idle: after the warm-up, with no requests. Peak: the highest sample (every 0.25 s) during the 32-connection runs. PSS shares each page between the processes that hold it, so it adds up across PHP-FPM's processes; RSS summed counts shared pages, such as OPcache, once per process.

| Server | Idle, PSS | Peak at 32 connections, PSS | Idle, RSS summed | Peak at 32 connections, RSS summed | Processes |
| --- | ---: | ---: | ---: | ---: | ---: |
| PHP-FPM + nginx | 142 | 142 | 552 | 552 | 14 |
| Octane + FrankenPHP | 184 | 195 | 190 | 201 | 1 |
| laravel-livewire (Rust) | 102 | 96 | 105 | 98 | 1 |

## Response sizes, bytes

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 2,485 | 2,485 | 2,604 |
| Counter: update that calls increment | 599 | 599 | 685 |
| Contacts: GET the page (25 of 1,000 rows) | 7,688 | 7,688 | 7,776 |
| Contacts: update that sets search to "wei" | 6,041 | 6,041 | 6,017 |
| Form: update that submits invalid input | 1,786 | 1,786 | 1,643 |
| Parent with 20 child components: GET | 22,089 | 22,089 | 26,322 |

## Calibration of the PHP servers

Requests per second at 32 connections, 10 s per scenario after 5 s of warm-up. Each PHP server serves the rounds with the setup that had the highest geometric mean.

First PHP-FPM's pm.max_children, with the JIT off (1); then, with the pm.max_children chosen (8), PHP-FPM with the JIT off and with the tracing JIT, back to back (2); then FrankenPHP with the JIT off and with the tracing JIT (3).

| Setup | Geometric mean | counter-page | counter-increment | contacts-page | contacts-search | form-invalid | children-page |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1. PHP-FPM, pm.max_children = 4 (JIT off) | 401 | 529 | 553 | 422 | 432 | 432 | 181 |
| 1. PHP-FPM, pm.max_children = 8 (JIT off) | 415 | 565 | 584 | 448 | 444 | 432 | 180 |
| 1. PHP-FPM, pm.max_children = 16 (JIT off) | 390 | 550 | 563 | 400 | 405 | 408 | 170 |
| 1. PHP-FPM, pm.max_children = 32 (JIT off) | 385 | 516 | 542 | 415 | 403 | 414 | 170 |
| 2. PHP-FPM, JIT off | 404 | 551 | 572 | 428 | 427 | 424 | 177 |
| 2. PHP-FPM, tracing JIT | 402 | 556 | 548 | 437 | 426 | 409 | 182 |
| 3. FrankenPHP, JIT off | 538 | 745 | 853 | 631 | 645 | 538 | 174 |
| 3. FrankenPHP, tracing JIT | 585 | 846 | 922 | 683 | 693 | 569 | 192 |

Chosen: PHP-FPM: pm.max_children = 8, JIT off; FrankenPHP: tracing JIT.

## PHP settings, as each server reported them while it served the rounds

| Setting | PHP-FPM + nginx | Octane + FrankenPHP |
| --- | --- | --- |
| PHP | 8.3.37 (fpm-fcgi) | 8.3.37 (frankenphp, ZTS) |
| OPcache in use | yes | yes |
| JIT in use | no | yes |
| opcache.enable | 1 | 1 |
| opcache.validate_timestamps | 0 | 0 |
| opcache.jit | disable | tracing |
| opcache.jit_buffer_size | 0 | 128M |
| opcache.memory_consumption | 256 | 256 |
| opcache.interned_strings_buffer | 32 | 32 |
| opcache.max_accelerated_files | 20000 | 20000 |
| memory_limit | 256M | 256M |
| realpath_cache_size | 4096K | 4096K |
| zend.assertions | -1 | -1 |
| pcre.jit | 1 | 1 |

## Requests per second of each round, 32 connections

| Scenario | PHP-FPM + nginx | Octane + FrankenPHP | laravel-livewire (Rust) |
| --- | ---: | ---: | ---: |
| Counter: GET the page | 498, 513, 489 | 828, 817, 828 | 5,296, 5,428, 5,393 |
| Counter: update that calls increment | 532, 557, 541 | 904, 887, 902 | 5,013, 5,027, 5,075 |
| Contacts: GET the page (25 of 1,000 rows) | 392, 413, 415 | 671, 660, 658 | 3,941, 4,000, 3,989 |
| Contacts: update that sets search to "wei" | 385, 409, 418 | 693, 685, 695 | 2,982, 3,041, 3,068 |
| Form: update that submits invalid input | 392, 394, 414 | 583, 580, 586 | 4,540, 4,482, 4,589 |
| Parent with 20 child components: GET | 171, 166, 170 | 185, 190, 187 | 2,300, 2,266, 2,304 |

## Environment

|  | Version |
| --- | --- |
| Runner image | ubuntu24 20261129.29.1 |
| OS, kernel | Ubuntu 24.04.5 LTS, 7.0.0-1020-azure |
| CPU | AMD EPYC 7763 64-Core Processor, 4 vCPUs (2 cores × 2 threads) |
| Memory | 15.6 GB |
| PHP-FPM | PHP 8.3.37 (fpm-fcgi) (built: Nov 21 2026 08:37:31) |
| nginx | nginx version: nginx/1.24.0 (Ubuntu) |
| FrankenPHP | FrankenPHP v1.14.1 PHP 8.3.37 Caddy v2.11.9 h1:bhZtcRKQOq0fuLvEgCdPYvUxXyGn9kzjG4lh2332DTE= |
| FrankenPHP's PHP | PHP 8.3.37 (cli) (built: Nov 24 2026 04:26:54) (ZTS) |
| FrankenPHP image | dunglas/frankenphp:1.14.1-php8.3.37-trixie@sha256:5fcd6467b00292591b93d8ed8a6e9799732c7c596d738758b45be52f1f9e7593 |
| Laravel | v12.75.0 |
| Livewire | v3.8.13 |
| Octane | v2.26.0 |
| SQLite in PHP | 3.45.1 |
| Rust | rustc 1.100.1 (20ddd0171 2026-11-25) |
| laravel-livewire | 0.2.0 |
| laravel-rust | 0.2.0 |
| libsqlite3-sys | 0.40.0 |
| oha | oha 1.17.0 |
| Commit | 69a0243be439e8e1e8f604e75b17dd21e1d03e9a |
| Run | https://github.com/laravel-rust/crates/actions/runs/48092395954 |
| Date | 2026-12-08 15:21 UTC |
