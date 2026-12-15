# Searching

[Back to the guide](README.md)

![A search of the executions](images/search.png)

Every list of the dashboard has a search bar: requests, jobs, commands, queries and the other kinds of work, slow queries, slow functions, errors, traces, logs, and the spans of one execution. All of them read one language, the Kibana Query Language, so a search you would write in Kibana reads the same here.

Type a search and press **Search** or Enter. The sentence under the bar says how much matches, the charts of the page follow the search, and the address of the page carries it, so a link you share opens the same search.

## Writing a search

| Write | To find |
| --- | --- |
| `status: 500` | Rows whose field has that value. Case does not matter. |
| `status >= 500`, `duration > 1.5s` | Numbers, statuses, durations, times and levels compare with `<`, `<=`, `>` and `>=`. |
| `kind: job and failed: true` | Rows where both hold. |
| `status: 404 or status: 500` | Rows where one of them holds. |
| `not user: taylor` | Rows where it does not hold, the rows without a user among them. |
| `kind: job and (failed: true or duration > 30s)` | `and` binds tighter than `or`; parentheses group. |
| `status: (404 or 500)` | Several values for one field. |
| `path: /checkout/*` | `*` stands for any characters, and none. |
| `error: "timed out"` | Quotes keep words together, and keep `(`, `)`, `:` and `*` as they are. |
| `user: *` | Rows that have a user at all. `not user: *` finds those without. |
| `checkout timeout` | Words without a field are looked for in the names, paths, messages and the like of the list. Every word must be found. |

Fields hold different things, and a value is matched by what its field holds:

- A **keyword** (a name, a path, a user, an identifier) matches as a whole: `path: /checkout` does not find `/checkout/41/pay`, and `path: /checkout/*` does. A request's name is found with its method and without: `name: /orders` and `name: "GET /orders"`.
- **Text** (an error, a log message, a statement) matches when it holds every word, in any order: `error: gateway timed`. In quotes it must hold the phrase.
- A **status** is a number or a class: `status: 5xx`.
- A **duration** takes `us`, `ms`, `s`, `m` and `h`: `duration > 200ms`. A number alone is milliseconds.
- A **time** is a date, a date and a time, a time today, or a distance from now: `started: 2026-12-15`, `started > "2026-12-15 10:30"`, `started > 10:30`, `started > now-15m`. A date alone is the whole day. Dates and times are in your browser's time zone unless you write another: `started > 2026-12-15T10:30:00Z`.
- A **level** compares by how much it matters: `level >= warn` finds warnings and errors.
- **True or false**: `failed: true`.

Two things are easier than in Kibana. Braces and double colons are ordinary characters, so routes and Rust paths are written as they are: `name: /products/{slug}`, `target: app::jobs`. And a colon inside a value needs no quotes: `location: src/handlers.rs:61`, `url: https://api.example.com/v1`.

A search can be 2000 characters long.

## The bar helps you write

![Suggestions under the bar](images/search-suggest.png)

- **Suggestions.** An empty bar offers the fields of its list. Type the start of a field and choose it with the arrow keys and Enter, or with Tab; after a field the bar offers the values it knows, and after a whole test, `and`, `or` and `and not`. Escape puts the suggestions away.
- **Syntax** opens a short reference under the bar: the fields of this list, the rules above, and examples made of the list's own fields. Press an example to put it in the bar.

  ![The reference that Syntax opens](images/search-syntax.png)

- **Recent searches.** An empty bar also offers the last eight searches you ran on this list. They are kept in your browser, not on the server.
- **The cross** in the bar clears the search.

![A search with a mistake in it](images/search-mistake.png)

When a search can't be read, the bar says what is wrong in a sentence and selects the place, so you can type over it. A misspelt field gets the name you probably meant. Meanwhile the list goes on showing the last search that could be read, and the bar says which.

## From a value to a search

Point at a value in a list, or tap it on a phone, and two small buttons come up beside it. **+** adds the value to the search: only rows that have it. **−** adds its opposite: every row but those. On the Logs page every field of a line has them, so two clicks narrow thousands of lines to one order or one customer.

The buttons write an ordinary test into the bar. With a keyboard, type the same test: the bar's suggestions name the field for you.

## More rows, and a file of them

A list shows its first 50 rows. **Show more** under it adds 50 at a time, up to 500; past that, narrow the search.

**Export** saves the rows on the page as a CSV file, with the same columns in plain units: durations in milliseconds and times in ISO 8601. The file opens in a spreadsheet as it is. A cell that would start like a formula (`=`, `+`, `-`, `@`) gets an apostrophe in front, so that a spreadsheet shows what was recorded instead of running it.

## What each list is searched by

The **Syntax** button shows the same tables in the dashboard, for the list you are on.

### Executions, on the Traces page

<!-- fields:executions -->
| Field | Holds | What it is | Other names |
| --- | --- | --- | --- |
| `kind` | keyword | What ran: a request, job, command, scheduled task, tick, background task or workflow. |  |
| `name` | keyword | The route, job, command or task: name: /products/\* or name: \*SendOrder\*. | `route`, `job`, `command`, `task`, `operation` |
| `method` | keyword | A request's HTTP method. |  |
| `path` | keyword | The path a request asked for: path: /checkout/\*. | `url` |
| `status` | status | A request's HTTP status: a number, or a class like 5xx. | `code`, `status_code` |
| `failed` | true or false | Whether it failed. |  |
| `duration` | duration | How long it took: 200ms, 1.5s. A number alone is milliseconds. | `took` |
| `started` | time | When it started: a date and time, or now-15m. | `time`, `@timestamp`, `started_at` |
| `user` | keyword | Who was signed in. | `user_id` |
| `error` | text | What it failed with: error: timeout, or error: "index out of bounds". | `exception` |
| `trace` | keyword | The trace it belongs to. | `trace_id`, `trace.id` |
| `id` | keyword | The execution's identifier. | `execution`, `uid` |
| `parent` | keyword | The execution that dispatched this one. | `dispatched_by` |
| `instance` | keyword | The process that ran it, by the name it records under. | `host`, `hostname` |
| `pod` | keyword | The pod it ran in: pod: checkout-\*. |  |
| `container` | keyword | The container it ran in. |  |
| `namespace` | keyword | The namespace of its pod. | `ns` |
| `cluster` | keyword | The cluster it ran in. |  |
| `node` | keyword | The machine it ran on. |  |
| `role` | keyword | The kind of process that ran it: server, worker, daemon (a command that keeps running) or command. |  |
| `release` | keyword | The release of the application that ran it. | `version` |
| `spans` | number | How many spans it opened. |  |
| `logs` | number | How many lines it logged. |  |
| `thread` | duration | Time it spent on a thread. | `busy` |
| `stall` | duration | Its longest stretch on a thread without yielding. | `blocked` |
<!-- /fields:executions -->

A trace or an execution that you name in full, as in `trace: 4bf92f3577b34da6a3ce929d0e0e4736` or `id: 01M9WQNZ7K00560R1NBN75P6GV`, is looked up whenever it ran, not only in the window you are looking at: an identifier copied from a log line or a bug report rarely comes with its hour.

### Log lines, on the Logs page

<!-- fields:logs -->
| Field | Holds | What it is | Other names |
| --- | --- | --- | --- |
| `message` | text | What the line says. | `msg` |
| `level` | level | error, warn, info, debug or trace. level >= warn means warnings and errors. |  |
| `target` | keyword | The module that wrote it: target: app::handlers, or target: app::\*. | `module`, `logger` |
| `fields` | text | The line's own fields, as written. |  |
| `time` | time | When it was written: a date and time, or now-15m. | `@timestamp`, `logged`, `logged_at` |
| `execution` | keyword | The execution it was written in. | `entry`, `id` |
| `instance` | keyword | The process that wrote it, by the name it records under. | `host`, `hostname` |
| `pod` | keyword | The pod that wrote it: pod: checkout-\*. |  |
| `container` | keyword | The container that wrote it. |  |
| `namespace` | keyword | The namespace of its pod. | `ns` |
| `cluster` | keyword | The cluster it was written in. |  |
| `node` | keyword | The machine it was written on. |  |
| `role` | keyword | The kind of process that wrote it: server, worker, daemon (a command that keeps running) or command. |  |
| `fields.…` | any | A line's own fields, like fields.order: 349 or fields.order: \*. | |
<!-- /fields:logs -->

### Errors

<!-- fields:errors -->
| Field | Holds | What it is | Other names |
| --- | --- | --- | --- |
| `type` | keyword | The error's type: type: \*HttpError. | `class`, `type_name` |
| `message` | text | What it says. |  |
| `location` | keyword | Where in the code it comes from: location: src/handlers.rs\*. | `place`, `file` |
| `state` | keyword | open, resolved or ignored. |  |
| `count` | number | How often it happened in this window. | `in_window` |
| `occurrences` | number | How often it happened since it was first seen. | `total`, `ever` |
| `first_seen` | time | When it was first seen. |  |
| `last_seen` | time | When it was last seen. |  |
| `first_release` | keyword | The release it was first seen in. |  |
| `last_release` | keyword | The release it was last seen in. | `release` |
<!-- /fields:errors -->

The Errors page lists the open errors unless you choose another state. A search that names a state, like `state: resolved`, is taken at its word.

### Routes, jobs, commands, statements and the other operations

The pages under Activity and Where time goes list operations: one row for a route, a job, a statement, a destination. They are searched by their figures in the window.

<!-- fields:operations -->
| Field | Holds | What it is | Other names |
| --- | --- | --- | --- |
| `name` | keyword | The route, job, command, statement, destination or span: name: /products/\*. | `route`, `job`, `command`, `task`, `destination`, `operation`, `span` |
| `detail` | text | A statement's text, with values replaced by ?. | `statement`, `sql`, `text` |
| `method` | keyword | A route's or a destination's HTTP method. |  |
| `calls` | number | How many times it ran in this window. | `count` |
| `failed` | number | How many of those failed. | `failures` |
| `failure` | number | The share that failed, in percent: failure > 1. | `failure_rate` |
| `client_errors` | number | How many requests were answered with a 4xx status. |  |
| `median` | duration | The median duration. | `p50` |
| `p95` | duration | The duration 95% of calls finish within. |  |
| `total` | duration | The time all its calls took together. | `total_time`, `time` |
| `last_seen` | time | When it last ran. |  |
<!-- /fields:operations -->

### Slow queries

<!-- fields:statements -->
| Field | Holds | What it is | Other names |
| --- | --- | --- | --- |
| `statement` | text | The statement's text, with values replaced by ?. | `sql`, `query`, `detail` |
| `name` | keyword | Its short name, like SELECT products. |  |
| `why` | keyword | What stands out: slow, heavy or repeated. | `flag`, `flags` |
| `table` | keyword | A table it reads or writes. | `tables` |
| `calls` | number | How many times it ran in this window. | `count` |
| `median` | duration | The median duration. | `p50` |
| `p95` | duration | The duration 95% of runs finish within. |  |
| `total` | duration | The time all its runs took together. | `total_time`, `time` |
| `share` | number | Its share of all database time, in percent. |  |
<!-- /fields:statements -->

### Slow functions

<!-- fields:functions -->
| Field | Holds | What it is | Other names |
| --- | --- | --- | --- |
| `function` | keyword | The function's or the handler's name: function: render_\*. | `name`, `span`, `handler` |
| `module` | keyword | The module it is in: module: app::handlers. | `target` |
| `location` | keyword | Where it is in the code: location: src/handlers.rs\*. | `file`, `place` |
| `kind` | keyword | function for a function of your own; request, job, command and the like for a handler. |  |
| `why` | keyword | What stands out: slow or blocking. | `flag`, `flags` |
| `calls` | number | How many times it ran in this window. | `count` |
| `median` | duration | The median duration. | `p50` |
| `p95` | duration | The duration 95% of calls finish within. |  |
| `total` | duration | The time all its calls took together. | `total_time`, `time` |
| `blocked` | number | How many times it kept a thread too long. | `stalls` |
<!-- /fields:functions -->

### The spans of one execution

<!-- fields:spans -->
| Field | Holds | What it is | Other names |
| --- | --- | --- | --- |
| `kind` | keyword | query, outgoing, cache, redis, mail, view, span, and the kinds of executions. |  |
| `name` | keyword | The span's name: name: SELECT\*. |  |
| `statement` | text | A statement's text, with values replaced by ?. | `sql` |
| `url` | keyword | An outgoing request's address: url: https://api.example.com/\*. |  |
| `status` | status | An outgoing request's HTTP status. |  |
| `duration` | duration | How long it took. | `took` |
| `start` | duration | How far into the execution it started. | `offset` |
| `own` | duration | Its time outside the spans it opened. |  |
| `failed` | true or false | Whether it failed. |  |
| `blocked` | true or false | Whether it kept a thread too long without yielding. |  |
| `thread` | duration | Its time on a thread. | `busy` |
| `stall` | duration | Its longest stretch on a thread without yielding. |  |
| `attrs.…` | any | A span's own attributes, like attrs.cache.hit: false. One with a dot in its name needs no prefix: cache.hit: false. | |
<!-- /fields:spans -->

## Addresses

The search is the `q` of the page's address, and the search among the spans of one execution is its `find`. A search longer than about 700 characters runs like any other but stays out of the address, and the bar says so: some applications keep the address of the page you are on in a cookie, and a browser drops a cookie that grows past 4 KB.

Addresses from before 0.3, with `search=`, `kind=`, `min=`, `user=` or `trace=` in them, still open. The page rewrites them as the search they stand for.

## Searching through the API

The dashboard's lists come from a JSON API under `/observe/api`, behind the same access rules as the dashboard. Each list takes the same search:

```
GET /observe/api/entries?range=1h&q=status%20%3E%3D%20500%20and%20duration%20%3E%201s
```

| Parameter | Meaning |
| --- | --- |
| `q` | The search. |
| `tz` | Your time zone, in minutes east of UTC, for dates and times written without one. |
| `limit` | How many executions or operations to return: 50 unless you ask, 500 at most. |
| `range`, or `from` and `to` | The window: `15m`, `1h`, `6h`, `24h`, `7d`, `30d`, or two moments in milliseconds. |

The lists are `entries` (executions), `logs`, `errors`, `operations?kind=request` (and `job`, `query`, `outgoing` and the other kinds), `slow-queries`, `functions` and `entries/{id}/spans`. `GET /observe/api/fields` returns the fields of each.

A search that can't be read is answered with status 422 and what is wrong:

```json
{
  "message": "There is no field `stauts` to search executions by. Did you mean `status`?",
  "error": { "start": 0, "end": 6 }
}
```

`start` and `end` point at the place in the search, counted the way a browser counts the characters of a text field.
