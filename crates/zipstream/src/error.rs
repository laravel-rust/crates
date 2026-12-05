/// A zip couldn't be built.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A local file to add doesn't exist, can't be read, or is a folder.
    #[error("`{0}` can't be added to the zip: it isn't a readable file.")]
    NotAFile(String),

    /// A URL was added with [`Zip::add`](crate::Zip::add), which takes files on this machine.
    #[error(
        "`{0}` isn't a file on this machine. Add a URL with `add_url`, and a file on a storage disk with `add_from_disk`."
    )]
    NotLocal(String),

    /// A file's name is empty once it has been cleaned, or is longer than a zip can hold.
    #[error("`{0}` isn't a usable name for a file in a zip.")]
    InvalidName(String),

    /// A file's URL answered with an error.
    #[error("`{name}` can't be added to the zip: {url} answered with HTTP {status}.")]
    DownloadRefused {
        /// The file's name in the zip.
        name: String,
        /// The URL, without its query string.
        url: String,
        /// The status the URL answered with.
        status: u16,
    },

    /// A file's URL couldn't be reached, or its download broke off.
    #[error("`{name}` can't be added to the zip: the download from {url} failed.")]
    DownloadFailed {
        /// The file's name in the zip.
        name: String,
        /// The URL, without its query string.
        url: String,
    },

    /// A file's length changed after the download announced the size of the zip.
    #[error("`{0}` changed size while the zip was being sent.")]
    SizeChanged(String),

    /// `ZIPSTREAM_COMPRESSION_METHOD` or `ZIPSTREAM_CONFLICT_STRATEGY` holds a value that isn't known.
    #[error("`{value}` isn't a valid {setting}. Use {expected}.")]
    InvalidSetting {
        /// What the setting is called.
        setting: &'static str,
        /// The value that was given.
        value: String,
        /// The values that are accepted.
        expected: &'static str,
    },
}
