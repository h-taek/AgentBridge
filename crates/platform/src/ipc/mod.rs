//! 같은 기기, 같은 계정 안의 통신(spec/03 15.3절). macOS는 유닉스 소켓, Windows는 named pipe다.
//!
//! 여는 쪽은 `Listener::bind` 뒤에 `endpoint().published()`를 자기 정보 파일(`core.json` · `desktop.json`)에 적고, 붙는 쪽은
//! `Endpoint::find`로 찾는다. 남은 소켓 지우기, 이미 떠 있는지 묻기, 시한은 부르는 쪽이 한다.

use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

/// 붙을 곳.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint(PathBuf);

impl Endpoint {
    /// 이름을 이미 아는 곳(하니스가 알려 준 통로, 환경 변수로 받은 통로).
    pub fn named(name: impl Into<PathBuf>) -> Endpoint {
        Endpoint(name.into())
    }

    /// Ergane가 연 곳. macOS는 `sock` 그대로이고, Windows는 여는 쪽이 `info`(JSON)의 `endpoint`에 적은 이름이다. 파일이 없으면
    /// `NotFound`다 — 떠 있지 않은 것이다.
    pub fn find(sock: &Path, info: &Path) -> io::Result<Endpoint> {
        imp::find(sock, info)
    }

    /// 정보 파일의 `endpoint`에 적을 이름. macOS는 경로가 정해져 있어 적지 않는다.
    pub fn published(&self) -> Option<String> {
        imp::published(&self.0)
    }

    /// 다른 프로세스에 넘길 이름(`Endpoint::named`로 되돌린다).
    pub fn name(&self) -> &Path {
        &self.0
    }
}

/// 받는 쪽. 현재 사용자 계정만 붙을 수 있다.
pub struct Listener {
    inner: imp::Listener,
    endpoint: Endpoint,
}

impl Listener {
    /// macOS는 `sock`에 `0600` 소켓을 연다. 이미 있는 파일은 지우지 않고 실패한다. Windows는 `sock`을 쓰지 않고 새 이름을 짓는다.
    /// tokio 런타임 안에서 부른다.
    pub fn bind(sock: &Path) -> io::Result<Listener> {
        let (inner, endpoint) = imp::bind(sock)?;
        Ok(Listener { inner, endpoint })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// 정한 이름으로 받는다. core가 아닌 다른 프로그램 행세를 하는 시험이 쓴다.
    #[cfg(feature = "testing")]
    pub fn at(name: &Path) -> io::Result<Listener> {
        let (inner, endpoint) = imp::bind_at(name)?;
        Ok(Listener { inner, endpoint })
    }

    /// 다음 접속을 받는다. 실패해도 다시 부를 수 있다. 기다리다 버려도 접속을 잃지 않는다.
    pub async fn accept(&mut self) -> io::Result<Stream> {
        Ok(Stream(self.inner.accept().await?))
    }
}

/// 이어진 통로. Windows의 pipe는 한쪽 방향만 닫을 수 없다. 쓰기를 `shutdown`해도 상대는 끝을 보지 못하고, 통로를 놓아야 본다.
/// 놓기 전에 쓴 것은 상대가 끝까지 읽는다.
pub struct Stream(imp::Stream);

impl Stream {
    pub fn into_split(self) -> (ReadHalf, WriteHalf) {
        let (read, write) = imp::split(self.0);
        (ReadHalf(read), WriteHalf(write))
    }

    /// 상대 프로세스가 현재 사용자 계정의 것인가.
    pub fn peer_is_me(&self) -> io::Result<bool> {
        imp::peer_is_me(&self.0)
    }
}

pub struct ReadHalf(imp::ReadHalf);
pub struct WriteHalf(imp::WriteHalf);

/// 붙는다. 받는 쪽이 없으면 바로 실패한다.
pub async fn connect(endpoint: &Endpoint) -> io::Result<Stream> {
    Ok(Stream(imp::connect(&endpoint.0).await?))
}

/// 런타임 없이 붙는다(짧은 도우미 프로세스).
pub fn connect_blocking(endpoint: &Endpoint) -> io::Result<impl io::Read + io::Write + use<>> {
    imp::connect_blocking(&endpoint.0)
}

fn poll_read(
    stream: Pin<&mut impl AsyncRead>,
    cx: &mut Context<'_>,
    buf: &mut ReadBuf<'_>,
) -> Poll<io::Result<()>> {
    stream.poll_read(cx, buf).map(imp::closed_is_end)
}

macro_rules! read {
    ($type:ty) => {
        impl AsyncRead for $type {
            fn poll_read(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &mut ReadBuf<'_>,
            ) -> Poll<io::Result<()>> {
                poll_read(Pin::new(&mut self.0), cx, buf)
            }
        }
    };
}

macro_rules! write {
    ($type:ty) => {
        impl AsyncWrite for $type {
            fn poll_write(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &[u8],
            ) -> Poll<io::Result<usize>> {
                Pin::new(&mut self.0).poll_write(cx, buf)
            }

            fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
                Pin::new(&mut self.0).poll_flush(cx)
            }

            fn poll_shutdown(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<io::Result<()>> {
                Pin::new(&mut self.0).poll_shutdown(cx)
            }
        }
    };
}

read!(Stream);
read!(ReadHalf);
write!(Stream);
write!(WriteHalf);

/// 이어진 두 끝(시험용).
pub async fn pair() -> io::Result<(Stream, Stream)> {
    let (a, b) = imp::pair().await?;
    Ok((Stream(a), Stream(b)))
}
