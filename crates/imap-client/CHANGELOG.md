# Changelog

All notable changes to `laravel-imap-client` are documented here.

## 0.1.0

- `ImapServiceProvider`, which reads the `IMAP_*` variables of the PHP package: a default account and named accounts in `IMAP_ACCOUNTS`, which take what they don't set from the default one, with TLS, STARTTLS or no encryption, certificate checks with the system's or your own certificate authorities, sign-in with a password or an OAuth token (`XOAUTH2`), and the PHP package's fetch, sequence, order, key, soft-fail, flag, folder and security options.
- Clients for the configured accounts, and `Client::make` for accounts given at runtime, which connect when first used and keep up to `IMAP_MAX_CONNECTIONS` connections open.
- Folders: a tree or a flat list, with message counts, lookup by path or name with names in UTF-8, create, rename, delete, subscribe, `STATUS`, `EXAMINE`, `SELECT`, expunge and append.
- A query builder with every criterion of the PHP package, groups with `NOT` and `OR`, raw search keys, strings outside ASCII as literals, limits, pages, Laravel's `Paginator`, chunks, fetch order, leaving messages unread or marking them as read, headers only, UIDs or sequence numbers, soft fail, and results keyed as `IMAP_MESSAGE_KEY` says.
- Messages with decoded headers, addresses, dates, IDs, text and HTML bodies in UTF-8 from any charset, the HTML with its inline images embedded, attachments that can be saved to a directory or stored on a disk, flags, copy, move, delete with or without expunge, restore, move to the trash, threads, the spoofing check, and `Message::parse` for messages without a server.
- `Folder::idle`, which waits for new messages with `IDLE`, starts it again after a timeout, and connects again when the connection is lost, and the `imap:idle` command.
- The PHP package's events: `MessageNew`, `MessageMoved`, `MessageCopied`, `MessageDeleted`, `MessageRestored`, `FlagNew`, `FlagDeleted`, `FolderNew`, `FolderMoved` and `FolderDeleted`.
- `laravel_imap_client::fake()`, mailboxes kept in memory for your tests, with assertions, and `Mail` to build the messages to put in them.
