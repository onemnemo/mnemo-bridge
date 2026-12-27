use std::fmt;
use std::time::Duration;

use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport as Connection};
use ureq::{Agent, Error as WebError};

/// Larger than any page of API results or any image Mnemo or Notion accepts.
const MAX_BODY_BYTES: u64 = 256 * 1024 * 1024;

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Option<&'a [u8]>,
}

#[derive(Default)]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub retry_after: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub enum Failure {
    /// The request never left this machine, so even a write is safe to send again.
    NotSent(String),
    /// The server may have received it.
    NoAnswer(String),
}

/// The one seam between the client and the network. Tests script it.
pub trait Transport: Send + Sync {
    fn send(&self, request: &Request) -> Result<Response, Failure>;

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Marks a failure from before there was a connection. Once a request is on its way the same system
/// errors can come back, so the kind of error alone doesn't tell the two apart.
#[derive(Debug)]
struct NeverConnected(String);

impl fmt::Display for NeverConnected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NeverConnected {}

fn never_connected(error: WebError) -> WebError {
    WebError::Other(Box::new(NeverConnected(error.to_string())))
}

#[derive(Debug, Default)]
struct Lookup(DefaultResolver);

impl Resolver for Lookup {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, WebError> {
        self.0.resolve(uri, config, timeout).map_err(never_connected)
    }
}

#[derive(Debug, Default)]
struct Connect(DefaultConnector);

impl Connector for Connect {
    type Out = Box<dyn Connection>;

    fn connect(&self, details: &ConnectionDetails, chained: Option<()>) -> Result<Option<Self::Out>, WebError> {
        self.0.connect(details, chained).map_err(never_connected)
    }
}

pub struct Web(Agent);

impl Web {
    pub fn new(timeout: Duration) -> Self {
        let config = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(timeout))
            .timeout_recv_response(Some(timeout))
            .timeout_recv_body(Some(timeout * 5))
            .user_agent(concat!("mnemo-bridge/", env!("CARGO_PKG_VERSION")))
            .build();
        Self(Agent::with_parts(config, Connect::default(), Lookup::default()))
    }
}

impl Transport for Web {
    fn send(&self, request: &Request) -> Result<Response, Failure> {
        let mut builder = ureq::http::Request::builder().method(request.method).uri(request.url);
        for (name, value) in request.headers {
            builder = builder.header(*name, *value);
        }
        let sent = match request.body {
            Some(body) => builder.body(body).map(|r| self.0.run(r)),
            None => builder.body(()).map(|r| self.0.run(r)),
        };
        let mut response = sent.map_err(|e| Failure::NotSent(e.to_string()))?.map_err(failure)?;
        let header = |name: &str| {
            response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
        };
        Ok(Response {
            status: response.status().as_u16(),
            content_type: header("content-type").unwrap_or_default(),
            retry_after: header("retry-after"),
            body: response.body_mut().with_config().limit(MAX_BODY_BYTES).read_to_vec().map_err(failure)?,
        })
    }
}

fn failure(error: WebError) -> Failure {
    let text = error.to_string();
    let unsent = match &error {
        WebError::BadUri(_) => true,
        WebError::Other(inner) => inner.is::<NeverConnected>(),
        _ => false,
    };
    if unsent { Failure::NotSent(text) } else { Failure::NoAnswer(text) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn post(url: &str) -> Failure {
        let request = Request { method: "POST", url, headers: &[], body: Some(b"{}") };
        Web::new(Duration::from_secs(5)).send(&request).map(|response| response.status).unwrap_err()
    }

    #[test]
    fn a_name_that_cannot_be_looked_up_was_not_sent() {
        assert!(matches!(post("http://nowhere.invalid/"), Failure::NotSent(_)));
    }

    #[test]
    fn a_refused_connection_was_not_sent() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(matches!(post(&format!("http://127.0.0.1:{port}/")), Failure::NotSent(_)));
    }

    #[test]
    fn a_connection_that_drops_may_have_been_received() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || drop(listener.accept()));
        assert!(matches!(post(&url), Failure::NoAnswer(_)));
        server.join().unwrap();
    }
}
