//! HTTP の取得。全体の期限と本文の上限を守る。
//!
//! Python 版と同じ条件：User-Agent を付ける、プロキシを使わない、期限を超えたら失敗、
//! 本文は上限で切り詰めて `truncated`、Content-Length より短ければ `incomplete`、
//! HTTP のエラー状態も Response として返す、ヘッダ名は小文字、リダイレクト後の最終 URL を返す。
//! 証明書の検証は OS の仕組み（platform-verifier）を使う。

use std::collections::HashMap;
use std::io::Read;
use std::time::Duration;

use ureq::ResponseExt;

pub const USER_AGENT: &str = "rekordbox-setlist-recorder";
const CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Default)]
pub struct Response {
    pub status: u16,
    /// リダイレクトをたどった後の最終的な URL
    pub url: String,
    /// 名前は小文字
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    /// 本文が上限で切り詰められた
    pub truncated: bool,
}

/// 通信の失敗。本文や URL は持たない（種類の名前だけ）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchError(pub String);

impl FetchError {
    fn new(kind: &str) -> Self {
        FetchError(kind.to_string())
    }
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FetchError {}

/// fetch の引数。既定は Python 版の既定（GET、10 秒、1 MiB）。
#[derive(Debug, Clone)]
pub struct FetchOptions {
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub data: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_bytes: usize,
    /// true なら、リダイレクト先を含めて https 以外へはアクセスしない（Python 版にはない追加）
    pub https_only: bool,
}

impl Default for FetchOptions {
    fn default() -> Self {
        FetchOptions {
            method: "GET".to_string(),
            headers: Vec::new(),
            data: None,
            timeout: Duration::from_secs(10),
            max_bytes: 1024 * 1024,
            https_only: false,
        }
    }
}

/// テストで差し替えられる取得関数の型。
pub type Fetch = dyn Fn(&str, &FetchOptions) -> Result<Response, FetchError> + Send + Sync;

/// ureq のエラーを、本文を含まない種類の名前にする。
fn error_kind(err: &ureq::Error) -> &'static str {
    match err {
        ureq::Error::Timeout(_) | ureq::Error::BodyStalled => "timeout",
        ureq::Error::Io(_) => "io_error",
        ureq::Error::HostNotFound => "host_not_found",
        ureq::Error::ConnectionFailed => "connection_failed",
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => "invalid_url",
        ureq::Error::RequireHttpsOnly(_) => "https_required",
        ureq::Error::TooManyRedirects | ureq::Error::RedirectFailed => "redirect_failed",
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_) => "tls_error",
        _ => "request_failed",
    }
}

/// 本文が Content-Length より短ければ失敗にする。途中で切れた画像を保存しないため。
fn check_complete(headers: &HashMap<String, String>, total: usize) -> Result<(), FetchError> {
    if let Some(declared) = headers.get("content-length") {
        if !declared.is_empty() && declared.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(declared) = declared.parse::<u128>() {
                if (total as u128) < declared {
                    return Err(FetchError::new("incomplete"));
                }
            }
        }
    }
    Ok(())
}

/// 上限（max_bytes）までの本文を読む。上限を超える分があれば切り詰めて true を返す。
fn read_limited(
    reader: &mut dyn Read,
    max_bytes: usize,
    deadline: std::time::Instant,
    headers: &HashMap<String, String>,
) -> Result<(Vec<u8>, bool), FetchError> {
    let mut body: Vec<u8> = Vec::new();
    let mut buffer = vec![0u8; CHUNK];
    loop {
        if std::time::Instant::now() > deadline {
            return Err(FetchError::new("timeout"));
        }
        let count = match reader.read(&mut buffer) {
            Ok(count) => count,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => {
                // 途中で切れたときは、宣言より短いことを先に伝える
                check_complete(headers, body.len())?;
                return Err(FetchError::new(
                    if err.kind() == std::io::ErrorKind::TimedOut {
                        "timeout"
                    } else {
                        "io_error"
                    },
                ));
            }
        };
        if count == 0 {
            check_complete(headers, body.len())?;
            return Ok((body, false));
        }
        if body.len() + count > max_bytes {
            body.extend_from_slice(&buffer[..max_bytes - body.len()]);
            return Ok((body, true));
        }
        body.extend_from_slice(&buffer[..count]);
    }
}

/// 取得する。失敗は FetchError。HTTP のエラー状態は Response として返す。
pub fn fetch(url: &str, options: &FetchOptions) -> Result<Response, FetchError> {
    let started = std::time::Instant::now();
    let config = ureq::Agent::config_builder()
        // Electron 版の fetch と同じくプロキシを使わない
        .proxy(None)
        .http_status_as_error(false)
        .https_only(options.https_only)
        .timeout_global(Some(options.timeout))
        .user_agent(USER_AGENT)
        .build();
    let agent = ureq::Agent::new_with_config(config);

    let mut builder = ureq::http::Request::builder()
        .method(options.method.as_str())
        .uri(url);
    for (name, value) in &options.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    let request = builder
        .body(options.data.clone().unwrap_or_default())
        .map_err(|_| FetchError::new("invalid_request"))?;

    let response = agent
        .run(request)
        .map_err(|err| FetchError::new(error_kind(&err)))?;
    let status = response.status().as_u16();
    let final_url = response.get_uri().to_string();
    let mut headers: HashMap<String, String> = HashMap::new();
    for (name, value) in response.headers() {
        let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
        headers.insert(name.as_str().to_ascii_lowercase(), value);
    }
    let deadline = started + options.timeout;
    let mut reader = response
        .into_body()
        .into_with_config()
        .limit(u64::MAX)
        .reader();
    let (body, truncated) = read_limited(&mut reader, options.max_bytes, deadline, &headers)?;
    Ok(Response {
        status,
        url: final_url,
        headers,
        body,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// 127.0.0.1 で、接続ごとに 1 つずつ応答を返して閉じる。受けた要求の文字列を送り返す。
    fn serve(responses: Vec<Vec<u8>>) -> (u16, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&request).into_owned());
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        (port, rx)
    }

    fn http(status_line: &str, headers: &[&str], body: &[u8]) -> Vec<u8> {
        let mut out = format!("HTTP/1.1 {status_line}\r\nConnection: close\r\n").into_bytes();
        for header in headers {
            out.extend_from_slice(header.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(body);
        out
    }

    fn with_length(status_line: &str, headers: &[&str], body: &[u8]) -> Vec<u8> {
        let length = format!("Content-Length: {}", body.len());
        let mut all: Vec<&str> = headers.to_vec();
        all.push(&length);
        http(status_line, &all, body)
    }

    fn opts(timeout_ms: u64, max_bytes: usize) -> FetchOptions {
        FetchOptions {
            timeout: Duration::from_millis(timeout_ms),
            max_bytes,
            ..FetchOptions::default()
        }
    }

    #[test]
    fn fetches_body_with_user_agent_and_lowercase_headers() {
        let (port, rx) = serve(vec![with_length(
            "200 OK",
            &["X-Custom-Name: Value"],
            b"hello",
        )]);
        let url = format!("http://127.0.0.1:{port}/path?q=1");
        let options = FetchOptions {
            headers: vec![("X-Request".to_string(), "abc".to_string())],
            ..opts(5000, 1024)
        };
        let response = fetch(&url, &options).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
        assert!(!response.truncated);
        assert_eq!(response.url, url);
        assert_eq!(
            response.headers.get("x-custom-name").map(String::as_str),
            Some("Value")
        );
        assert!(!response.headers.contains_key("X-Custom-Name"));
        let request = rx.recv().unwrap().to_ascii_lowercase();
        assert!(request.starts_with("get /path?q=1 http/1.1"), "{request}");
        assert!(
            request.contains("user-agent: rekordbox-setlist-recorder\r\n"),
            "{request}"
        );
        assert!(request.contains("x-request: abc\r\n"), "{request}");
    }

    #[test]
    fn truncates_at_limit() {
        let body = vec![b'a'; 2000];
        let (port, _rx) = serve(vec![with_length("200 OK", &[], &body)]);
        let response = fetch(&format!("http://127.0.0.1:{port}/"), &opts(5000, 1000)).unwrap();
        assert!(response.truncated);
        assert_eq!(response.body.len(), 1000);

        // ちょうど上限の長さなら切り詰めない
        let body = vec![b'b'; 1000];
        let (port, _rx) = serve(vec![with_length("200 OK", &[], &body)]);
        let response = fetch(&format!("http://127.0.0.1:{port}/"), &opts(5000, 1000)).unwrap();
        assert!(!response.truncated);
        assert_eq!(response.body.len(), 1000);
    }

    #[test]
    fn http_error_status_is_a_response() {
        let (port, _rx) = serve(vec![with_length("404 Not Found", &[], b"nope")]);
        let response = fetch(&format!("http://127.0.0.1:{port}/"), &opts(5000, 1024)).unwrap();
        assert_eq!(response.status, 404);
        assert_eq!(response.body, b"nope");
    }

    #[test]
    fn incomplete_body_is_an_error() {
        // Content-Length は 100 だが 10 バイトで閉じる
        let response = http("200 OK", &["Content-Length: 100"], b"0123456789");
        let (port, _rx) = serve(vec![response]);
        let err = fetch(&format!("http://127.0.0.1:{port}/"), &opts(5000, 1024)).unwrap_err();
        assert_eq!(err, FetchError::new("incomplete"));
    }

    #[test]
    fn follows_redirect_and_reports_final_url() {
        let (port_b, _rx_b) = serve(vec![with_length("200 OK", &[], b"final")]);
        let target = format!("http://127.0.0.1:{port_b}/final");
        let location = format!("Location: {target}");
        let (port_a, _rx_a) = serve(vec![with_length("302 Found", &[location.as_str()], b"")]);
        let response = fetch(
            &format!("http://127.0.0.1:{port_a}/start"),
            &opts(5000, 1024),
        )
        .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"final");
        assert_eq!(response.url, target);
    }

    #[test]
    fn https_only_refuses_http() {
        // 接続する前に拒否する（サーバーは待たせない）
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let options = FetchOptions {
            https_only: true,
            ..opts(2000, 1024)
        };
        assert!(fetch(&format!("http://127.0.0.1:{port}/"), &options).is_err());
        assert!(listener.accept().is_err());
    }

    #[test]
    fn times_out_when_server_is_silent() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let started = std::time::Instant::now();
        let err = fetch(&format!("http://127.0.0.1:{port}/"), &opts(300, 1024)).unwrap_err();
        assert_eq!(err, FetchError::new("timeout"));
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(listener);
    }

    #[test]
    fn connection_refused_is_an_error_without_details() {
        // 使われていないポートを探して閉じる
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let err = fetch(&format!("http://127.0.0.1:{port}/"), &opts(2000, 1024)).unwrap_err();
        assert!(!err.to_string().contains("127.0.0.1"));
    }

    #[test]
    fn invalid_url_is_an_error() {
        assert!(fetch("not a url", &opts(1000, 1024)).is_err());
    }
}
