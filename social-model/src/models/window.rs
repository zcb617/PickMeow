#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSettings {
    pub close_to_tray: bool,
    pub float_youtube_playback: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            close_to_tray: false,
            float_youtube_playback: true,
        }
    }
}
