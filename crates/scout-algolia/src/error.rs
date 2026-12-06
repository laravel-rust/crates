/// Something the Algolia engine couldn't do.
///
/// The API keys travel in headers, so no message here includes them.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No application ID is configured.
    #[error(
        "No Algolia application is configured. Set `ALGOLIA_APP_ID`, or `app_id` in the `AlgoliaConfig` you give `AlgoliaEngine::new`."
    )]
    MissingAppId,

    /// No admin API key is configured.
    #[error(
        "No Algolia admin API key is configured. Set `ALGOLIA_SECRET`, or `admin_key` in the `AlgoliaConfig` you give `AlgoliaEngine::new`."
    )]
    MissingAdminKey,

    /// No search-only API key is configured, which secured search keys are made from.
    #[error(
        "No Algolia search-only API key is configured. Set `ALGOLIA_SEARCH_KEY` to the search API key from your dashboard's API keys page."
    )]
    MissingSearchKey,

    /// The service provider isn't registered, so there is no configuration to work with.
    #[error(
        "The Algolia configuration isn't loaded. Add `AlgoliaServiceProvider` in `with_providers`."
    )]
    ProviderNotRegistered,

    /// `algolia:sync` was run while the search configuration chooses another engine, such as one
    /// registered for a second Algolia application. The value is that engine's driver name.
    #[error(
        "`algolia:sync` works on the `algolia` search engine, but `SEARCH_ENGINE` chooses `{0}`. Run it with `SEARCH_ENGINE=algolia`. For an Algolia engine you registered yourself, `search:index` sends the settings."
    )]
    OtherEngine(String),

    /// The engine was given settings through `EngineConfig::custom(..).settings(..)`.
    #[error(
        "The `algolia` search engine reads its settings from `AlgoliaConfig`, which you change in `with_config`. Select it with `SEARCH_ENGINE=algolia` or `EngineConfig::custom(\"algolia\")`, without settings."
    )]
    SettingsInEngineConfig,

    /// An entry of `ALGOLIA_HOSTS` isn't an `http` or `https` URL.
    #[error(
        "`{0}` in `ALGOLIA_HOSTS` must be an http or https URL, such as `https://example.algolia.net`."
    )]
    InvalidHost(String),

    /// `ALGOLIA_BATCH_SIZE` is zero or larger than Algolia takes.
    #[error("`ALGOLIA_BATCH_SIZE` must be between 1 and 1000, not {0}.")]
    InvalidBatchSize(usize),

    /// None of Algolia's hosts answered.
    #[error("Algolia couldn't be reached to {action}: {reason}")]
    Unreachable {
        /// What the engine was doing.
        action: String,
        /// Why the last host failed.
        reason: String,
    },

    /// Algolia answered with an error status. `message` is what it said.
    #[error("Algolia refused to {action} (HTTP {status}): {message}")]
    Refused {
        /// What the engine was doing.
        action: String,
        /// The HTTP status of Algolia's answer.
        status: u16,
        /// Algolia's `message`, or the start of its answer.
        message: String,
    },

    /// Algolia answered with something that isn't the JSON it documents.
    #[error("Algolia's answer when asked to {action} couldn't be read.")]
    UnreadableAnswer {
        /// What the engine was doing.
        action: String,
    },

    /// A search is ordered by a field whose replica doesn't exist yet.
    #[error(
        "Index `{index}` has no replica `{replica}` to order it by `{field}`. Run `search:index` to create it."
    )]
    MissingReplica {
        /// The model's index.
        index: String,
        /// The replica the order needs.
        replica: String,
        /// The field the search is ordered by.
        field: String,
    },

    /// A task didn't finish in the time the engine waits for one.
    #[error("Algolia hadn't finished the task to {action} after {seconds} seconds.")]
    TaskTimedOut {
        /// What the task does.
        action: String,
        /// How long the engine waited.
        seconds: u64,
    },

    /// The search asks for something Algolia can't do. The message says what, and what to do
    /// instead.
    #[error("{0}")]
    Unsupported(String),
}
