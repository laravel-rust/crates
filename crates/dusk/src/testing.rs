//! Opening browsers on the application of a test.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use tokio::sync::OnceCell;

use crate::browser::Browser;
use crate::config::DuskConfig;
use crate::error::{Error, Result};
use crate::scope::Scope;
use crate::server::Server;
use crate::window::Window;

/// What Dusk keeps for an application: the server its browsers use, and how many it opened.
/// [`DuskServiceProvider`](crate::DuskServiceProvider) binds it.
#[derive(Debug, Default)]
pub(crate) struct DuskState {
    server: OnceCell<Arc<Server>>,
    opened: AtomicUsize,
}

/// Browsers for a test's [`Application`].
///
/// The first browser serves the application on a port of its own, on the test's runtime, and
/// every browser of the test uses that server. Each browser is a Chrome of its own, with its own
/// cookies, so two browsers can be two users.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_dusk::ProvidesBrowser;
///
/// # async fn test(app: Application) {
/// let browser = app.browser().await;
/// browser.visit("/").assert_see("Laravel").await;
///
/// let [taylor, abigail] = app.browsers().await;
/// # let _ = (taylor, abigail);
/// # }
/// ```
pub trait ProvidesBrowser {
    /// Open a browser on the application.
    ///
    /// # Panics
    ///
    /// Panics when Dusk isn't registered, when Chrome can't be found or doesn't start, or when
    /// the application can't be served.
    fn browser(&self) -> impl Future<Output = Browser> + Send;

    /// Open `N` browsers on the application, each with its own cookies.
    ///
    /// # Panics
    ///
    /// Panics as [`browser`](Self::browser) does.
    fn browsers<const N: usize>(&self) -> impl Future<Output = [Browser; N]> + Send;
}

impl ProvidesBrowser for Application {
    async fn browser(&self) -> Browser {
        match open(self).await {
            Ok(browser) => browser,
            Err(error) => panic!("{error}"),
        }
    }

    async fn browsers<const N: usize>(&self) -> [Browser; N] {
        let mut browsers = Vec::with_capacity(N);
        for _ in 0..N {
            browsers.push(self.browser().await);
        }
        match browsers.try_into() {
            Ok(browsers) => browsers,
            Err(_) => unreachable!("exactly N browsers were opened"),
        }
    }
}

async fn open(app: &Application) -> Result<Browser> {
    let Some(config) = app.config().get::<DuskConfig>().cloned() else {
        return Err(Error::failed(
            "Dusk isn't registered: add DuskServiceProvider to the application's providers.",
        ));
    };
    let state = app.resolve::<DuskState>().await;

    let server = state
        .server
        .get_or_try_init(|| async { Server::start(app, &config).await.map(Arc::new) })
        .await?
        .clone();
    let index = state.opened.fetch_add(1, Ordering::SeqCst);

    let window = Window::launch(app.clone(), Arc::new(config), server, index, test_name()).await?;

    Ok(Browser {
        window: Arc::new(window),
        scope: Scope::default(),
    })
}

/// The running test's name, from its thread, as a file name: `checkout::pays` becomes
/// `checkout_pays`.
fn test_name() -> String {
    let thread = std::thread::current();
    let name = thread
        .name()
        .filter(|name| *name != "main")
        .unwrap_or("test");
    let name: String = name
        .replace("::", "_")
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    let skip = name.chars().count().saturating_sub(140);
    name.chars().skip(skip).collect()
}
