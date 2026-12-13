//! 外部の書誌 API と Web ページを呼ぶための HTTP クライアント。

use std::time::Duration;

use crate::error::Error;

/// HTTP GET の抽象。テストでは偽物に差し替える。
pub trait Fetch: Send + Sync {
    /// 指定した URL へ GET を行い、UTF-8 の本文を返す。404 は `Ok(None)`。
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Option<String>, Error>;
}

/// `ureq` (rustls) を使う HTTP クライアント。
pub struct HttpFetch {
    agent: ureq::Agent,
}

impl HttpFetch {
    /// タイムアウト 10 秒・固定の User-Agent を持つクライアントを作る。
    pub fn new() -> HttpFetch {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .user_agent(concat!("zettelist/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        HttpFetch { agent }
    }
}

impl Default for HttpFetch {
    fn default() -> HttpFetch {
        HttpFetch::new()
    }
}

impl Fetch for HttpFetch {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Option<String>, Error> {
        let mut req = self.agent.get(url);
        for &(name, value) in headers {
            req = req.header(name, value);
        }
        let mut resp = req
            .call()
            .map_err(|e| Error::Transient(format!("cannot reach {}: {e}", redact_url(url))))?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(None);
        }
        if let Some(err) = status_error(status, url) {
            return Err(err);
        }
        resp.body_mut()
            .read_to_string()
            .map(Some)
            .map_err(|e| Error::Transient(format!("cannot read response from {}: {e}", redact_url(url))))
    }
}

/// HTTP 状態コードを `Error` に写す。2xx は `None`。404 は呼ぶ側で `Ok(None)` にする。
pub(crate) fn status_error(status: u16, url_for_message: &str) -> Option<Error> {
    if (200..300).contains(&status) {
        return None;
    }
    let clean_url = redact_url(url_for_message);
    let message = format!("HTTP {status} from {clean_url}");
    if status >= 500 || status == 408 || status == 429 {
        Some(Error::Transient(message))
    } else {
        Some(Error::Permanent(message))
    }
}

fn redact_url(url: &str) -> &str {
    url.split_once('?').map_or(url, |(base, _)| base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_map_to_errors() {
        assert!(status_error(200, "u").is_none());
        assert!(status_error(429, "u").unwrap().is_transient());
        assert!(status_error(503, "u").unwrap().is_transient());
        assert!(status_error(408, "u").unwrap().is_transient());
        assert!(matches!(status_error(404, "u"), Some(Error::Permanent(_))));
        assert!(matches!(status_error(400, "u"), Some(Error::Permanent(_))));
    }

    #[test]
    fn messages_do_not_contain_query_strings() {
        // キーをクエリに入れることはないが、URL のクエリを文に出さない決まりを固定する
        let e = status_error(500, "https://example.com/a?key=secret").unwrap();
        assert!(!e.to_string().contains("secret"));
    }

    #[test]
    fn fetch_returns_body_for_200_and_none_for_404() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            for (status_line, body) in [("200 OK", "hello"), ("404 Not Found", "")] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                if status_line.starts_with("200") {
                    let lower = req.to_ascii_lowercase();
                    assert!(
                        lower.contains(&format!("user-agent: zettelist/{}", env!("CARGO_PKG_VERSION"))),
                        "missing User-Agent in: {req}"
                    );
                    assert!(lower.contains("accept: application/json"), "missing Accept in: {req}");
                }
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });

        let fetch = HttpFetch::new();
        let ok = fetch
            .get(&format!("http://{addr}/ok"), &[("Accept", "application/json")])
            .unwrap();
        assert_eq!(ok.as_deref(), Some("hello"));

        let missing = fetch.get(&format!("http://{addr}/missing"), &[]).unwrap();
        assert_eq!(missing, None);

        server.join().unwrap();
    }
}
