# Changelog

All notable changes to `laravel-pail` are documented here.

## 0.1.0

- The `pail` command, which shows the application's log messages in the terminal as they are written, whatever channel they go to.
- Filters: `--filter`, `--message`, `--level`, and `--user` or `--auth`.
- `-v` for each message's fields and context, and `-vv` for its source and spans.
- A logging layer that passes messages on only while a command is tailing, and cleans up after a command that was killed.
- `PailServiceProvider`, which reads `PAIL_ENABLED`.
