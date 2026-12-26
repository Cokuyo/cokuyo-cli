//! Where the page of the web app comes back to, once the person has answered: a port of this
//! computer that nobody else reaches.

use std::io;
use std::net::Ipv4Addr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;

/// How long a browser may take to say what it wants.
const PATIENCE: Duration = Duration::from_secs(5);

/// More than what a browser says.
const MAX_REQUEST: usize = 32 * 1024;

pub(super) struct WayBack {
    listener: TcpListener,
    port: u16,
}

/// A browser that came back, and waits to be told where to go.
pub(super) struct Returned {
    /// What the person allowed it with, or none when they refused it.
    pub(super) code: Option<String>,
    browser: TcpStream,
}

impl WayBack {
    pub(super) async fn open() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self { listener, port })
    }

    pub(super) fn port(&self) -> u16 {
        self.port
    }

    /// Waits until the browser comes back from this request. Whatever else arrives is not of
    /// it, and is told that there is nothing here.
    pub(super) async fn returned(&self, request: &str) -> io::Result<Returned> {
        // A browser may open connections where it says nothing, so none waits for another.
        let (sender, mut arrived) = mpsc::channel(1);
        loop {
            tokio::select! {
                accepted = self.listener.accept() => {
                    let (browser, _) = accepted?;
                    let (sender, request) = (sender.clone(), request.to_owned());
                    tokio::spawn(async move {
                        // One that fails is a browser that left.
                        if let Ok(Ok(Some(returned))) = timeout(PATIENCE, read(browser, &request)).await {
                            let _ = sender.send(returned).await;
                        }
                    });
                }
                Some(returned) = arrived.recv() => return Ok(returned),
            }
        }
    }
}

impl Returned {
    /// Sends the browser to a page. If it left meanwhile, there is nobody to tell.
    pub(super) async fn go_to(mut self, page: &str) {
        let _ = answer(
            &mut self.browser,
            "303 See Other",
            &format!("Location: {page}\r\n"),
        )
        .await;
    }
}

async fn read(mut browser: TcpStream, request: &str) -> io::Result<Option<Returned>> {
    let mut said = Vec::new();
    while !said.windows(4).any(|end| end == b"\r\n\r\n") {
        if said.len() > MAX_REQUEST || browser.read_buf(&mut said).await? == 0 {
            return Ok(None);
        }
    }
    let said = String::from_utf8_lossy(&said);
    let Some(code) = asked(&said, request) else {
        answer(&mut browser, "404 Not Found", "").await?;
        return Ok(None);
    };
    Ok(Some(Returned { code, browser }))
}

/// The code that a browser brings, or none inside when it brings none. It is `None` when it
/// asks for something else.
fn asked(said: &str, request: &str) -> Option<Option<String>> {
    let target = said.strip_prefix("GET /")?.split(' ').next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let code = query.split('&').find_map(|one| one.strip_prefix("code="));
    (path == request).then(|| code.map(str::to_owned))
}

async fn answer(browser: &mut TcpStream, status: &str, header: &str) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\n{header}Cache-Control: no-store\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    browser.write_all(head.as_bytes()).await?;
    browser.shutdown().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_request_brings_a_code() {
        let code = |target: &str| {
            asked(
                &format!("GET {target} HTTP/1.1\r\nHost: a\r\n\r\n"),
                "7QK2-M4XD",
            )
        };
        let given = Some(Some("K4T7-9QXM".to_owned()));
        assert_eq!(code("/7QK2-M4XD?code=K4T7-9QXM"), given);
        assert_eq!(code("/7QK2-M4XD?a=b&code=K4T7-9QXM"), given);
        assert_eq!(code("/7QK2-M4XD"), Some(None));
        assert_eq!(code("/favicon.ico"), None);
        assert_eq!(code("/7QK2-M4XE?code=K4T7-9QXM"), None);
        assert_eq!(asked("POST /7QK2-M4XD HTTP/1.1", "7QK2-M4XD"), None);
    }

    #[tokio::test]
    async fn a_browser_that_says_nothing_is_not_waited_for() {
        let way_back = WayBack::open().await.expect("a free port");
        let address = (Ipv4Addr::LOCALHOST, way_back.port());
        let _silent = TcpStream::connect(address).await.expect("open");
        let browser = async {
            let said = async |target: &str| {
                let mut browser = TcpStream::connect(address).await.expect("open");
                let asks = format!("GET {target} HTTP/1.1\r\nHost: a\r\n\r\n");
                browser.write_all(asks.as_bytes()).await.expect("sent");
                let mut heard = String::new();
                browser.read_to_string(&mut heard).await.expect("text");
                heard
            };
            let other = said("/favicon.ico").await;
            assert!(other.starts_with("HTTP/1.1 404 "), "{other}");
            said("/a?code=b").await
        };
        let returned = async {
            let returned = way_back.returned("a").await.expect("it works");
            let code = returned.code.clone();
            returned.go_to("https://plant/command/a").await;
            code
        };
        let both = async { tokio::join!(browser, returned) };
        let (heard, code) = timeout(PATIENCE / 2, both).await.expect("at once");
        assert_eq!(code.as_deref(), Some("b"));
        assert!(heard.starts_with("HTTP/1.1 303 "), "{heard}");
        assert!(heard.contains("\r\nLocation: https://plant/command/a\r\n"));
    }
}
