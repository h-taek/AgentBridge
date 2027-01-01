use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use tokio::net::{UnixListener, UnixStream, unix};

use super::Endpoint;

pub type Stream = UnixStream;
pub type ReadHalf = unix::OwnedReadHalf;
pub type WriteHalf = unix::OwnedWriteHalf;

pub struct Listener(UnixListener);

pub fn find(sock: &Path, _info: &Path) -> io::Result<Endpoint> {
    Ok(Endpoint(sock.to_path_buf()))
}

pub fn published(_name: &Path) -> Option<String> {
    None
}

pub fn bind(sock: &Path) -> io::Result<(Listener, Endpoint)> {
    let listener = UnixListener::bind(sock)?;
    if let Err(e) = std::fs::set_permissions(sock, std::fs::Permissions::from_mode(0o600)) {
        let _ = std::fs::remove_file(sock);
        return Err(e);
    }
    Ok((Listener(listener), Endpoint(sock.to_path_buf())))
}

#[cfg(feature = "testing")]
pub fn bind_at(name: &Path) -> io::Result<(Listener, Endpoint)> {
    bind(name)
}

impl Listener {
    pub async fn accept(&mut self) -> io::Result<Stream> {
        Ok(self.0.accept().await?.0)
    }
}

pub async fn connect(name: &Path) -> io::Result<Stream> {
    UnixStream::connect(name).await
}

pub fn connect_blocking(name: &Path) -> io::Result<std::os::unix::net::UnixStream> {
    std::os::unix::net::UnixStream::connect(name)
}

pub fn split(stream: Stream) -> (ReadHalf, WriteHalf) {
    stream.into_split()
}

pub fn peer_is_me(stream: &Stream) -> io::Result<bool> {
    // SAFETY: getuid는 실패하지 않는다.
    Ok(stream.peer_cred()?.uid() == unsafe { libc::getuid() })
}

pub fn closed_is_end(read: io::Result<()>) -> io::Result<()> {
    read
}

pub async fn pair() -> io::Result<(Stream, Stream)> {
    UnixStream::pair()
}
