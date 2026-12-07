//! The events the crate dispatches, as the PHP package's event classes do.
//!
//! Listen to them like to any event:
//!
//! ```no_run
//! use laravel::Application;
//! use laravel::event::Event;
//! use laravel_imap_client::events::MessageNew;
//!
//! Application::configure().with_events(|events, _| {
//!     events.listen(async |event: Event<MessageNew>| {
//!         tracing::info!(subject = %event.message.subject(), "a message arrived");
//!     });
//! });
//! ```
//!
//! Events are dispatched inside an application only: in a handler, a command, a job or a test
//! with an application. A listener that fails is reported, and doesn't fail the operation
//! that dispatched it.

use laravel::context::Context;

use crate::folder::Folder;
use crate::message::Message;

/// A message arrived while a folder was watched with [`Folder::idle`] or `imap:idle`.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessageNew {
    /// The new message.
    pub message: Message,
}

/// A message was moved to another folder with [`Message::move_to`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessageMoved {
    /// The message where it was.
    pub old_message: Message,
    /// The message where it is now.
    pub new_message: Message,
}

/// A message was copied to another folder with [`Message::copy`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessageCopied {
    /// The original.
    pub old_message: Message,
    /// The copy.
    pub new_message: Message,
}

/// A message was flagged as deleted, and maybe expunged, with [`Message::delete`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessageDeleted {
    /// The message.
    pub message: Message,
}

/// A message's deleted flag was removed with [`Message::restore`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MessageRestored {
    /// The message.
    pub message: Message,
}

/// A flag was set on a message with [`Message::set_flag`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FlagNew {
    /// The message, with its new flags.
    pub message: Message,
    /// The flag, as given: `Seen`, `Flagged`, a keyword.
    pub flag: String,
}

/// A flag was removed from a message with [`Message::unset_flag`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FlagDeleted {
    /// The message, with its remaining flags.
    pub message: Message,
    /// The flag, as given.
    pub flag: String,
}

/// A folder was created with [`Client::create_folder`](crate::Client::create_folder).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FolderNew {
    /// The folder.
    pub folder: Folder,
}

/// A folder was renamed with [`Folder::rename`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FolderMoved {
    /// The folder under its old name.
    pub old_folder: Folder,
    /// The folder under its new name.
    pub new_folder: Folder,
}

/// A folder was deleted with [`Folder::delete`] or
/// [`Client::delete_folder`](crate::Client::delete_folder).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FolderDeleted {
    /// The folder as it was.
    pub folder: Folder,
}

/// Dispatch an event when there is an application to dispatch it in.
pub(crate) async fn dispatch<E: Send + Sync + 'static>(event: impl FnOnce() -> E) {
    if Context::current().is_none() {
        return;
    }
    if let Err(error) = laravel::event::dispatch(event()).await {
        laravel::report(error);
    }
}
