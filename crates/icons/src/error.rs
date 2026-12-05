/// An icon couldn't be found or rendered, or the icon sets are set up wrongly.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No icon set has a prefix that the name starts with.
    #[error(
        "No icon set matches `{name}`. An icon's name starts with its set's prefix: {prefixes}."
    )]
    UnknownSet {
        /// The name that was asked for.
        name: String,
        /// The prefixes of the registered sets, ready to read.
        prefixes: String,
    },

    /// The set the name points at has no such icon.
    #[error("The icon `{name}` isn't in the `{set}` icon set.")]
    NotFound {
        /// The name that was asked for.
        name: String,
        /// The set that was searched.
        set: String,
    },

    /// The name holds something other than letters, digits, dashes, underscores and dots.
    #[error("`{0}` isn't a valid icon name.")]
    InvalidName(String),

    /// The icon's file doesn't hold an `<svg>` element.
    #[error("The icon `{0}` can't be rendered: its file doesn't start with an `<svg>` element.")]
    NotSvg(String),

    /// An attribute's name holds a space, a quote, or another character a name can't have.
    #[error("`{0}` isn't a valid attribute name.")]
    InvalidAttribute(String),

    /// An icon was asked for in an application that hasn't registered the provider.
    #[error(
        "Icons aren't set up. Register `IconsServiceProvider` in your application's providers."
    )]
    NotRegistered,

    /// The provider is registered, but there is no icon set to look in.
    #[error(
        "There are no icon sets. Put your icons in `resources/svg`, or add a set in `with_config`."
    )]
    NoSets,

    /// A set reads its icons from a folder that doesn't exist.
    #[error("The `{set}` icon set reads from `{path}`, which isn't a folder.")]
    MissingFolder {
        /// The set's name.
        set: String,
        /// The folder it was given.
        path: String,
    },

    /// A set's prefix is empty or holds something other than letters, digits and dashes.
    #[error(
        "The `{set}` icon set has the prefix `{prefix}`, which isn't usable. Use letters, digits and dashes."
    )]
    InvalidPrefix {
        /// The set's name.
        set: String,
        /// The prefix it was given.
        prefix: String,
    },

    /// Two sets share a prefix, so one of them could never be reached.
    #[error("The icon sets `{first}` and `{second}` both use the prefix `{prefix}`.")]
    DuplicatePrefix {
        /// The shared prefix.
        prefix: String,
        /// The set registered first.
        first: String,
        /// The set registered second.
        second: String,
    },
}
