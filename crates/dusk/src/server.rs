//! Serving the application under test on a real port.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{LazyLock, Mutex, PoisonError};

use laravel::Application;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use url::{Host, Url};

use crate::config::{DuskConfig, Ports};
use crate::error::{Error, Result};

/// The ports of a range that this process has handed to a Chrome that is still running, so two
/// browsers never get the same one.
static RESERVED: LazyLock<Mutex<HashSet<u16>>> = LazyLock::new(Mutex::default);

/// The application, served on a port for the browsers of one test.
#[derive(Debug)]
pub(crate) struct Server {
    base_url: Url,
    /// The command-line arguments Chrome needs to reach the server, as names and values.
    chrome_arguments: Vec<(String, String)>,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    task: JoinHandle<()>,
}

impl Server {
    /// Boot the application and serve it.
    pub(crate) async fn start(app: &Application, config: &DuskConfig) -> Result<Self> {
        app.boot()
            .await
            .map_err(|error| Error::Serve(format!("the application failed to boot: {error:#}")))?;

        let listener = bind(&config.host, config.port).await?;
        let address = listener
            .local_addr()
            .map_err(|error| Error::Serve(error.to_string()))?;
        let app_url = &app.config().app.url;
        let (base_url, resolver_rules) = base_url(app_url, &config.host, address.port());
        let mut chrome_arguments = Vec::new();
        if let Some(rules) = resolver_rules {
            chrome_arguments.push(("host-resolver-rules".to_owned(), rules));
        }
        // An `https` APP_URL makes the session cookie `Secure`, which a browser only keeps for a
        // secure origin. The server speaks plain HTTP, so Chrome is told to trust its origin.
        if let Some(origins) = secure_origins(app_url, &base_url) {
            chrome_arguments.push((
                "unsafely-treat-insecure-origin-as-secure".to_owned(),
                origins,
            ));
        }

        let router = app.clone().into_router();
        let (shutdown, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let service = router.into_make_service_with_connect_info::<SocketAddr>();
            let _ = laravel::axum::serve(listener, service)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await;
        });

        Ok(Self {
            base_url,
            chrome_arguments,
            shutdown: Mutex::new(Some(shutdown)),
            task,
        })
    }

    /// The URL that relative paths are visited at, such as `http://localhost:41237`.
    pub(crate) const fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// The command-line arguments Chrome needs to reach the server, as names and values.
    pub(crate) fn chrome_arguments(&self) -> &[(String, String)] {
        &self.chrome_arguments
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(shutdown) = self
            .shutdown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = shutdown.send(());
        }
        self.task.abort();
    }
}

/// Listen on `host`, on any port or on the first free one of `ports`.
async fn bind(host: &str, ports: Ports) -> Result<TcpListener> {
    let Some(candidates) = ports.candidates() else {
        return TcpListener::bind((host, 0))
            .await
            .map_err(|error| Error::Serve(format!("couldn't listen on {host}: {error}")));
    };

    for port in candidates {
        if is_reserved(port) {
            continue;
        }
        match TcpListener::bind((host, port)).await {
            Ok(listener) => return Ok(listener),
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {}
            Err(error) => {
                return Err(Error::Serve(format!(
                    "couldn't listen on {host}:{port}: {error}"
                )));
            }
        }
    }

    Err(Error::Serve(format!(
        "every port of DUSK_PORT={ports} on {host} is in use"
    )))
}

fn is_reserved(port: u16) -> bool {
    RESERVED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&port)
}

/// A free port of `ports` for Chrome's DevTools connection, reserved until
/// [`release`] gives it back. `None` lets Chrome pick its own port, which it does unless
/// `ports` is a range.
pub(crate) fn reserve(ports: Ports) -> Result<Option<u16>> {
    let Ports::Range(first, last) = ports else {
        return Ok(None);
    };

    let mut reserved = RESERVED.lock().unwrap_or_else(PoisonError::into_inner);
    for port in first..=last {
        if reserved.contains(&port) {
            continue;
        }
        // Chrome listens on the loopback address, so a port that is free there is one it can take.
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            reserved.insert(port);
            return Ok(Some(port));
        }
    }

    Err(Error::Launch(format!(
        "every port of DUSK_PORT={ports} is in use, and Chrome needs one of them for its DevTools connection"
    )))
}

/// Give back a port that [`reserve`] handed out.
pub(crate) fn release(port: u16) {
    RESERVED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&port);
}

/// The URL the browser opens the application at, and the rules that send its host to the
/// server.
///
/// The browser uses `APP_URL`'s host, so domain routes, cookies and the links the application
/// builds work as they do when the application is served. Chrome is told that the host, and
/// its subdomains, are the server's address. When `APP_URL` has no host name, the browser uses
/// the server's address.
fn base_url(app_url: &str, bind_host: &str, port: u16) -> (Url, Option<String>) {
    let target = match bind_host {
        "" | "0.0.0.0" => "127.0.0.1".to_owned(),
        "::" | "[::]" => "[::1]".to_owned(),
        host if host.contains(':') && !host.starts_with('[') => format!("[{host}]"),
        host => host.to_owned(),
    };

    let domain = Url::parse(app_url)
        .ok()
        .and_then(|url| match url.host() {
            Some(Host::Domain(domain)) => Some(domain.to_ascii_lowercase()),
            _ => None,
        })
        .filter(|domain| !domain.is_empty());

    let (host, rules) = match domain {
        Some(domain) if domain != target => {
            let rules = format!("MAP {domain} {target}, MAP *.{domain} {target}");
            (domain, Some(rules))
        }
        _ => (target, None),
    };

    let url = Url::parse(&format!("http://{host}:{port}")).unwrap_or_else(|_| {
        Url::parse(&format!("http://127.0.0.1:{port}")).expect("a loopback URL is valid")
    });

    (url, rules)
}

/// The origins Chrome should count as secure: the server's, and its subdomains', when
/// `APP_URL` is `https` and the browser uses a host name other than `localhost`, which Chrome
/// trusts already.
fn secure_origins(app_url: &str, base_url: &Url) -> Option<String> {
    let secure = Url::parse(app_url).is_ok_and(|url| url.scheme() == "https");
    let Some(Host::Domain(host)) = base_url.host() else {
        return None;
    };
    if !secure || host == "localhost" {
        return None;
    }
    let port = base_url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();

    Some(format!("http://{host}{port},http://*.{host}{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_uses_the_host_of_app_url() {
        let (url, rules) = base_url("https://shop.test", "127.0.0.1", 8881);

        assert_eq!(url.as_str(), "http://shop.test:8881/");
        assert_eq!(
            rules.as_deref(),
            Some("MAP shop.test 127.0.0.1, MAP *.shop.test 127.0.0.1")
        );
    }

    #[test]
    fn localhost_is_sent_to_the_server_too() {
        let (url, rules) = base_url("http://localhost:8000", "127.0.0.1", 8881);

        assert_eq!(url.as_str(), "http://localhost:8881/");
        assert_eq!(
            rules.as_deref(),
            Some("MAP localhost 127.0.0.1, MAP *.localhost 127.0.0.1")
        );
    }

    #[test]
    fn an_address_in_app_url_is_replaced_by_the_servers() {
        let (url, rules) = base_url("http://10.0.0.5", "0.0.0.0", 8881);

        assert_eq!(url.as_str(), "http://127.0.0.1:8881/");
        assert_eq!(rules, None);
    }

    #[test]
    fn without_app_url_the_browser_uses_the_servers_address() {
        let (url, rules) = base_url("", "127.0.0.1", 8881);

        assert_eq!(url.as_str(), "http://127.0.0.1:8881/");
        assert_eq!(rules, None);
    }

    #[test]
    fn an_https_app_url_makes_chrome_trust_the_servers_origin() {
        let (url, _) = base_url("https://shop.test", "127.0.0.1", 8881);

        assert_eq!(
            secure_origins("https://shop.test", &url).as_deref(),
            Some("http://shop.test:8881,http://*.shop.test:8881")
        );
        assert_eq!(secure_origins("http://shop.test", &url), None);
        let (localhost, _) = base_url("https://localhost", "127.0.0.1", 8881);
        assert_eq!(secure_origins("https://localhost", &localhost), None);
    }

    #[test]
    fn ranges_hand_out_each_port_once() {
        let first = reserve(Ports::Range(8886, 8887)).unwrap();
        let second = reserve(Ports::Range(8886, 8887)).unwrap();

        assert_ne!(first, second);
        release(first.unwrap());
        release(second.unwrap());
        assert_eq!(reserve(Ports::Any).unwrap(), None);
    }
}
