use std::path::PathBuf;

/// What can go wrong with modules.
///
/// Commands print the error's text, which says what to change. A problem found while the
/// application starts, such as a statuses file that isn't valid JSON or a module whose required
/// module is disabled, stops the application with this error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No module has this name.
    #[error("Module [{0}] does not exist.")]
    NotFound(String),

    /// Several names given to a command don't match a module.
    #[error("Modules [{}] do not exist.", .0.join(", "))]
    NotFoundMany(Vec<String>),

    /// The module exists but is disabled, so it registered nothing.
    #[error(
        "Module [{0}] is disabled, so it registered nothing. Enable it with `module:enable {0}` and restart the application."
    )]
    Disabled(String),

    /// Two modules have the same name or alias.
    #[error("Two modules are named [{0}]. Give each module a name and an alias of its own.")]
    Duplicate(String),

    /// An enabled module needs a module that is missing or disabled.
    #[error("{0}")]
    Requirements(String),

    /// The modules can't start, such as when their statuses can't be read.
    #[error("{0}")]
    Startup(String),

    /// The statuses file can't be read as a map of module names to `true` or `false`.
    #[error(
        "The module statuses file [{}] is not valid: {reason}. Fix or restore the file (it maps module names to true or false).",
        path.display()
    )]
    InvalidStatuses {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },

    /// A module name a command was given can't be a module.
    #[error("{0}")]
    InvalidName(String),

    /// A file the command would write is there already.
    #[error("File : {} already exists.", .0.display())]
    FileExists(PathBuf),

    /// A module directory the command would create is there already.
    #[error("Module [{0}] already exists!")]
    ModuleExists(String),

    /// A generator needs a module, and none was given or chosen with `module:use`.
    #[error(
        "No module given, and no module is set with module:use. Pass the module name, or run `module:use <module>` first."
    )]
    NoModule,

    /// The activator can't store a status, such as one that reads statuses from the environment.
    #[error("{0}")]
    Activator(String),

    /// The application's files can't be changed as the command needs.
    #[error("{0}")]
    Scaffold(String),

    /// Reading or writing a file failed.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// Why it failed.
        source: std::io::Error,
    },
}

impl Error {
    pub(crate) fn io(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> Self {
        let context = context.into();
        move |source| Self::Io { context, source }
    }
}
