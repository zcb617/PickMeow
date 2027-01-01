use super::*;
use reqwest::Client;
use serde_json::json;

use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    path::PathBuf,
};
use tokio::{io::AsyncWriteExt, net::TcpSocket};

const HEADER: &[u8] = b"\0\0\0\x18ftypisom\0\0\0\0isommp42";
const TAIL: &[u8] = b"last!";
const LEN: u64 = 256 * 1024 * 1024;

fn sparse_archive() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let isolated = tempfile::tempdir().unwrap();
    let root = isolated.path().join("archive");
    let article = root.join("author/article");
    let data = isolated.path().join("data");
    fs::create_dir_all(&article).unwrap();
    fs::write(
        article.join("原始数据.json"),
        json!({"kind":"article", "url":"https://x.com/example/status/7", "title":"视频",
            "blocks":[{"type":"video","file":"movie.mp4"},{"type":"text","text":"测试正文"}]})
        .to_string(),
    )
    .unwrap();
    let movie = article.join("movie.mp4");
    let mut file = fs::File::create(&movie).unwrap();
    file.write_all(HEADER).unwrap();
    file.seek(SeekFrom::Start(LEN - TAIL.len() as u64)).unwrap();
    file.write_all(TAIL).unwrap();
    drop(file);
    assert_eq!(
        article_service()
            .run(&data, &root, |_| {})
            .unwrap()
            .counts
            .added,
        1
    );
    (isolated, data, movie)
}

#[tokio::test]
async fn article_video_http_serves_single_ranges_and_cancels_pinned_reads() {
    let (_isolated, data, movie) = sparse_archive();
    let server = ArticleVideoServer::start().await.unwrap();
    let token = article_service()
        .start(server.playback(), data, "7".into(), None, 0)
        .await
        .unwrap();
    let url = server.url(&token);
    fs::rename(&movie, movie.with_file_name("original.mp4")).unwrap();
    fs::write(&movie, b"different content").unwrap();
    let client = Client::builder().no_proxy().build().unwrap();
    let head = client
        .head(&url)
        .header("Range", "bytes=0-3")
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()["Content-Length"], LEN.to_string());
    assert_eq!(head.headers()["Accept-Ranges"], "bytes");
    assert_eq!(head.headers()["Content-Type"], "video/mp4");
    assert_eq!(head.headers()["Cache-Control"], "no-store");
    assert!(!head.headers().contains_key("Access-Control-Allow-Origin"));
    assert!(head.bytes().await.unwrap().is_empty());

    let range = |range: String| {
        let request = client.get(&url).header("Range", range);
        async move {
            let response = request.send().await.unwrap();
            let status = response.status();
            let headers = response.headers().clone();
            (status, headers, response.bytes().await.unwrap())
        }
    };
    let (first, suffix, end) = tokio::join!(
        range(format!("bytes=0-{}", HEADER.len() - 1)),
        range("bytes=-5".into()),
        range(format!("bytes={}-", LEN - 2)),
    );
    for ((status, headers, bytes), offset, expected) in [
        (first, 0, HEADER),
        (suffix, LEN - 5, TAIL),
        (end, LEN - 2, &TAIL[3..]),
    ] {
        assert_eq!(status, 206);
        assert_eq!(headers["Content-Length"], expected.len().to_string());
        assert_eq!(
            headers["Content-Range"],
            format!(
                "bytes {offset}-{}/{LEN}",
                offset + expected.len() as u64 - 1
            )
        );
        assert_eq!(bytes.as_ref(), expected);
    }
    for spec in [
        format!("bytes={LEN}-"),
        "bytes=-0".into(),
        "bytes=2-1".into(),
        "bytes=bad".into(),
    ] {
        let (status, headers, bytes) = range(spec).await;
        assert_eq!(status, 416);
        assert_eq!(headers["Content-Range"], format!("bytes */{LEN}"));
        assert_eq!(headers["Content-Length"], "0");
        assert!(bytes.is_empty());
    }
    assert_eq!(
        client
            .head(server.url("unknown"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .head(&url)
            .header("Host", "other.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(client.post(&url).send().await.unwrap().status(), 405);

    let mut reading = client.get(&url).send().await.unwrap();
    assert_eq!(reading.status(), 200);
    assert_eq!(reading.headers()["Content-Length"], LEN.to_string());
    assert!(reading.chunk().await.unwrap().is_some());
    article_service().stop(server.playback(), &token);
    assert_eq!(client.head(&url).send().await.unwrap().status(), 404);
    assert!(
        tokio::time::timeout(Duration::from_secs(3), reading.bytes())
            .await
            .unwrap()
            .is_err()
    );
    server.shutdown().await;
    assert!(client.head(&url).send().await.is_err());
}

#[tokio::test]
async fn article_video_revocation_reclaims_all_stalled_connections_without_peer_reads() {
    let (_isolated, data, _movie) = sparse_archive();
    let server = ArticleVideoServer::start().await.unwrap();
    let playback = server.playback();
    let stalled = article_service()
        .start(playback, data.clone(), "7".into(), None, 0)
        .await
        .unwrap();
    let fresh = article_service()
        .start(playback, data, "7".into(), None, 0)
        .await
        .unwrap();
    let address = server.state.address;
    let slots = server.state.streams.available_permits();
    let mut peers = Vec::new();
    for _ in 0..slots {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(4096).unwrap();
        let mut peer = socket.connect(address).await.unwrap();
        let request = format!("GET /article-video/{stalled} HTTP/1.1\r\nHost: {address}\r\n\r\n");
        peer.write_all(request.as_bytes()).await.unwrap();
        peers.push(peer);
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while server.state.streams.available_permits() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("unread requests should exhaust the stream slots");
    // Let the writers stall against the sockets' small receive windows before revoking.
    tokio::time::sleep(Duration::from_millis(250)).await;
    let client = Client::builder().no_proxy().build().unwrap();
    let fetch = || {
        client
            .get(server.url(&fresh))
            .header("Range", "bytes=-5")
            .send()
    };
    assert_eq!(fetch().await.unwrap().status(), 503);

    article_service().stop(playback, &stalled);
    let permits = tokio::time::timeout(
        Duration::from_secs(3),
        server.state.streams.acquire_many(slots as u32),
    )
    .await
    .expect("revocation must close stalled writes without waiting for any peer to read")
    .unwrap();
    drop(permits);
    let response = fetch().await.unwrap();
    assert_eq!(response.status(), 206);
    assert_eq!(response.bytes().await.unwrap().as_ref(), TAIL);
    // Check socket status without draining the queued data or closing any peer's end.
    tokio::time::timeout(Duration::from_secs(3), async {
        for peer in &peers {
            loop {
                if let Some(error) = peer.take_error().unwrap() {
                    assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    })
    .await
    .expect("every stalled connection must reset without draining queued bytes");
    server.shutdown().await;
}

#[test]
fn article_video_range_selection_clamps_large_numbers_and_ignores_other_units() {
    for (text, expected) in [
        ("bytes=2-99999999999999999999999", Ok(Some((2, 9)))),
        ("bytes=-99999999999999999999999", Ok(Some((0, 9)))),
        ("bytes=99999999999999999999999-", Err(())),
        ("Bytes=0-0", Ok(Some((0, 0)))),
        ("bytes=+0-1", Err(())),
        ("items=1-2", Ok(None)),
        ("bytes=0-0,3-4", Ok(None)),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, text.parse().unwrap());
        assert_eq!(select_range(&headers, 10), expected, "{text}");
    }
}
