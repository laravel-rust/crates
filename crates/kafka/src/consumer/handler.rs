//! Handlers, middlewares and callbacks.

use std::any::type_name;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use laravel::container::{__Injectable, CallbackResult};

use super::MessageConsumer;
use crate::message::{ConsumedMessage, TopicPartition};

pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub(crate) type ErasedHandler =
    Arc<dyn Fn(ConsumedMessage, MessageConsumer) -> BoxFuture<laravel::Result<()>> + Send + Sync>;

pub(crate) type ErasedMiddleware =
    Arc<dyn Fn(ConsumedMessage, Next) -> BoxFuture<laravel::Result<()>> + Send + Sync>;

pub(crate) type ConsumerCallback = Arc<dyn Fn(MessageConsumer) -> BoxFuture<()> + Send + Sync>;

pub(crate) type StopCallback = Arc<dyn Fn() -> BoxFuture<()> + Send + Sync>;

pub(crate) type AssignmentCallback = Arc<dyn Fn(&[TopicPartition]) + Send + Sync>;

pub(crate) type Predicate = Arc<dyn Fn(&laravel::Error) -> bool + Send + Sync>;

/// An async function or closure that handles consumed messages.
///
/// It takes the [`ConsumedMessage`], then optionally the [`MessageConsumer`] (to commit or to
/// stop), then any number of services as `Inject<T>` and config sections as `Section<T>`, as a
/// listener does. It returns `()` or `laravel::Result<()>`; an error fails the message.
///
/// ```
/// use laravel::config::Section;
/// use laravel_kafka::{ConsumedMessage, KafkaConfig, MessageConsumer};
///
/// async fn log_order(message: ConsumedMessage) {
///     tracing::info!(order = %message.body()["id"], "order received");
/// }
///
/// async fn handle_order(
///     message: ConsumedMessage,
///     consumer: MessageConsumer,
///     kafka: Section<KafkaConfig>,
/// ) -> laravel::Result<()> {
///     tracing::info!(group = kafka.consumer_group_id, offset = message.offset(), "handled");
///     consumer.commit(&message).await?;
///     Ok(())
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a Kafka message handler",
    label = "expected an async function taking `ConsumedMessage`",
    note = "a handler takes `ConsumedMessage`, then optionally `MessageConsumer`, then `Inject<T>` services or `Section<T>` config sections, and returns `()` or `laravel::Result<()>`"
)]
pub trait Handler<Args>: Send + Sync + 'static {
    /// Resolve the handler's services in the current context, then call it.
    fn call(
        &self,
        message: ConsumedMessage,
        consumer: MessageConsumer,
    ) -> impl Future<Output = laravel::Result<()>> + Send;
}

/// Marks the handlers that take the consumer as their second argument.
#[doc(hidden)]
pub struct WithConsumer<T>(PhantomData<fn() -> T>);

impl<T> fmt::Debug for WithConsumer<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("WithConsumer")
    }
}

macro_rules! handler {
    ($($arg:ident),*) => {
        impl<H, F, R, $($arg,)*> Handler<(ConsumedMessage, $($arg,)*)> for H
        where
            H: Fn(ConsumedMessage, $($arg),*) -> F + Send + Sync + 'static,
            F: Future<Output = R> + Send,
            R: CallbackResult,
            $($arg: __Injectable,)*
        {
            #[allow(non_snake_case, unused_variables)]
            async fn call(&self, message: ConsumedMessage, consumer: MessageConsumer) -> laravel::Result<()> {
                $(let $arg = $arg::resolve(type_name::<H>()).await?;)*
                self(message, $($arg),*).await.into_result()
            }
        }

        impl<H, F, R, $($arg,)*> Handler<WithConsumer<(ConsumedMessage, MessageConsumer, $($arg,)*)>> for H
        where
            H: Fn(ConsumedMessage, MessageConsumer, $($arg),*) -> F + Send + Sync + 'static,
            F: Future<Output = R> + Send,
            R: CallbackResult,
            $($arg: __Injectable,)*
        {
            #[allow(non_snake_case)]
            async fn call(&self, message: ConsumedMessage, consumer: MessageConsumer) -> laravel::Result<()> {
                $(let $arg = $arg::resolve(type_name::<H>()).await?;)*
                self(message, consumer, $($arg),*).await.into_result()
            }
        }
    };
}

handler!();
handler!(A1);
handler!(A1, A2);
handler!(A1, A2, A3);
handler!(A1, A2, A3, A4);
handler!(A1, A2, A3, A4, A5);
handler!(A1, A2, A3, A4, A5, A6);
handler!(A1, A2, A3, A4, A5, A6, A7);
handler!(A1, A2, A3, A4, A5, A6, A7, A8);

pub(crate) fn erase_handler<H: Handler<Args>, Args: 'static>(handler: H) -> ErasedHandler {
    let handler = Arc::new(handler);
    Arc::new(move |message, consumer| {
        let handler = Arc::clone(&handler);
        Box::pin(async move { handler.call(message, consumer).await })
    })
}

/// A step every message passes before its handler. It can look at the message, change it, or
/// stop it by not calling `next`, in which case the message counts as handled.
///
/// A closure taking the message and [`Next`] is a middleware:
///
/// ```
/// use laravel_kafka::{ConsumedMessage, Next};
///
/// let only_acme = async |message: ConsumedMessage, next: Next| -> laravel::Result<()> {
///     if message.header("tenant") != Some("acme") {
///         return Ok(());
///     }
///     next.run(message).await
/// };
/// # let _ = only_acme;
/// ```
pub trait Middleware: Send + Sync + 'static {
    /// Pass the message on with `next.run(message)`, or don't.
    fn handle(
        &self,
        message: ConsumedMessage,
        next: Next,
    ) -> impl Future<Output = laravel::Result<()>> + Send;
}

impl<M, F, R> Middleware for M
where
    M: Fn(ConsumedMessage, Next) -> F + Send + Sync + 'static,
    F: Future<Output = R> + Send,
    R: CallbackResult,
{
    async fn handle(&self, message: ConsumedMessage, next: Next) -> laravel::Result<()> {
        self(message, next).await.into_result()
    }
}

pub(crate) fn erase_middleware(middleware: impl Middleware) -> ErasedMiddleware {
    let middleware = Arc::new(middleware);
    Arc::new(move |message, next| {
        let middleware = Arc::clone(&middleware);
        Box::pin(async move { middleware.handle(message, next).await })
    })
}

/// The middlewares and the handler a message goes through.
pub(crate) struct Chain {
    pub(crate) middlewares: Vec<ErasedMiddleware>,
    pub(crate) handler: ErasedHandler,
}

/// The rest of the way to the handler: the middlewares after this one, then the handler.
#[must_use = "a message only reaches its handler when you call `run`"]
pub struct Next {
    chain: Arc<Chain>,
    index: usize,
    consumer: MessageConsumer,
}

impl fmt::Debug for Next {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Next")
            .field(
                "middlewares_left",
                &(self.chain.middlewares.len() - self.index),
            )
            .finish_non_exhaustive()
    }
}

impl Next {
    pub(crate) const fn start(chain: Arc<Chain>, consumer: MessageConsumer) -> Self {
        Self {
            chain,
            index: 0,
            consumer,
        }
    }

    /// Pass the message on.
    ///
    /// # Errors
    ///
    /// Returns what the rest of the way returns: a middleware's error or the handler's.
    pub async fn run(self, message: ConsumedMessage) -> laravel::Result<()> {
        match self.chain.middlewares.get(self.index).cloned() {
            Some(middleware) => {
                let next = Self {
                    chain: Arc::clone(&self.chain),
                    index: self.index + 1,
                    consumer: self.consumer,
                };
                middleware(message, next).await
            }
            None => (self.chain.handler)(message, self.consumer).await,
        }
    }

    /// The consumer the message came from.
    #[must_use]
    pub const fn consumer(&self) -> &MessageConsumer {
        &self.consumer
    }
}

pub(crate) fn erase_callback<C, F>(callback: C) -> ConsumerCallback
where
    C: Fn(MessageConsumer) -> F + Send + Sync + 'static,
    F: Future<Output = ()> + Send,
{
    let callback = Arc::new(callback);
    Arc::new(move |consumer| {
        let callback = Arc::clone(&callback);
        Box::pin(async move { callback(consumer).await })
    })
}

pub(crate) fn erase_stop_callback<C, F>(callback: C) -> StopCallback
where
    C: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = ()> + Send,
{
    let callback = Arc::new(callback);
    Arc::new(move || {
        let callback = Arc::clone(&callback);
        Box::pin(async move { callback().await })
    })
}
