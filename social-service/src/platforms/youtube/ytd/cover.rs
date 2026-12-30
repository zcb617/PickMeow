use super::VideoInfo;

pub fn valid_cover(bytes: &[u8]) -> bool {
    infer::is_image(bytes)
}

pub async fn cover(video: &VideoInfo) -> Option<Vec<u8>> {
    let url = video.thumbnail_url.as_deref()?;
    let bytes = social_common::http::Client::default()
        .get_bytes(url)
        .await
        .ok()?;
    valid_cover(&bytes).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::valid_cover;

    #[test]
    fn accepts_images_beyond_the_original_format_and_size_limits() {
        let mut image = b"GIF89a".to_vec();
        image.resize(2 * 1024 * 1024 + 1, 0);
        assert!(valid_cover(&image));
        assert!(!valid_cover(b"not an image"));
    }
}
