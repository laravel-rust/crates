# Changelog

All notable changes to `laravel-imap-client` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-imap-client@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-imap-client@0.4`.

Nothing changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-imap-client@0.3`.

Nothing changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-imap-client@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-imap-client@0.1`.

Nothing changes in how the package is used.

## 0.1.1

Fixes from installing 0.1.0 from crates.io into a new application, following the README, and running it against Dovecot:

- `idle` and `imap:idle` stop when told, by `until` or by Ctrl+C or `SIGTERM`, even while new messages keep coming. They only looked for the stop while waiting in `IDLE`, so a folder that never went quiet kept them running.
- `move_to` leaves a message that is already in the folder where it is, and returns it. Servers gave it a new UID there, so the README's listener, which files orders in `INBOX/Orders`, looped for ever under the README's `imap:idle INBOX/Orders --account billing`: each move was a new message to `IDLE`, and moved again.
- The README's example of creating, renaming and deleting folders creates `INBOX/Projects` before `INBOX/Projects/2026`. Dovecot made the parent only a name that holds others and dropped it when its child was renamed away, so the example's last line failed with `FolderNotFound`. The README says why.

## 0.1.0

- `ImapServiceProvider`, which reads the `IMAP_*` variables of the PHP package: a default account and named accounts in `IMAP_ACCOUNTS`, which take what they don't set from the default one, with TLS, STARTTLS or no encryption, certificate checks with the system's or your own certificate authorities, sign-in with a password or an OAuth token (`XOAUTH2`), and the PHP package's fetch, sequence, order, key, soft-fail, flag, folder and security options.
- Clients for the configured accounts, and `Client::make` for accounts given at runtime, which connect when first used and keep up to `IMAP_MAX_CONNECTIONS` connections open.
- Folders: a tree or a flat list, with message counts, lookup by path or name with names in UTF-8, create, rename, delete, subscribe, `STATUS`, `EXAMINE`, `SELECT`, expunge and append.
- A query builder with every criterion of the PHP package, groups with `NOT` and `OR`, raw search keys, strings outside ASCII as literals, limits, pages, Laravel's `Paginator`, chunks, fetch order, leaving messages unread or marking them as read, headers only, UIDs or sequence numbers, soft fail, and results keyed as `IMAP_MESSAGE_KEY` says.
- Messages with decoded headers, addresses, dates, IDs, text and HTML bodies in UTF-8 from any charset, the HTML with its inline images embedded, attachments that can be saved to a directory or stored on a disk, flags, copy, move, delete with or without expunge, restore, move to the trash, threads, the spoofing check, and `Message::parse` for messages without a server.
- `Folder::idle`, which waits for new messages with `IDLE`, starts it again after a timeout, and connects again when the connection is lost, and the `imap:idle` command.
- The PHP package's events: `MessageNew`, `MessageMoved`, `MessageCopied`, `MessageDeleted`, `MessageRestored`, `FlagNew`, `FlagDeleted`, `FolderNew`, `FolderMoved` and `FolderDeleted`.
- `laravel_imap_client::fake()`, mailboxes kept in memory for your tests, with assertions, and `Mail` to build the messages to put in them.
