use crate::repositories::archive::VideoFile;
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::sync::{watch, Semaphore};

pub(super) const MAX_PLAYBACKS: usize = 16;
pub(super) const PLAYBACK_LIFETIME: Duration = Duration::from_secs(4 * 60 * 60);
const CHUNK_BYTES: u64 = 64 * 1024;
pub(super) const UNAVAILABLE: &str = "本地视频播放服务不可用";

pub struct VideoPlayback {
    pub(super) sessions: Mutex<Sessions>,
    pub(super) openings: Semaphore,
}

#[derive(Default)]
pub(super) struct Sessions {
    pub(super) generation: u64,
    pub(super) grants: HashMap<String, Grant>,
}

pub(super) struct Grant {
    pub(super) file: Arc<PlaybackFile>,
    // Dropping the sender wakes all HTTP bodies for the revoked grant.
    pub(super) revoke: watch::Sender<()>,
    pub(super) expires: Instant,
}

pub(super) struct PlaybackFile {
    pub(super) file: Mutex<VideoFile>,
    pub(super) len: u64,
    pub(super) mime: &'static str,
}

pub struct VideoRead {
    // A client that stops reading must not pin an already revoked file.
    pub(super) file: Weak<PlaybackFile>,
    pub(super) len: u64,
    pub(super) mime: &'static str,
    pub(super) cancellation: VideoCancellation,
}

#[derive(Clone)]
pub struct VideoCancellation {
    pub(super) revoked: watch::Receiver<()>,
    pub(super) expires: Instant,
}

impl VideoCancellation {
    pub async fn cancelled(&mut self) {
        tokio::select! {
            _ = self.revoked.changed() => (),
            _ = tokio::time::sleep_until(self.expires.into()) => (),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.revoked.has_changed().is_err() || self.expires <= Instant::now()
    }
}

impl Default for VideoPlayback {
    fn default() -> Self {
        Self {
            sessions: Mutex::default(),
            openings: Semaphore::new(4),
        }
    }
}

impl VideoRead {
    pub fn byte_len(&self) -> u64 {
        self.len
    }

    pub fn mime(&self) -> &'static str {
        self.mime
    }

    pub fn cancellation(&self) -> VideoCancellation {
        self.cancellation.clone()
    }

    pub async fn read_chunk(&mut self, offset: u64, remaining: u64) -> io::Result<Vec<u8>> {
        let count = remaining
            .min(self.len.saturating_sub(offset))
            .min(CHUNK_BYTES) as usize;
        let file = self.file.clone();
        let cancellation = self.cancellation();
        let interrupted = || io::Error::from(io::ErrorKind::ConnectionAborted);
        tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => Err(interrupted()),
            result = async {
                tokio::task::spawn_blocking(move || {
                    let file = file.upgrade().ok_or_else(interrupted)?;
                    let mut file = file.file.lock().unwrap();
                    // The file cursor is shared; seek and read are one operation.
                    // Recheck after waiting for the cursor so revoked reads do not go to disk.
                    if cancellation.is_cancelled() {
                        return Err(interrupted());
                    }
                    let mut chunk = vec![0; count];
                    file.read_exact_at(offset, &mut chunk)?;
                    Ok(chunk)
                }).await
            } => result.map_err(|_| io::Error::other("读取视频失败"))?,
        }
    }
}
