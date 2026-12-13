//! 外部の書誌 API と Web ページを呼ぶための HTTP クライアント。

use std::time::Duration;

use crate::error::Error;

/// HTTP GET の抽象。テストでは偽物に差し替える。
pub trait Fetch: Send + Sync {
    /// 指定した URL へ GET を行い、UTF-8 の本文を返す。
    /// 404 または本文として扱わない Content-Type (PDF など、`text/*`・JSON・XML・Atom/RSS・XHTML・JSON-LD と
    /// Content-Type なし以外) は `Ok(None)`。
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
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        if !is_supported_content_type(content_type.as_deref()) {
            return Ok(None);
        }
        let bytes = resp
            .body_mut()
            .read_to_vec()
            .map_err(|e| Error::Transient(format!("cannot read response from {}: {e}", redact_url(url))))?;
        Ok(Some(decode_body(&bytes, content_type.as_deref())))
    }
}

fn is_supported_content_type(content_type: Option<&str>) -> bool {
    let Some(ct) = content_type else {
        return true;
    };
    let media = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    media.starts_with("text/")
        || matches!(
            media.as_str(),
            "application/json"
                | "application/xml"
                | "application/atom+xml"
                | "application/rss+xml"
                | "application/xhtml+xml"
                | "application/ld+json"
        )
}

fn decode_body(bytes: &[u8], content_type: Option<&str>) -> String {
    let encoding = content_type
        .and_then(charset_from_content_type)
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .or_else(|| {
            charset_from_html_head(bytes)
                .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        })
        .unwrap_or(encoding_rs::UTF_8);
    let (decoded, _, _) = encoding.decode(bytes);
    decoded.into_owned()
}

fn charset_from_content_type(ct: &str) -> Option<&str> {
    for part in ct.split(';').skip(1) {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("charset") {
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

fn charset_from_html_head(bytes: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let mut rest = head.as_str();
    while let Some(pos) = rest.find("<meta") {
        let after = &rest[pos + 5..];
        let Some(next_ch) = after.chars().next() else {
            break;
        };
        if !next_ch.is_ascii_whitespace() && next_ch != '/' {
            rest = after;
            continue;
        }
        let Some(end) = after.find('>') else {
            break;
        };
        let tag = &after[..end];
        if let Some(cs) = html_attr(tag, "charset") {
            return Some(cs.to_string());
        }
        if html_attr(tag, "http-equiv").is_some_and(|v| v.trim() == "content-type") {
            if let Some(content) = html_attr(tag, "content") {
                if let Some(cs) = charset_from_content_type(content) {
                    return Some(cs.to_string());
                }
            }
        }
        rest = &after[end + 1..];
    }
    None
}

fn html_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let key = &tag[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let v = &tag[start..i];
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                i += 1;
            }
            &tag[start..i]
        };
        if key == name {
            let val = val.trim();
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    None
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

    #[test]
    fn fetch_decodes_non_utf8_and_skips_binary_content_types() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let sjis_html = "<html><title>日本語の題名</title></html>";
        let (sjis_bytes, _, _) = encoding_rs::SHIFT_JIS.encode(sjis_html);

        let euc_html = r#"<html><head><meta charset="EUC-JP"><title>漢字のページ</title></head></html>"#;
        let (euc_bytes, _, _) = encoding_rs::EUC_JP.encode(euc_html);

        let http_equiv_html =
            r#"<html><head><meta http-equiv="Content-Type" content="text/html; charset=Shift_JIS"><title>古い書き方</title></head></html>"#;
        let (http_equiv_bytes, _, _) = encoding_rs::SHIFT_JIS.encode(http_equiv_html);

        let pdf_bytes: Vec<u8> = b"%PDF-1.7\n\xff\xfe\xfd".to_vec();

        let responses: Vec<(&'static str, Vec<u8>)> = vec![
            ("Content-Type: text/html; charset=Shift_JIS\r\n", sjis_bytes.into_owned()),
            ("Content-Type: text/html\r\n", euc_bytes.into_owned()),
            ("Content-Type: text/html\r\n", http_equiv_bytes.into_owned()),
            ("Content-Type: application/pdf\r\n", pdf_bytes),
        ];

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            for (ct_header, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).unwrap();
                let head = format!(
                    "HTTP/1.1 200 OK\r\n{ct_header}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });

        let fetch = HttpFetch::new();
        let got_sjis = fetch.get(&format!("http://{addr}/sjis"), &[]).unwrap();
        assert_eq!(got_sjis.as_deref(), Some(sjis_html));

        let got_euc = fetch.get(&format!("http://{addr}/euc"), &[]).unwrap();
        assert_eq!(got_euc.as_deref(), Some(euc_html));

        let got_http_equiv = fetch.get(&format!("http://{addr}/http-equiv"), &[]).unwrap();
        assert_eq!(got_http_equiv.as_deref(), Some(http_equiv_html));

        let got_pdf = fetch.get(&format!("http://{addr}/doc.pdf"), &[]).unwrap();
        assert_eq!(got_pdf, None);

        server.join().unwrap();
    }
}
