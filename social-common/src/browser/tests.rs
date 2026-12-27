use super::*;
use crate::models::ImportResult;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

#[test]
fn only_local_cdp_endpoints() {
    assert_eq!(
        endpoint("http://localhost:9222/").unwrap().to_string(),
        "127.0.0.1:9222"
    );
    assert_eq!(endpoint("http://[::1]:9222").unwrap().port(), 9222);
    for url in [
        "",
        "http://0.0.0.0:9222",
        "http://example.org:9222",
        "http://192.168.0.1:9222",
        "http://localhost",
        "http://localhost:0",
        "http://127.0.0.1:65536",
        "ws://127.0.0.1:9222/devtools/browser/123",
        "http://user@localhost:9222",
        "http://localhost:9222/?secret=1",
        "http://localhost:9222/json/list",
    ] {
        assert!(endpoint(url).is_err(), "{url}");
    }
}

fn probe(reply: String) -> Result<String, &'static str> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(&stream).lines();
        assert_eq!(lines.next().unwrap().unwrap(), "GET /json/version HTTP/1.1");
        for line in lines {
            if line.unwrap().is_empty() {
                break;
            }
        }
        stream.write_all(reply.as_bytes()).unwrap();
    });
    let result = tauri::async_runtime::block_on(check(
        Settings {
            active: Browser::Docker,
            docker_url: format!("http://{address}"),
            ..Settings::default()
        },
        None,
    ));
    server.join().unwrap();
    result
}

#[test]
fn local_chrome_permission_flow_requests_version_only() -> ImportResult<()> {
    use tokio_tungstenite::tungstenite::{accept, Message};
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("DevToolsActivePort");
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    fs::write(&file, format!("{}\n/devtools/browser/abc-123", addr.port()))?;
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut read = BufReader::new(&stream);
        let mut line = String::new();
        while read.read_line(&mut line).unwrap() > 0 && !line.ends_with("\r\n\r\n") {}
        stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
        let (stream, _) = listener.accept().unwrap();
        let mut ws = accept(stream).unwrap();
        assert_eq!(
            ws.read().unwrap().to_text().unwrap(),
            r#"{"id":1,"method":"Browser.getVersion"}"#
        );
        ws.send(Message::text(
            r#"{"id":1,"result":{"product":"Chrome/159"}}"#,
        ))
        .unwrap();
    });
    let settings = Settings {
        local_url: format!("http://{addr}"),
        ..Settings::default()
    };
    let version = tauri::async_runtime::block_on(check(settings, Some(&file)))?;
    assert_eq!(version, "Chrome/159");
    server.join().unwrap();
    Ok(())
}

#[test]
fn only_returns_version_from_browser_metadata() {
    let metadata = r#"{"Browser":"Chrome/142.0","Protocol-Version":"1.3","webSocketDebuggerUrl":"ws://localhost:9222/devtools/browser/session"}"#;
    let ok = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
    assert_eq!(probe(format!("{ok}{metadata}")), Ok("Chrome/142.0".into()));
    assert_eq!(probe(format!("{ok}{{}}")), Err(INVALID_RESPONSE));
    assert_eq!(
        probe(format!("{ok}{metadata}{}", " ".repeat(LIMIT))),
        Err(INVALID_RESPONSE)
    );
    assert_eq!(
        probe("HTTP/1.1 302 Found\r\nLocation: /other\r\nConnection: close\r\n\r\n".into()),
        Err(INVALID_RESPONSE)
    );
}
