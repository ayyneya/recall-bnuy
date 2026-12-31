//! The one outside call: an https GET, behind a trait so the tests answer for the server.
//!
//! Swift asks through one ephemeral URLSession (CareerProfile.request): nothing cached or remembered between asks,
//! the program's name as User-Agent, 15 or 30 seconds at most, and never following a redirect from https down to
//! http, since the BattleTag is in the address.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What the server answered, whatever its status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// As the server sent them: read through `header`, which doesn't mind their capitals.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// The first header of that name ("Retry-After", "Age"), whatever its capitals.
    pub fn header(&self, name: &str) -> Option<&str> {
        let named = |(key, _): &&(String, String)| key.eq_ignore_ascii_case(name);
        self.headers.iter().find(named).map(|(_, value)| &**value)
    }
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// The address is neither https nor on this computer: never asked.
    Refused,
    /// More than any real answer holds: let go.
    TooLarge,
    /// No answer at all: offline, the server down or too slow, a certificate that isn't right.
    NoAnswer(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchError::Refused => f.write_str("not an https address"),
            FetchError::TooLarge => f.write_str("the answer is too large"),
            FetchError::NoAnswer(why) => write!(f, "no answer: {why}"),
        }
    }
}

impl std::error::Error for FetchError {}

/// One GET, waited for: the answer whatever its status, within `timeout` in all.
pub trait Fetch: Send + Sync {
    fn get(&self, url: &str, timeout: Duration) -> Result<Response, FetchError>;

    /// Nothing more is asked for a while (a look at the profile is over): what was kept open for the next ask can
    /// be let go. Most keep nothing.
    fn rest(&self) {}
}

/// A function answers too (the tests' server).
impl<F> Fetch for F
where
    F: Fn(&str, Duration) -> Result<Response, FetchError> + Send + Sync,
{
    fn get(&self, url: &str, timeout: Duration) -> Result<Response, FetchError> {
        self(url, timeout)
    }
}

/// A way out made at the first ask and let go at `rest`. The asks of one look share it, and so its connection;
/// between looks, which are ten minutes apart at least, nothing of it is held: no connection too old to use again,
/// none of its buffers.
pub struct UntilRest<F> {
    make: fn() -> F,
    made: Mutex<Option<Arc<F>>>,
}

impl<F> UntilRest<F> {
    pub fn new(make: fn() -> F) -> Self {
        Self {
            make,
            made: Mutex::new(None),
        }
    }

    /// An ask that stopped in the middle leaves what was made as it was: still good to use.
    fn made(&self) -> MutexGuard<'_, Option<Arc<F>>> {
        self.made.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<F: Fetch> Fetch for UntilRest<F> {
    fn get(&self, url: &str, timeout: Duration) -> Result<Response, FetchError> {
        // Held by the ask itself, not under the lock: a `rest` meanwhile lets go once the answer is in.
        let way = Arc::clone(self.made().get_or_insert_with(|| Arc::new((self.make)())));
        way.get(url, timeout)
    }

    fn rest(&self) {
        let made = self.made().take();
        drop(made);
    }
}

/// How the program names itself to the server.
pub const USER_AGENT: &str = concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"));
/// The most an answer may hold. A whole profile is a megabyte or two.
pub const LARGEST_ANSWER: u64 = 8 * 1024 * 1024;
/// The redirects followed for one ask.
pub const MOST_REDIRECTS: usize = 10;

/// This computer, as an address names it.
pub const THIS_COMPUTER: [&str; 3] = ["localhost", "127.0.0.1", "::1"];

/// An http or https address in parts: "https", "example.com" (or "::1", without its brackets), "8000", and what
/// follows from the first "/", "?" or "#".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts<'a> {
    pub scheme: &'a str,
    pub host: &'a str,
    pub port: Option<&'a str>,
    pub rest: &'a str,
}

/// Swift: URL(string:) takes far more (other schemes, a name and password, international names, odd characters it
/// escapes itself). Here an address is plain or it is none: "http://" or "https://", a host in ASCII, a port in
/// digits, and only visible ASCII after.
pub fn parts(link: &str) -> Option<Parts<'_>> {
    let (scheme, after) = link.split_once("://")?;
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (authority, rest) = after.split_at(end);
    let (host, port) = match authority.strip_prefix('[') {
        Some(numbered) => {
            let (host, port) = numbered.split_once(']')?;
            let numbers = |b: u8| b.is_ascii_hexdigit() || b == b':' || b == b'.';
            if !host.bytes().all(numbers) {
                return None;
            }
            match port.strip_prefix(':') {
                Some(port) => (host, Some(port)),
                None if port.is_empty() => (host, None),
                None => return None,
            }
        }
        None => {
            let (host, port) = match authority.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            };
            let named = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_');
            if !host.bytes().all(named) {
                return None;
            }
            (host, port)
        }
    };
    let port = port.filter(|port| !port.is_empty());
    let port_right = port.is_none_or(|port| port.bytes().all(|b| b.is_ascii_digit()));
    let fits = !host.is_empty() && port_right && rest.bytes().all(|b| b.is_ascii_graphic());
    fits.then_some(Parts {
        scheme,
        host,
        port,
        rest,
    })
}

/// Whether what is asked there travels encrypted, or not at all: https, or http on this computer only.
pub fn travels_safely(link: &str) -> bool {
    parts(link).is_some_and(|parts| stays_private(&parts))
}

fn stays_private(parts: &Parts<'_>) -> bool {
    parts.scheme == "https" || THIS_COMPUTER.contains(&parts.host)
}

/// Where a redirect is followed to; none when the answer isn't one, or leads where the ask may not go. The answer
/// itself is then the answer, as URLSession gives it when its delegate refuses.
/// Swift: an ask that began on https never goes to http; one that began on http (this computer's) goes anywhere.
/// Here every step is to https, or stays on this computer.
pub fn redirect(from: &str, status: u16, location: Option<&str>) -> Option<String> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let asked = parts(from)?;
    let next = resolved(from, &asked, location?)?;
    let leads = parts(&next)?;
    let allowed = leads.scheme == "https" || (asked.scheme == "http" && stays_private(&leads));
    allowed.then_some(next)
}

/// A Location header as a whole address: it may be one, or only a path from the address that answered.
fn resolved(from: &str, asked: &Parts<'_>, location: &str) -> Option<String> {
    let location = location.trim();
    let location = location.split_once('#').map_or(location, |(link, _)| link);
    let origin = &from[..from.len() - asked.rest.len()];
    let other_scheme = |link: &str| {
        let first = link.split(['/', '?']).next().unwrap_or_default();
        first.contains(':')
    };
    Some(
        if location.starts_with("https://") || location.starts_with("http://") {
            location.to_string()
        } else if location.starts_with("//") {
            format!("{}:{location}", asked.scheme)
        } else if location.starts_with('/') {
            format!("{origin}{location}")
        } else if location.is_empty() || other_scheme(location) {
            return None;
        } else {
            let path = asked.rest.split(['?', '#']).next().unwrap_or_default();
            let folder = path.rfind('/').map_or("", |slash| &path[..slash]);
            format!("{origin}{folder}/{location}")
        },
    )
}

#[cfg(feature = "net")]
pub use real::Https;

#[cfg(feature = "net")]
mod real {
    use super::*;
    use std::time::Instant;
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

    /// The real thing: rustls with ring, no cookies, no cache. Kept for one look (`UntilRest`), whose asks share
    /// a connection.
    // Swift: URLSession also asks through the proxy of System Settings. Here a proxy is taken from the environment
    // alone (HTTPS_PROXY, ALL_PROXY, NO_PROXY: ureq's own way); the system's setting isn't read yet.
    pub struct Https {
        agent: ureq::Agent,
    }

    /// Whose word a server's certificate is taken on. On a Mac and on Windows the system's, as Swift's URLSession
    /// has it: a root only that computer knows (a company's or a school's, an antivirus that reads https) is then
    /// trusted here as there. Elsewhere the roots built into the program, so no certificates need be installed.
    pub(super) fn trusted() -> RootCerts {
        if cfg!(any(target_os = "macos", windows)) {
            RootCerts::PlatformVerifier
        } else {
            RootCerts::WebPki
        }
    }

    impl Https {
        pub fn new() -> Self {
            Self::trusting(trusted())
        }

        pub(super) fn trusting(roots: RootCerts) -> Self {
            // The provider is given to this agent alone: nothing is installed for the whole process. rustls marks
            // ring as deprecated for having no post-quantum key exchange; it is kept because it builds with a C
            // compiler alone, on all three systems.
            #[allow(deprecated)]
            let ring = Arc::new(rustls::crypto::ring::default_provider());
            let tls = TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .root_certs(roots)
                .unversioned_rustls_crypto_provider(ring)
                .build();
            let config = ureq::Agent::config_builder()
                .tls_config(tls)
                .user_agent(USER_AGENT)
                // Redirects are followed here, one at a time, so each is checked first.
                .max_redirects(0)
                .http_status_as_error(false)
                .max_idle_connections(2)
                .max_idle_connections_per_host(1)
                .build();
            Self {
                agent: config.new_agent(),
            }
        }

        fn ask(
            &self,
            link: &str,
            left: Duration,
        ) -> Result<ureq::http::Response<ureq::Body>, FetchError> {
            let asked = parts(link)
                .filter(stays_private)
                .ok_or(FetchError::Refused)?;
            // Swift: `timeoutInterval` is the longest silence; here it is the whole ask, redirects and body too.
            let request = self.agent.get(link).config().timeout_global(Some(left));
            // This computer is never asked through a proxy.
            let request = if THIS_COMPUTER.contains(&asked.host) {
                request.proxy(None)
            } else {
                request
            };
            request.build().call().map_err(no_answer)
        }
    }

    impl Default for Https {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Fetch for Https {
        fn get(&self, url: &str, timeout: Duration) -> Result<Response, FetchError> {
            let started = Instant::now();
            let mut link = url.to_string();
            for _ in 0..=MOST_REDIRECTS {
                let left = timeout.saturating_sub(started.elapsed());
                if left.is_zero() {
                    return Err(FetchError::NoAnswer("timeout".into()));
                }
                let mut answer = self.ask(&link, left)?;
                let status = answer.status().as_u16();
                let location = answer.headers().get("location");
                let location = location.and_then(|value| value.to_str().ok());
                if let Some(next) = redirect(&link, status, location) {
                    link = next;
                    continue;
                }
                let read = answer.body_mut().with_config().limit(LARGEST_ANSWER);
                let body = read.read_to_vec().map_err(no_answer)?;
                let said = answer.headers().iter().filter_map(|(name, value)| {
                    Some((name.as_str().to_string(), value.to_str().ok()?.to_string()))
                });
                let headers = said.collect();
                return Ok(Response {
                    status,
                    headers,
                    body,
                });
            }
            Err(FetchError::NoAnswer("too many redirects".into()))
        }
    }

    fn no_answer(error: ureq::Error) -> FetchError {
        match error {
            ureq::Error::BodyExceedsLimit(_) => FetchError::TooLarge,
            other => FetchError::NoAnswer(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_whatever_their_capitals() {
        let answer = Response::new(503, "")
            .with_header("Retry-After", "3600")
            .with_header("retry-after", "5");
        assert_eq!(answer.header("retry-after"), Some("3600"));
        assert_eq!(answer.header("RETRY-AFTER"), Some("3600"));
        assert_eq!(answer.header("Age"), None);
        assert_eq!((answer.status, answer.body.len()), (503, 0));
    }

    #[test]
    fn a_function_answers_for_the_server() {
        let server = |url: &str, timeout: Duration| {
            if url.ends_with("/down") {
                return Err(FetchError::NoAnswer("offline".into()));
            }
            Ok(Response::new(
                200,
                format!("{url} in {}", timeout.as_secs()),
            ))
        };
        let fetch: &dyn Fetch = &server;
        let answer = fetch.get("https://x/heroes", Duration::from_secs(30));
        assert_eq!(answer.unwrap().body, b"https://x/heroes in 30");
        let none = fetch.get("https://x/down", Duration::from_secs(15));
        assert_eq!(none, Err(FetchError::NoAnswer("offline".into())));
        assert_eq!(none.unwrap_err().to_string(), "no answer: offline");
    }

    #[test]
    fn made_at_the_first_ask_and_let_go_at_rest() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static MADE: AtomicUsize = AtomicUsize::new(0);
        static GONE: AtomicUsize = AtomicUsize::new(0);
        /// Answers with which one it is, and what was asked.
        struct Way(usize);
        impl Fetch for Way {
            fn get(&self, url: &str, _: Duration) -> Result<Response, FetchError> {
                Ok(Response::new(200, format!("{} {url}", self.0)))
            }
        }
        impl Drop for Way {
            fn drop(&mut self) {
                GONE.fetch_add(1, Ordering::SeqCst);
            }
        }
        fn make() -> Way {
            Way(MADE.fetch_add(1, Ordering::SeqCst) + 1)
        }
        let counts = || (MADE.load(Ordering::SeqCst), GONE.load(Ordering::SeqCst));
        let kept = UntilRest::new(make);
        let ask = |url: &str| kept.get(url, Duration::from_secs(15)).unwrap().body;
        // Nothing is made before something is asked, and a rest with nothing made is nothing.
        kept.rest();
        assert_eq!(counts(), (0, 0));
        // One look's asks share the one made at its first.
        assert_eq!(ask("https://x/summary"), b"1 https://x/summary");
        assert_eq!(ask("https://x/heroes"), b"1 https://x/heroes");
        assert_eq!(ask("https://x/players"), b"1 https://x/players");
        assert_eq!(counts(), (1, 0));
        // The look over: let go, once. The next look's first ask makes another.
        kept.rest();
        kept.rest();
        assert_eq!(counts(), (1, 1));
        assert_eq!(ask("https://x/summary"), b"2 https://x/summary");
        assert_eq!(counts(), (2, 1));
        drop(kept);
        assert_eq!(counts(), (2, 2));
        // A function that answers for the server keeps nothing: its rest is nothing, and it answers on.
        let server = |url: &str, _: Duration| Ok(Response::new(200, url));
        let fetch: &dyn Fetch = &server;
        fetch.rest();
        let again = fetch.get("https://x/heroes", Duration::from_secs(30));
        assert_eq!(again.unwrap().body, b"https://x/heroes");
    }

    #[test]
    fn an_address_in_parts() {
        let read = |link| parts(link).map(|p| (p.scheme, p.host, p.port, p.rest));
        assert_eq!(
            read("https://overfast-api.tekrop.fr"),
            Some(("https", "overfast-api.tekrop.fr", None, ""))
        );
        assert_eq!(
            read("http://localhost:8000/players?name=Twin"),
            Some(("http", "localhost", Some("8000"), "/players?name=Twin"))
        );
        assert_eq!(
            read("http://[::1]:8080/"),
            Some(("http", "::1", Some("8080"), "/"))
        );
        assert_eq!(read("http://[::1]"), Some(("http", "::1", None, "")));
        assert_eq!(read("https://x:/a#b"), Some(("https", "x", None, "/a#b")));
        for bad in [
            "",
            "https://",
            "https:///path",
            "https://:8000",
            "ftp://x",
            "HTTPS://x",
            "overfast.example.com",
            "https:x",
            "https://user:secret@x/",
            "https://x:80a/",
            "https://x/a b",
            "https://x/a\nb",
            "https://exämple.com",
            "http://[::1",
            "http://[::1]8080",
            "http://[local]/",
        ] {
            assert_eq!(parts(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_https_or_this_computer() {
        for safe in [
            "https://overfast-api.tekrop.fr/players/Player-1234/summary",
            "http://localhost:8000/heroes",
            "http://127.0.0.1/heroes",
            "http://[::1]:8000/heroes",
        ] {
            assert!(travels_safely(safe), "{safe}");
        }
        for open in [
            "http://overfast.example.com/heroes",
            "http://localhost.example.com/",
            "http://127.0.0.2/",
            "ftp://localhost/",
            "localhost:8000",
        ] {
            assert!(!travels_safely(open), "{open}");
        }
    }

    #[test]
    fn a_redirect_never_leads_down_to_http() {
        let from = "https://overfast.example.com/api/players/Player-1234/summary?x=1";
        let to = |location| redirect(from, 302, Some(location));
        assert_eq!(
            to("https://other.example.com/a").as_deref(),
            Some("https://other.example.com/a")
        );
        assert_eq!(
            to("//other.example.com/a").as_deref(),
            Some("https://other.example.com/a")
        );
        assert_eq!(
            to("/v2/heroes").as_deref(),
            Some("https://overfast.example.com/v2/heroes")
        );
        assert_eq!(
            to("summary2#top").as_deref(),
            Some("https://overfast.example.com/api/players/Player-1234/summary2")
        );
        // Down to http, even on this computer, or to nowhere: not followed.
        for refused in [
            "http://overfast.example.com/api/players/Player-1234/summary",
            "http://localhost/players/Player-1234/summary",
            "ftp://x/a",
            "mailto:someone",
            "https://",
            "",
            "/a b",
        ] {
            assert_eq!(to(refused), None, "{refused}");
        }
        assert_eq!(
            to("/login?next=https://x/a").as_deref(),
            Some("https://overfast.example.com/login?next=https://x/a")
        );
        assert_eq!(redirect(from, 302, None), None);
        for status in [200, 300, 304, 404] {
            assert_eq!(redirect(from, status, Some("/v2/heroes")), None, "{status}");
        }
        for status in [301, 303, 307, 308] {
            assert!(
                redirect(from, status, Some("/v2/heroes")).is_some(),
                "{status}"
            );
        }
        // From this computer: to https anywhere, or on within this computer, never to another in the open.
        let home = "http://localhost:8000/players/Player-1234";
        let to = |location| redirect(home, 307, Some(location));
        assert_eq!(
            to("/v2/players/Player-1234").as_deref(),
            Some("http://localhost:8000/v2/players/Player-1234")
        );
        assert_eq!(
            to("http://127.0.0.1:9000/a").as_deref(),
            Some("http://127.0.0.1:9000/a")
        );
        assert_eq!(
            to("https://overfast.example.com/a").as_deref(),
            Some("https://overfast.example.com/a")
        );
        assert_eq!(to("http://overfast.example.com/a"), None);
        assert_eq!(
            redirect("http://localhost", 302, Some("heroes")).as_deref(),
            Some("http://localhost/heroes")
        );
    }

    #[test]
    fn named_as_the_program() {
        assert_eq!(
            USER_AGENT,
            format!("ow-presence/{}", env!("CARGO_PKG_VERSION"))
        );
    }
}

/// The real asker against a server on this computer (no outside network): one thread, one answer per connection.
#[cfg(all(test, feature = "net"))]
mod real_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{channel, Receiver};
    use std::thread;
    use ureq::tls::RootCerts;

    /// Answers each request with what `answer` makes of its first line, and tells what was asked (the request's
    /// head, in small letters).
    fn serve(answer: impl Fn(&str) -> Vec<u8> + Send + 'static) -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (told, asked) = channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let Some(head) = head(&stream) else { continue };
                let first = head.lines().next().unwrap_or_default().to_string();
                if told.send(head).is_err() {
                    return;
                }
                let _ = (&stream).write_all(&answer(&first));
            }
        });
        (base, asked)
    }
    fn head(stream: &TcpStream) -> Option<String> {
        let mut head = String::new();
        let mut lines = BufReader::new(stream);
        loop {
            let mut line = String::new();
            if lines.read_line(&mut line).ok()? == 0 || line == "\r\n" {
                return (!head.is_empty()).then_some(head);
            }
            head.push_str(&line.to_ascii_lowercase());
        }
    }
    fn answer(status: &str, headers: &str, body: &str) -> Vec<u8> {
        let length = body.len();
        format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n{headers}\r\n{body}")
            .into_bytes()
    }
    const WAIT: Duration = Duration::from_secs(20);

    #[test]
    fn asks_as_the_program_and_answers_whatever_the_status() {
        let (base, asked) = serve(|first| match first {
            "get /players/player-1234/summary http/1.1" => answer("200 OK", "Age: 600\r\n", "{}"),
            "get /busy http/1.1" => answer("503 Service Unavailable", "Retry-After: 120\r\n", ""),
            _ => answer("404 Not Found", "", r#"{"error":"Player not found"}"#),
        });
        let https = Https::new();
        let found = https
            .get(&format!("{base}/players/Player-1234/summary"), WAIT)
            .unwrap();
        assert_eq!((found.status, found.body.as_slice()), (200, &b"{}"[..]));
        assert_eq!(found.header("age"), Some("600"));
        let head = asked.recv().unwrap();
        assert!(
            head.contains(&format!("user-agent: {USER_AGENT}\r\n")),
            "{head}"
        );
        assert!(
            !head.contains("cookie") && !head.contains("authorization"),
            "{head}"
        );
        let busy = https.get(&format!("{base}/busy"), WAIT).unwrap();
        assert_eq!(
            (busy.status, busy.header("Retry-After")),
            (503, Some("120"))
        );
        let missing = https
            .get(&format!("{base}/players/Typo-1234/summary"), WAIT)
            .unwrap();
        assert_eq!(missing.status, 404);
        assert_eq!(missing.body, br#"{"error":"Player not found"}"#);
    }

    /// A server on this computer that keeps each connection open for as long as the asker does, and tells what
    /// happens: a connection opened, something asked on it, the connection closed from the other end.
    fn serve_keeping_open() -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (told, heard) = channel();
        thread::spawn(move || {
            for (number, stream) in listener.incoming().enumerate() {
                let Ok(stream) = stream else { return };
                let number = number + 1;
                if told.send(format!("opened {number}")).is_err() {
                    return;
                }
                while let Some(head) = head(&stream) {
                    let first = head.lines().next().unwrap_or_default().to_string();
                    let body = format!("connection {number}");
                    let length = body.len();
                    let answer =
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{body}");
                    if told.send(first).is_err() || (&stream).write_all(answer.as_bytes()).is_err()
                    {
                        return;
                    }
                }
                if told.send(format!("closed {number}")).is_err() {
                    return;
                }
            }
        });
        (base, heard)
    }

    #[test]
    fn one_looks_asks_share_a_connection_which_rest_lets_go() {
        let (base, heard) = serve_keeping_open();
        let next = || heard.recv_timeout(WAIT).expect("the server's word");
        let https = UntilRest::new(Https::new);
        let ask = |path: &str| {
            let answer = https.get(&format!("{base}{path}"), WAIT).unwrap();
            (answer.status, String::from_utf8(answer.body).unwrap())
        };
        // A look: its three asks on one connection.
        for path in [
            "/players/player-1234/summary",
            "/heroes",
            "/players/player-1234",
        ] {
            assert_eq!(ask(path), (200, "connection 1".to_string()));
        }
        assert_eq!(next(), "opened 1");
        assert_eq!(next(), "get /players/player-1234/summary http/1.1");
        assert_eq!(next(), "get /heroes http/1.1");
        assert_eq!(next(), "get /players/player-1234 http/1.1");
        assert!(
            heard.try_recv().is_err(),
            "kept open while the look goes on"
        );
        // The look over: the connection is closed at once, not held until whenever the next look is.
        https.rest();
        assert_eq!(next(), "closed 1");
        // The next look opens its own.
        assert_eq!(
            ask("/players/player-1234/summary"),
            (200, "connection 2".to_string())
        );
        assert_eq!(next(), "opened 2");
        assert_eq!(next(), "get /players/player-1234/summary http/1.1");
        https.rest();
        https.rest();
        assert_eq!(next(), "closed 2");
        assert!(heard.try_recv().is_err());
    }

    #[test]
    fn follows_a_redirect_only_where_it_may() {
        let (base, asked) = serve(|first| match first {
            "get /old http/1.1" => answer("301 Moved Permanently", "Location: /new\r\n", ""),
            "get /new http/1.1" => answer("200 OK", "", "here"),
            "get /out http/1.1" => answer(
                "302 Found",
                "Location: http://overfast.example.com/players/Player-1234\r\n",
                "moved",
            ),
            _ => answer("302 Found", "Location: /round\r\n", ""),
        });
        let https = Https::new();
        let moved = https.get(&format!("{base}/old"), WAIT).unwrap();
        assert_eq!((moved.status, moved.body.as_slice()), (200, &b"here"[..]));
        // To another computer in the open: not followed, and the redirect itself is the answer.
        let out = https.get(&format!("{base}/out"), WAIT).unwrap();
        assert_eq!((out.status, out.body.as_slice()), (302, &b"moved"[..]));
        let round = https.get(&format!("{base}/round"), WAIT);
        assert_eq!(
            round,
            Err(FetchError::NoAnswer("too many redirects".into()))
        );
        // Two asks for the first, one for the second, and the last went round until it was let go.
        for _ in 0..3 + MOST_REDIRECTS + 1 {
            asked.recv_timeout(WAIT).unwrap();
        }
        assert!(asked.try_recv().is_err());
    }

    #[test]
    fn an_answer_too_large_or_none_at_all() {
        let (base, _asked) = serve(|first| match first {
            "get /large http/1.1" => {
                let length = LARGEST_ANSWER + 1;
                let mut large =
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n").into_bytes();
                large.resize(large.len() + length as usize, b' ');
                large
            }
            _ => b"not http at all\r\n\r\n".to_vec(),
        });
        let https = Https::new();
        assert_eq!(
            https.get(&format!("{base}/large"), WAIT),
            Err(FetchError::TooLarge)
        );
        assert!(matches!(
            https.get(&format!("{base}/odd"), WAIT),
            Err(FetchError::NoAnswer(_))
        ));
        // No time left, or an address that would travel in the open: no answer, or never asked.
        let late = https.get(&format!("{base}/heroes"), Duration::ZERO);
        assert_eq!(late, Err(FetchError::NoAnswer("timeout".into())));
        for open in [
            "http://overfast.example.com/heroes",
            "ftp://127.0.0.1/heroes",
            "heroes",
        ] {
            assert_eq!(https.get(open, WAIT), Err(FetchError::Refused), "{open}");
        }
    }

    #[test]
    fn https_speaks_in_code_from_its_first_word() {
        // A server on this computer that isn't https: the ask ends at the handshake, the address never said.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (told, heard) = channel();
        thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut said = [0u8; 2048];
            let count = stream.read(&mut said).unwrap_or(0);
            let _ = told.send(said[..count].to_vec());
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        });
        let url = format!("https://127.0.0.1:{port}/players/Player-1234/summary");
        let answer = Https::new().get(&url, WAIT);
        assert!(matches!(answer, Err(FetchError::NoAnswer(_))), "{answer:?}");
        let said = heard.recv_timeout(WAIT).unwrap();
        assert_eq!(said.first(), Some(&0x16), "a TLS handshake");
        assert!(!said.windows(6).any(|part| part == b"Player"));
    }

    /// A TLS server on this computer, with the certificate of tests/data/tls (signed by root.der there, which no
    /// system knows). Answers every ask with "hello". Its address.
    fn serve_tls() -> String {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        let certificate = include_bytes!("../tests/data/tls/server.der");
        let key = include_bytes!("../tests/data/tls/server-key.der");
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
        #[allow(deprecated)]
        let ring = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(ring)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(certificate.to_vec())], key)
            .unwrap();
        let config = std::sync::Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let Ok(mut session) = rustls::ServerConnection::new(config.clone()) else {
                    return;
                };
                let mut tls = rustls::Stream::new(&mut session, &mut stream);
                // Whoever doesn't trust the certificate hangs up before asking: on to the next.
                let (mut asked, mut part) = (Vec::new(), [0u8; 1024]);
                while !asked.windows(4).any(|end| end == b"\r\n\r\n") {
                    match tls.read(&mut part) {
                        Ok(count) if count > 0 => asked.extend(&part[..count]),
                        _ => break,
                    }
                }
                if asked.starts_with(b"GET ") {
                    let _ = tls.write_all(&answer("200 OK", "", "hello"));
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                }
            }
        });
        format!("https://127.0.0.1:{port}/hello")
    }

    /// A certificate as text, the way a file of trusted roots holds it.
    #[cfg(target_os = "linux")]
    fn pem(certificate: &[u8]) -> String {
        const LETTERS: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = String::from("-----BEGIN CERTIFICATE-----\n");
        for (at, three) in certificate.chunks(3).enumerate() {
            let bits = three
                .iter()
                .fold(0, |bits, byte| bits << 8 | usize::from(*byte));
            let bits = bits << (8 * (3 - three.len()));
            for sixth in 0..4 {
                let letter = LETTERS[(bits >> (18 - 6 * sixth)) & 63] as char;
                text.push(if sixth <= three.len() { letter } else { '=' });
            }
            if at % 16 == 15 {
                text.push('\n');
            }
        }
        text + "\n-----END CERTIFICATE-----\n"
    }

    #[test]
    fn whose_certificates_are_trusted() {
        // The system's on a Mac and on Windows, as URLSession trusts the Keychain; the bundled roots elsewhere.
        let system = cfg!(any(target_os = "macos", windows));
        assert_eq!(
            matches!(real::trusted(), RootCerts::PlatformVerifier),
            system
        );
        assert_eq!(matches!(real::trusted(), RootCerts::WebPki), !system);
    }

    /// A certificate nobody vouches for gets no answer: from the bundled roots anywhere, and from `Https::new`,
    /// which on a Mac and on Windows asks the system.
    #[test]
    fn a_certificate_nobody_vouches_for_is_refused() {
        let url = serve_tls();
        for https in [Https::new(), Https::trusting(RootCerts::WebPki)] {
            let answer = https.get(&url, WAIT);
            assert!(matches!(answer, Err(FetchError::NoAnswer(_))), "{answer:?}");
        }
    }

    /// The system's certificates with ring, the way a Mac and Windows are asked. Linux never asks so by itself, but
    /// only here can the tests say what the system trusts: through SSL_CERT_FILE. That is the whole process's, so
    /// each case runs this test again as a program of its own.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_systems_certificates_are_asked_with_ring() {
        const CASE: &str = "OW_PRESENCE_TEST_TRUSTS";
        let Some(case) = std::env::var_os(CASE) else {
            let folder = crate::paths::TempFolder::new("tls");
            let its = &include_bytes!("../tests/data/tls/root.der")[..];
            let another = &include_bytes!("../tests/data/tls/other-root.der")[..];
            for (case, root) in [("its root", its), ("another root", another)] {
                let file = folder.path("root.pem");
                std::fs::write(&file, pem(root)).unwrap();
                let again = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "--nocapture"])
                    .arg("http::real_tests::the_systems_certificates_are_asked_with_ring")
                    .env(CASE, case)
                    .env("SSL_CERT_FILE", &file)
                    .env_remove("SSL_CERT_DIR")
                    .output()
                    .unwrap();
                let said = String::from_utf8_lossy(&again.stderr);
                assert!(again.status.success(), "{case}: {said}");
                assert!(
                    String::from_utf8_lossy(&again.stdout).contains("1 passed"),
                    "{case}: not run"
                );
            }
            return;
        };
        let url = serve_tls();
        let bundled = Https::trusting(RootCerts::WebPki).get(&url, WAIT);
        assert!(
            matches!(bundled, Err(FetchError::NoAnswer(_))),
            "{bundled:?}"
        );
        let system = Https::trusting(RootCerts::PlatformVerifier).get(&url, WAIT);
        if case == "its root" {
            let answer = system.expect("trusted by the system, so answered");
            assert_eq!((answer.status, &answer.body[..]), (200, &b"hello"[..]));
        } else {
            let Err(FetchError::NoAnswer(why)) = &system else {
                panic!("{system:?}");
            };
            assert!(why.contains("UnknownIssuer"), "{why}");
        }
    }

    #[test]
    fn a_server_too_slow_is_let_go() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://127.0.0.1:{}/slow",
            listener.local_addr().unwrap().port()
        );
        // Accepted by the system, never answered.
        let started = std::time::Instant::now();
        let slow = Https::new().get(&url, Duration::from_millis(300));
        assert!(matches!(slow, Err(FetchError::NoAnswer(_))), "{slow:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
        drop(listener);
    }
}
