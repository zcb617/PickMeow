use super::video::validated_video;
use crate::{models::ImportResult, repositories::archive::VideoFile};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use std::{
    collections::{hash_map::Entry, HashMap},
    io,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::sync::{watch, Semaphore};

const MAX_PLAYBACKS: usize = 16;
const PLAYBACK_LIFETIME: Duration = Duration::from_secs(4 * 60 * 60);
const CHUNK_BYTES: u64 = 64 * 1024;
const UNAVAILABLE: &str = "本地视频播放服务不可用";

pub struct VideoPlayback {
    sessions: Mutex<Sessions>,
    openings: Semaphore,
}

#[derive(Default)]
struct Sessions {
    generation: u64,
    grants: HashMap<String, Grant>,
}

struct Grant {
    file: Arc<PlaybackFile>,
    // Dropping the sender wakes all HTTP bodies for the revoked grant.
    revoke: watch::Sender<()>,
    expires: Instant,
}

struct PlaybackFile {
    file: Mutex<VideoFile>,
    len: u64,
    mime: &'static str,
}

pub struct VideoRead {
    // A client that stops reading must not pin an already revoked file.
    file: Weak<PlaybackFile>,
    len: u64,
    mime: &'static str,
    cancellation: VideoCancellation,
}

#[derive(Clone)]
pub struct VideoCancellation {
    revoked: watch::Receiver<()>,
    expires: Instant,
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

impl VideoPlayback {
    pub async fn start(
        &self,
        data: PathBuf,
        id: String,
        version_id: Option<i64>,
        position: i64,
    ) -> ImportResult<String> {
        let generation = self.sessions.lock().unwrap().generation;
        let _opening = self
            .openings
            .try_acquire()
            .map_err(|_| "正在打开其他视频，请重试")?;
        let video =
            tokio::task::spawn_blocking(move || validated_video(&data, &id, version_id, position))
                .await
                .map_err(|_| UNAVAILABLE)??;
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|_| UNAVAILABLE)?;
        let id = URL_SAFE_NO_PAD.encode(random);
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.generation != generation {
            return Err("本次播放已关闭".into());
        }
        let now = Instant::now();
        sessions.grants.retain(|_, grant| grant.expires > now);
        if sessions.grants.len() >= MAX_PLAYBACKS {
            return Err("正在播放的视频过多，请先关闭其他视频".into());
        }
        let Entry::Vacant(entry) = sessions.grants.entry(id.clone()) else {
            return Err(UNAVAILABLE.into());
        };
        entry.insert(Grant {
            file: Arc::new(PlaybackFile {
                len: video.byte_len(),
                mime: video.expected_mime(),
                file: Mutex::new(video),
            }),
            revoke: watch::channel(()).0,
            expires: now + PLAYBACK_LIFETIME,
        });
        Ok(id)
    }

    pub fn open(&self, id: &str) -> Option<VideoRead> {
        let mut sessions = self.sessions.lock().unwrap();
        let grant = sessions.grants.get(id)?;
        if grant.expires <= Instant::now() {
            sessions.grants.remove(id);
            return None;
        }
        Some(VideoRead {
            file: Arc::downgrade(&grant.file),
            len: grant.file.len,
            mime: grant.file.mime,
            cancellation: VideoCancellation {
                revoked: grant.revoke.subscribe(),
                expires: grant.expires,
            },
        })
    }

    pub fn stop(&self, id: &str) {
        self.sessions.lock().unwrap().grants.remove(id);
    }

    pub fn stop_all(&self) {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.generation = sessions.generation.wrapping_add(1);
        sessions.grants.clear();
    }

    pub fn expire(&self) {
        let now = Instant::now();
        self.sessions
            .lock()
            .unwrap()
            .grants
            .retain(|_, grant| grant.expires > now);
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
