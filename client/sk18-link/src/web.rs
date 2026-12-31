//! The device's web page: the Wi-Fi setup (scan, password, save) and the monitor. It is served by the daemon itself on
//! port 80, both on the setup network (`192.168.4.1`) and on the home network. Plain HTTP/1.1, one request per
//! connection, no dependencies. Every address that is not an API path returns the page, which is what makes a phone
//! open it when it joins the setup network.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::wifi::Network;

const PAGE: &str = include_str!("web/index.html");
/// The longest request head plus body we read.
const MAX_REQUEST: usize = 16 * 1024;

/// What the page can ask the device for.
pub trait WebApp: Send + Sync {
    /// The Wi-Fi state and the event log, for the monitor (`GET /api/status`).
    fn status(&self) -> Value;
    /// Scans for networks; may take several seconds (`GET /api/scan`).
    fn scan(&self) -> Result<Vec<Network>, String>;
    /// Saves the network and joins it. Returns when the request is queued, not when the device has joined.
    fn join(&self, ssid: &str, passphrase: &str) -> Result<(), String>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    fn json(status: u16, value: &Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: value.to_string().into_bytes(),
        }
    }

    fn page() -> Self {
        Self {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: PAGE.as_bytes().to_vec(),
        }
    }

    fn error(status: u16, message: &str) -> Self {
        Self::json(status, &json!({ "ok": false, "error": message }))
    }
}

/// Reads one request from `stream`: the head up to the blank line, then `Content-Length` bytes of body.
pub fn read_request(stream: &mut impl Read) -> Result<Request, String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_REQUEST {
            return Err("request too large".into());
        }
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connection closed before the request ended".into());
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| "request head is not text".to_owned())?;
    let mut lines = head.split("\r\n");
    let mut start = lines.next().unwrap_or_default().split_whitespace();
    let method = start.next().ok_or("no method")?.to_ascii_uppercase();
    let path = start
        .next()
        .ok_or("no path")?
        .split('?')
        .next()
        .unwrap_or("/")
        .to_owned();

    let mut length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = value
                    .trim()
                    .parse()
                    .map_err(|_| "bad Content-Length".to_owned())?;
            }
        }
    }
    if length > MAX_REQUEST {
        return Err("request body too large".into());
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connection closed inside the body".into());
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    Ok(Request { method, path, body })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Answers one request.
pub fn route(app: &dyn WebApp, req: &Request) -> Response {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/status") => Response::json(200, &app.status()),
        ("GET", "/api/scan") => match app.scan() {
            Ok(found) => Response::json(
                200,
                &json!({
                    "ok": true,
                    "networks": found.iter().map(|n| json!({
                        "ssid": n.ssid, "signal_dbm": n.signal_dbm, "secured": n.secured,
                    })).collect::<Vec<_>>(),
                }),
            ),
            Err(e) => Response::error(503, &e),
        },
        ("POST", "/api/wifi") => {
            let Ok(body) = serde_json::from_slice::<Value>(&req.body) else {
                return Response::error(400, "the body must be JSON: {\"ssid\": ..., \"password\": ...}");
            };
            let ssid = body.get("ssid").and_then(Value::as_str).unwrap_or_default();
            let password = body.get("password").and_then(Value::as_str).unwrap_or_default();
            if ssid.is_empty() || ssid.len() > 32 {
                return Response::error(400, "pick a network: the name must be 1 to 32 bytes");
            }
            match app.join(ssid, password) {
                Ok(()) => Response::json(202, &json!({ "ok": true, "message": format!("joining {ssid}") })),
                Err(e) => Response::error(400, &e),
            }
        }
        ("GET", _) => Response::page(),
        _ => Response::error(404, "not found"),
    }
}

fn write_response(stream: &mut impl Write, response: &Response) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        404 => "Not Found",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        response.status,
        response.content_type,
        response.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

fn handle(mut stream: TcpStream, app: &dyn WebApp) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let response = match read_request(&mut stream) {
        Ok(req) => route(app, &req),
        Err(e) => Response::error(400, &e),
    };
    let _ = write_response(&mut stream, &response);
}

/// Serves `app` on `listener` until the process ends; each connection gets its own thread.
pub fn serve(listener: TcpListener, app: Arc<dyn WebApp>) {
    for stream in listener.incoming().flatten() {
        let app = app.clone();
        thread::spawn(move || handle(stream, app.as_ref()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        joined: Mutex<Vec<(String, String)>>,
    }

    impl WebApp for Fake {
        fn status(&self) -> Value {
            json!({ "mode": "setup" })
        }
        fn scan(&self) -> Result<Vec<Network>, String> {
            Ok(vec![Network {
                ssid: "Home".into(),
                signal_dbm: -48,
                secured: true,
            }])
        }
        fn join(&self, ssid: &str, password: &str) -> Result<(), String> {
            if password.is_empty() {
                return Err("enter the password".into());
            }
            self.joined.lock().unwrap().push((ssid.into(), password.into()));
            Ok(())
        }
    }

    fn post(path: &str, body: &str) -> Vec<u8> {
        format!(
            "POST {path} HTTP/1.1\r\nHost: sk18\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    #[test]
    fn a_request_with_a_body_is_read_in_full() {
        let raw = post("/api/wifi", r#"{"ssid":"Home","password":"correct horse"}"#);
        let req = read_request(&mut raw.as_slice()).unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/api/wifi");
        assert_eq!(req.body, br#"{"ssid":"Home","password":"correct horse"}"#);
    }

    #[test]
    fn the_query_string_is_not_part_of_the_path() {
        let raw = b"GET /api/status?x=1 HTTP/1.1\r\nHost: sk18\r\n\r\n";
        assert_eq!(read_request(&mut raw.as_slice()).unwrap().path, "/api/status");
    }

    #[test]
    fn a_truncated_request_is_refused() {
        let raw = b"POST /api/wifi HTTP/1.1\r\nContent-Length: 40\r\n\r\n{\"ssid\"";
        assert!(read_request(&mut raw.as_slice()).is_err());
    }

    #[test]
    fn any_page_address_returns_the_setup_page() {
        let app = Fake::default();
        for path in ["/", "/index.html", "/generate_204", "/hotspot-detect.html"] {
            let req = Request {
                method: "GET".into(),
                path: path.into(),
                body: vec![],
            };
            let r = route(&app, &req);
            assert_eq!(r.status, 200, "{path}");
            assert!(r.content_type.starts_with("text/html"));
        }
    }

    #[test]
    fn scan_lists_networks_as_json() {
        let app = Fake::default();
        let req = Request {
            method: "GET".into(),
            path: "/api/scan".into(),
            body: vec![],
        };
        let r = route(&app, &req);
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(v["networks"][0]["ssid"], "Home");
        assert_eq!(v["networks"][0]["secured"], true);
    }

    #[test]
    fn saving_a_network_queues_the_join_and_answers_accepted() {
        let app = Fake::default();
        let req = Request {
            method: "POST".into(),
            path: "/api/wifi".into(),
            body: br#"{"ssid":"Home","password":"correct horse"}"#.to_vec(),
        };
        let r = route(&app, &req);
        assert_eq!(r.status, 202);
        assert_eq!(
            app.joined.lock().unwrap()[0],
            ("Home".into(), "correct horse".into())
        );
    }

    #[test]
    fn bad_input_is_refused_with_a_reason() {
        let app = Fake::default();
        for body in [
            "not json",
            r#"{"ssid":"","password":"x"}"#,
            r#"{"ssid":"Home","password":""}"#,
        ] {
            let req = Request {
                method: "POST".into(),
                path: "/api/wifi".into(),
                body: body.as_bytes().to_vec(),
            };
            let r = route(&app, &req);
            assert_eq!(r.status, 400, "{body}");
            let v: Value = serde_json::from_slice(&r.body).unwrap();
            assert_eq!(v["ok"], false);
            assert!(!v["error"].as_str().unwrap().is_empty());
        }
    }
}
