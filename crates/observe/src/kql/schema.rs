//! The fields each list can be searched by.

use serde_json::{Value, json};

/// What kind of value a field holds, which decides how it is matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldType {
    /// Prose: a value matches when the field contains every word of it, whatever the case
    /// and in any order. In quotes, it matches when the field contains the phrase.
    Text,
    /// A name, a path or an identifier: a value matches the whole field, whatever the case.
    /// `*` stands for any characters.
    Keyword,
    Number,
    /// An HTTP status: a number, or a class like `5xx`.
    Status,
    /// Microseconds, written as `200ms` or `1.5s`.
    Duration,
    /// Milliseconds since the epoch, written as a date and time or `now-1h`.
    Time,
    Bool,
    /// A log level: `error`, `warn`, `info`, `debug` or `trace`.
    Level,
}

impl FieldType {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Keyword => "keyword",
            Self::Number => "number",
            Self::Status => "status",
            Self::Duration => "duration",
            Self::Time => "date",
            Self::Bool => "boolean",
            Self::Level => "level",
        }
    }
}

/// The case a field's values are always stored in, when there is one. A value is looked for
/// in that case, with a comparison the database can answer from an index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stored {
    AnyCase,
    Lower,
    Upper,
}

/// One field of a list.
#[derive(Debug)]
pub(crate) struct Field {
    pub(crate) name: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) kind: FieldType,
    /// The column it is read from, for a list read from a table.
    pub(crate) column: &'static str,
    /// Whether the column can be empty (NULL).
    pub(crate) nullable: bool,
    pub(crate) stored: Stored,
    /// Whether the value starts with the row's HTTP method, when the row has one: a
    /// request's name is kept as `GET /orders`. A search for the whole value finds it with
    /// the method and without.
    pub(crate) after_method: bool,
    /// Whether a value written without a field searches this one.
    pub(crate) bare: bool,
    /// Whether the field says where the row's process runs: its pod, its namespace. A row
    /// only has its instance's name; the instances that fit a test are looked up, and the
    /// test becomes one of the row's instance. `column` is the instance's own column.
    pub(crate) placed: bool,
    pub(crate) about: &'static str,
    /// Values worth suggesting.
    pub(crate) values: &'static [&'static str],
}

impl Field {
    const fn new(name: &'static str, kind: FieldType, about: &'static str) -> Self {
        Self {
            name,
            aliases: &[],
            kind,
            column: name,
            nullable: false,
            stored: Stored::AnyCase,
            after_method: false,
            bare: false,
            placed: false,
            about,
            values: &[],
        }
    }

    const fn column(mut self, column: &'static str) -> Self {
        self.column = column;
        self
    }

    const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    const fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    const fn stored(mut self, stored: Stored) -> Self {
        self.stored = stored;
        self
    }

    const fn after_method(mut self) -> Self {
        self.after_method = true;
        self
    }

    const fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    const fn placed(mut self) -> Self {
        self.placed = true;
        self.nullable = true;
        self
    }

    const fn values(mut self, values: &'static [&'static str]) -> Self {
        self.values = values;
        self
    }

    /// Whether `name` names this field, whatever its case.
    pub(crate) fn answers_to(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
            || self
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    }
}

/// Fields a row has besides the listed ones, under a prefix: a log line's own fields, a
/// span's attributes.
#[derive(Debug)]
pub(crate) struct Dynamic {
    pub(crate) prefix: &'static str,
    /// The column that holds them as JSON, for a list read from a table.
    pub(crate) column: &'static str,
    /// Whether a name with a dot in it that isn't a listed field is one of them, without the
    /// prefix: `cache.key` for `attrs.cache.key`.
    pub(crate) dotted: bool,
    pub(crate) about: &'static str,
}

/// The fields of one list.
#[derive(Debug)]
pub(crate) struct Schema {
    pub(crate) name: &'static str,
    pub(crate) fields: &'static [Field],
    pub(crate) dynamic: Option<Dynamic>,
    /// What one row is called.
    pub(crate) item: &'static str,
    pub(crate) examples: &'static [&'static str],
}

impl Schema {
    pub(crate) fn field(&self, name: &str) -> Option<&'static Field> {
        let fields: &'static [Field] = self.fields;
        fields.iter().find(|field| field.answers_to(name))
    }

    /// The fields for the search bar's suggestions and its help.
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "item": self.item,
            "examples": self.examples,
            "fields": self.fields.iter().map(|field| json!({
                "name": field.name,
                "type": field.kind.name(),
                "about": field.about,
                "aliases": field.aliases,
                "values": field.values,
                "bare": field.bare,
            })).collect::<Vec<_>>(),
            "dynamic": self.dynamic.as_ref().map(|dynamic| json!({
                "prefix": dynamic.prefix,
                "about": dynamic.about,
            })),
        })
    }
}

use FieldType::{Bool, Duration, Keyword, Level, Number, Status, Text, Time};

const ROLES: &[&str] = &["server", "worker", "daemon", "command"];

const KINDS: &[&str] = &[
    "request",
    "job",
    "command",
    "schedule",
    "tick",
    "background",
    "workflow",
];
const METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const STATUSES: &[&str] = &["200", "201", "302", "404", "422", "500", "4xx", "5xx"];
const BOOLEANS: &[&str] = &["true", "false"];
const LEVEL_NAMES: &[&str] = &["error", "warn", "info", "debug", "trace"];

/// Single executions: requests, job runs, commands, scheduled runs, and the rest.
pub(crate) static EXECUTIONS: Schema = Schema {
    name: "executions",
    item: "execution",
    examples: &[
        "status >= 500",
        "kind: job and failed: true",
        "path: /checkout* and duration > 1s",
        "user: 42 and not status: 2xx",
        "started > now-15m and error: timeout",
    ],
    dynamic: None,
    fields: &[
        Field::new(
            "kind",
            Keyword,
            "What ran: a request, job, command, scheduled task, tick, background task or workflow.",
        )
        .stored(Stored::Lower)
        .values(KINDS),
        Field::new(
            "name",
            Keyword,
            "The route, job, command or task: name: /products/* or name: *SendOrder*.",
        )
        .aliases(&["route", "job", "command", "task", "operation"])
        .after_method()
        .bare(),
        Field::new("method", Keyword, "A request's HTTP method.")
            .nullable()
            .stored(Stored::Upper)
            .values(METHODS),
        Field::new(
            "path",
            Keyword,
            "The path a request asked for: path: /checkout/*.",
        )
        .aliases(&["url"])
        .nullable()
        .bare(),
        Field::new(
            "status",
            Status,
            "A request's HTTP status: a number, or a class like 5xx.",
        )
        .aliases(&["code", "status_code"])
        .nullable()
        .values(STATUSES),
        Field::new("failed", Bool, "Whether it failed.").values(BOOLEANS),
        Field::new(
            "duration",
            Duration,
            "How long it took: 200ms, 1.5s. A number alone is milliseconds.",
        )
        .aliases(&["took"]),
        Field::new(
            "started",
            Time,
            "When it started: a date and time, or now-15m.",
        )
        .column("started_at")
        .aliases(&["time", "@timestamp", "started_at"]),
        Field::new("user", Keyword, "Who was signed in.")
            .column("user_key")
            .aliases(&["user_id"])
            .nullable()
            .bare(),
        Field::new(
            "error",
            Text,
            "What it failed with: error: timeout, or error: \"index out of bounds\".",
        )
        .aliases(&["exception"])
        .nullable()
        .bare(),
        Field::new("trace", Keyword, "The trace it belongs to.")
            .column("trace_id")
            .aliases(&["trace_id", "trace.id"])
            .stored(Stored::Lower)
            .bare(),
        Field::new("id", Keyword, "The execution's identifier.")
            .column("uid")
            .aliases(&["execution", "uid"])
            .stored(Stored::Upper)
            .bare(),
        Field::new("parent", Keyword, "The execution that dispatched this one.")
            .column("parent_uid")
            .aliases(&["dispatched_by"])
            .nullable()
            .stored(Stored::Upper),
        Field::new(
            "instance",
            Keyword,
            "The process that ran it, by the name it records under.",
        )
        .aliases(&["host", "hostname"])
        .nullable(),
        Field::new("pod", Keyword, "The pod it ran in: pod: checkout-*.").placed(),
        Field::new("container", Keyword, "The container it ran in.").placed(),
        Field::new("namespace", Keyword, "The namespace of its pod.")
            .aliases(&["ns"])
            .placed(),
        Field::new("cluster", Keyword, "The cluster it ran in.").placed(),
        Field::new("node", Keyword, "The machine it ran on.").placed(),
        Field::new(
            "role",
            Keyword,
            "The kind of process that ran it: server, worker, daemon (a command that keeps running) or command.",
        )
        .values(ROLES)
        .placed(),
        Field::new(
            "release",
            Keyword,
            "The release of the application that ran it.",
        )
        .aliases(&["version"])
        .nullable(),
        Field::new("spans", Number, "How many spans it opened.").column("span_count"),
        Field::new("logs", Number, "How many lines it logged.").column("log_count"),
        Field::new("thread", Duration, "Time it spent on a thread.")
            .column("busy")
            .aliases(&["busy"]),
        Field::new(
            "stall",
            Duration,
            "Its longest stretch on a thread without yielding.",
        )
        .aliases(&["blocked"]),
    ],
};

/// Log lines.
pub(crate) static LOGS: Schema = Schema {
    name: "logs",
    item: "line",
    examples: &[
        "level: error",
        "level >= warn and target: app::*",
        "message: \"payment declined\"",
        "fields.order: 349",
        "time > now-10m and not level: debug",
    ],
    dynamic: Some(Dynamic {
        prefix: "fields.",
        column: "fields",
        dotted: false,
        about: "A line's own fields, like fields.order: 349 or fields.order: *.",
    }),
    fields: &[
        Field::new("message", Text, "What the line says.")
            .aliases(&["msg"])
            .bare(),
        Field::new(
            "level",
            Level,
            "error, warn, info, debug or trace. level >= warn means warnings and errors.",
        )
        .values(LEVEL_NAMES),
        Field::new(
            "target",
            Keyword,
            "The module that wrote it: target: app::handlers, or target: app::*.",
        )
        .aliases(&["module", "logger"])
        .bare(),
        Field::new("fields", Text, "The line's own fields, as written.")
            .nullable()
            .bare(),
        Field::new(
            "time",
            Time,
            "When it was written: a date and time, or now-15m.",
        )
        .column("logged_at")
        .aliases(&["@timestamp", "logged", "logged_at"]),
        Field::new("execution", Keyword, "The execution it was written in.")
            .column("entry_uid")
            .aliases(&["entry", "id"])
            .nullable()
            .stored(Stored::Upper),
        Field::new(
            "instance",
            Keyword,
            "The process that wrote it, by the name it records under.",
        )
        .aliases(&["host", "hostname"])
        .nullable(),
        Field::new("pod", Keyword, "The pod that wrote it: pod: checkout-*.").placed(),
        Field::new("container", Keyword, "The container that wrote it.").placed(),
        Field::new("namespace", Keyword, "The namespace of its pod.")
            .aliases(&["ns"])
            .placed(),
        Field::new("cluster", Keyword, "The cluster it was written in.").placed(),
        Field::new("node", Keyword, "The machine it was written on.").placed(),
        Field::new(
            "role",
            Keyword,
            "The kind of process that wrote it: server, worker, daemon (a command that keeps running) or command.",
        )
        .values(ROLES)
        .placed(),
    ],
};

/// Error groups.
pub(crate) static ERRORS: Schema = Schema {
    name: "errors",
    item: "error",
    examples: &[
        "type: *HttpError",
        "message: timeout and count > 10",
        "location: src/handlers.rs*",
        "last_seen > now-1h and state: open",
    ],
    dynamic: None,
    fields: &[
        Field::new("type", Keyword, "The error's type: type: *HttpError.")
            .aliases(&["class", "type_name"])
            .bare(),
        Field::new("message", Text, "What it says.").bare(),
        Field::new(
            "location",
            Keyword,
            "Where in the code it comes from: location: src/handlers.rs*.",
        )
        .aliases(&["place", "file"])
        .nullable()
        .bare(),
        Field::new("state", Keyword, "open, resolved or ignored.")
            .values(&["open", "resolved", "ignored"]),
        Field::new("count", Number, "How often it happened in this window.")
            .aliases(&["in_window"]),
        Field::new(
            "occurrences",
            Number,
            "How often it happened since it was first seen.",
        )
        .aliases(&["total", "ever"]),
        Field::new("first_seen", Time, "When it was first seen."),
        Field::new("last_seen", Time, "When it was last seen."),
        Field::new(
            "first_release",
            Keyword,
            "The release it was first seen in.",
        )
        .nullable(),
        Field::new("last_release", Keyword, "The release it was last seen in.")
            .aliases(&["release"])
            .nullable(),
    ],
};

/// One kind of work, listed by operation: routes, jobs, statements, destinations, spans.
pub(crate) static OPERATIONS: Schema = Schema {
    name: "operations",
    item: "operation",
    examples: &[
        "name: /checkout*",
        "p95 > 200ms and calls > 100",
        "failure > 1",
        "statement: orders and not name: INSERT*",
        "last_seen > now-5m",
    ],
    dynamic: None,
    fields: &[
        Field::new(
            "name",
            Keyword,
            "The route, job, command, statement, destination or span: name: /products/*.",
        )
        .aliases(&[
            "route",
            "job",
            "command",
            "task",
            "destination",
            "operation",
            "span",
        ])
        .after_method()
        .bare(),
        Field::new(
            "detail",
            Text,
            "A statement's text, with values replaced by ?.",
        )
        .aliases(&["statement", "sql", "text"])
        .nullable()
        .bare(),
        Field::new(
            "method",
            Keyword,
            "A route's or a destination's HTTP method.",
        )
        .nullable()
        .values(METHODS),
        Field::new("calls", Number, "How many times it ran in this window.").aliases(&["count"]),
        Field::new("failed", Number, "How many of those failed.").aliases(&["failures"]),
        Field::new(
            "failure",
            Number,
            "The share that failed, in percent: failure > 1.",
        )
        .aliases(&["failure_rate"]),
        Field::new(
            "client_errors",
            Number,
            "How many requests were answered with a 4xx status.",
        ),
        Field::new("median", Duration, "The median duration.").aliases(&["p50"]),
        Field::new("p95", Duration, "The duration 95% of calls finish within."),
        Field::new("total", Duration, "The time all its calls took together.")
            .aliases(&["total_time", "time"]),
        Field::new("last_seen", Time, "When it last ran."),
    ],
};

/// The statements the Slow queries page lists.
pub(crate) static STATEMENTS: Schema = Schema {
    name: "statements",
    item: "statement",
    examples: &[
        "why: repeated",
        "table: orders",
        "statement: \"where customer\" and p95 > 50ms",
        "share > 20 or calls > 1000",
    ],
    dynamic: None,
    fields: &[
        Field::new(
            "statement",
            Text,
            "The statement's text, with values replaced by ?.",
        )
        .aliases(&["sql", "query", "detail"])
        .bare(),
        Field::new("name", Keyword, "Its short name, like SELECT products.").bare(),
        Field::new("why", Keyword, "What stands out: slow, heavy or repeated.")
            .aliases(&["flag", "flags"])
            .values(&["slow", "heavy", "repeated"]),
        Field::new("table", Keyword, "A table it reads or writes.").aliases(&["tables"]),
        Field::new("calls", Number, "How many times it ran in this window.").aliases(&["count"]),
        Field::new("median", Duration, "The median duration.").aliases(&["p50"]),
        Field::new("p95", Duration, "The duration 95% of runs finish within."),
        Field::new("total", Duration, "The time all its runs took together.")
            .aliases(&["total_time", "time"]),
        Field::new(
            "share",
            Number,
            "Its share of all database time, in percent.",
        ),
    ],
};

/// The functions and handlers the Slow functions page lists.
pub(crate) static FUNCTIONS: Schema = Schema {
    name: "functions",
    item: "function",
    examples: &[
        "why: blocking",
        "function: render_*",
        "location: src/handlers.rs* and p95 > 100ms",
        "kind: request or module: app::jobs*",
    ],
    dynamic: None,
    fields: &[
        Field::new("function", Keyword, "The function's or the handler's name: function: render_*.").aliases(&["name", "span", "handler"]).after_method().bare(),
        Field::new("module", Keyword, "The module it is in: module: app::handlers.").aliases(&["target"]).nullable().bare(),
        Field::new("location", Keyword, "Where it is in the code: location: src/handlers.rs*.").aliases(&["file", "place"]).nullable().bare(),
        Field::new("kind", Keyword, "function for a function of your own; request, job, command and the like for a handler.").values(&["function", "request", "job", "command", "schedule"]),
        Field::new("why", Keyword, "What stands out: slow or blocking.").aliases(&["flag", "flags"]).values(&["slow", "blocking"]),
        Field::new("calls", Number, "How many times it ran in this window.").aliases(&["count"]),
        Field::new("median", Duration, "The median duration.").aliases(&["p50"]),
        Field::new("p95", Duration, "The duration 95% of calls finish within."),
        Field::new("total", Duration, "The time all its calls took together.").aliases(&["total_time", "time"]),
        Field::new("blocked", Number, "How many times it kept a thread too long.").aliases(&["stalls"]),
    ],
};

/// The spans of one execution.
pub(crate) static SPANS: Schema = Schema {
    name: "spans",
    item: "span",
    examples: &[
        "kind: query and duration > 10ms",
        "statement: orders",
        "failed: true or blocked: true",
        "cache.hit: false",
    ],
    dynamic: Some(Dynamic {
        prefix: "attrs.",
        column: "attrs",
        dotted: true,
        about: "A span's own attributes, like attrs.cache.hit: false. One with a dot in its name needs no prefix: cache.hit: false.",
    }),
    fields: &[
        Field::new(
            "kind",
            Keyword,
            "query, outgoing, cache, redis, mail, view, span, and the kinds of executions.",
        )
        .values(&[
            "query", "outgoing", "cache", "redis", "mail", "view", "span",
        ]),
        Field::new("name", Keyword, "The span's name: name: SELECT*.").bare(),
        Field::new(
            "statement",
            Text,
            "A statement's text, with values replaced by ?.",
        )
        .aliases(&["sql"])
        .nullable()
        .bare(),
        Field::new(
            "url",
            Keyword,
            "An outgoing request's address: url: https://api.example.com/*.",
        )
        .nullable()
        .bare(),
        Field::new("status", Status, "An outgoing request's HTTP status.")
            .nullable()
            .values(STATUSES),
        Field::new("duration", Duration, "How long it took.").aliases(&["took"]),
        Field::new("start", Duration, "How far into the execution it started.")
            .aliases(&["offset"]),
        Field::new("own", Duration, "Its time outside the spans it opened."),
        Field::new("failed", Bool, "Whether it failed.").values(BOOLEANS),
        Field::new(
            "blocked",
            Bool,
            "Whether it kept a thread too long without yielding.",
        )
        .values(BOOLEANS),
        Field::new("thread", Duration, "Its time on a thread.").aliases(&["busy"]),
        Field::new(
            "stall",
            Duration,
            "Its longest stretch on a thread without yielding.",
        ),
    ],
};

/// Every list, by the name the dashboard asks for it with.
pub(crate) static SCHEMAS: [&Schema; 7] = [
    &EXECUTIONS,
    &LOGS,
    &ERRORS,
    &OPERATIONS,
    &STATEMENTS,
    &FUNCTIONS,
    &SPANS,
];
