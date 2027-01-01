use crate::models::ImportResult;

#[derive(Clone, Default)]
pub struct Client(reqwest::Client);

impl Client {
    pub async fn get_bytes(&self, url: &str) -> ImportResult<Vec<u8>> {
        Ok(self
            .0
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)?
            .bytes()
            .await
            .map_err(reqwest::Error::without_url)?
            .to_vec())
    }

    pub async fn get(&self, url: &str, user_agent: &str) -> ImportResult<String> {
        Ok(self
            .0
            .get(url)
            .header(reqwest::header::USER_AGENT, user_agent)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)?
            .text()
            .await
            .map_err(reqwest::Error::without_url)?)
    }
}

/// Stream a release attachment. Follow the hosting service's redirects but
/// time out stalled reads, not the total transfer of a large package.
pub async fn stream_get(
    url: &str,
    https_only: bool,
    mut append: impl FnMut(&[u8]) -> ImportResult<()>,
) -> ImportResult<()> {
    let mut response = reqwest::Client::builder()
        .https_only(https_only)
        .read_timeout(std::time::Duration::from_secs(30))
        .build()?
        .get(url)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err("下载请求失败".into());
    }
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        append(&chunk)?;
    }
    Ok(())
}

pub struct BoundedClient(reqwest::Client);

impl BoundedClient {
    pub fn new(timeout: std::time::Duration) -> ImportResult<Self> {
        Ok(Self(
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timeout)
                .build()?,
        ))
    }

    pub async fn get(&self, url: &str, limit: usize) -> ImportResult<Vec<u8>> {
        self.get_with_referer(url, limit, None).await
    }

    pub async fn get_with_referer(
        &self,
        url: &str,
        limit: usize,
        referer: Option<&str>,
    ) -> ImportResult<Vec<u8>> {
        let mut request = self.0.get(url);
        if let Some(referer) = referer {
            request = request.header(reqwest::header::REFERER, referer);
        }
        let mut response = request.send().await.map_err(reqwest::Error::without_url)?;
        if response.status() != reqwest::StatusCode::OK {
            return Err("媒体请求未返回完整内容".into());
        }
        if response.content_length().is_some_and(|n| n > limit as u64) {
            return Err("媒体超出大小上限".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(reqwest::Error::without_url)?
        {
            if chunk.len() > limit - bytes.len() {
                return Err("媒体超出大小上限".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };

    #[tokio::test]
    async fn bounded_http_reader_sends_the_explicit_image_referer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/bfs/archive/example.gif",
            listener.local_addr().unwrap()
        );
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                headers.push_str(&line);
            }
            assert!(headers
                .to_lowercase()
                .contains("referer: https://www.bilibili.com/\r\n"));
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nGIF89a").unwrap();
        });
        let client = BoundedClient::new(Duration::from_secs(2)).unwrap();
        assert_eq!(
            client
                .get_with_referer(&url, 6, Some("https://www.bilibili.com/"))
                .await
                .unwrap(),
            b"GIF89a"
        );
        worker.join().unwrap();
    }

    #[tokio::test]
    async fn bounded_http_reader_rejects_redirects_and_oversize_streams() {
        let client = BoundedClient::new(Duration::from_secs(2)).unwrap();
        for (wire, expected) in [
            ("200 OK\r\nContent-Length: 2\r\n\r\nok", true),
            (
                "302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n",
                false,
            ),
            ("200 OK\r\nContent-Length: 3\r\n\r\nbig", false),
            (
                "200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n1\r\na\r\n0\r\n\r\n",
                false,
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let worker = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut socket);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() != 0 && line != "\r\n" {
                    line.clear();
                }
                write!(socket, "HTTP/1.1 {wire}").unwrap();
            });
            let result = client.get(&url, 2).await;
            worker.join().unwrap();
            if expected {
                assert_eq!(result.unwrap(), b"ok");
            } else if wire.starts_with("302") {
                assert_eq!(result.unwrap_err().to_string(), "媒体请求未返回完整内容");
            } else {
                assert_eq!(result.unwrap_err().to_string(), "媒体超出大小上限");
            }
        }
    }
}
