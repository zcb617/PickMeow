use crate::platforms::web_server;
use std::{io, path::Path, sync::mpsc};

pub struct WebServer(web_server::WebServer);

/// Serve only the packaged interface, never the application data directory.
pub fn start(resources: &Path) -> io::Result<(WebServer, u16)> {
    let (server, port) = web_server::start(&resources.join("web"))?;
    Ok((WebServer(server), port))
}

impl WebServer {
    pub fn monitor(self, on_failure: impl FnOnce() + Send + 'static) -> mpsc::Sender<()> {
        self.0.monitor(on_failure)
    }
}
