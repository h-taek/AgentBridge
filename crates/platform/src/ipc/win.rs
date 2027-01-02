use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::pin::Pin;
use std::ptr::null_mut;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};

use super::Endpoint;
use crate::win::{check, is_mine, my_account, wide};

/// 받는 쪽이 앞 접속을 받고 다음 자리를 여는 짧은 틈을 기다리는 한도.
const BUSY_LIMIT: Duration = Duration::from_secs(5);
const BUSY_RETRY: Duration = Duration::from_millis(5);
/// 한 번에 쓰는 크기(pipe의 버퍼와 같다). tokio는 받은 것을 모두 베껴 두고 상대가 읽기 전에 다 썼다고 답한다. 나누지 않으면 상대가
/// 멈춰 있어도 아무리 긴 글이든 다 쓴 것으로 보인다.
const PIECE: usize = 64 * 1024;

pub enum Stream {
    Server(NamedPipeServer),
    Client(NamedPipeClient),
}

pub type ReadHalf = tokio::io::ReadHalf<Stream>;
pub type WriteHalf = tokio::io::WriteHalf<Stream>;

/// 다음 접속을 받을 자리를 미리 하나 열어 둔다. 자리가 하나도 없으면 붙는 쪽이 pipe가 없다고 본다.
pub struct Listener {
    name: String,
    next: Option<NamedPipeServer>,
}

pub fn find(_sock: &Path, info: &Path) -> io::Result<Endpoint> {
    let info: serde_json::Value = serde_json::from_slice(&std::fs::read(info)?)?;
    let name = info["endpoint"]
        .as_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "endpoint가 없다"))?;
    Ok(Endpoint(name.into()))
}

pub fn published(name: &Path) -> Option<String> {
    Some(name.to_string_lossy().into_owned())
}

pub fn bind(_sock: &Path) -> io::Result<(Listener, Endpoint)> {
    loop {
        let name = format!(r"\\.\pipe\ergane-{}", crate::random::hex(16)?);
        match listen(name) {
            Ok(listening) => return Ok(listening),
            // 같은 이름이 이미 있다.
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {}
            Err(e) => return Err(e),
        }
    }
}

fn listen(name: String) -> io::Result<(Listener, Endpoint)> {
    let next = Some(open(&name, true)?);
    let endpoint = Endpoint(name.clone().into());
    Ok((Listener { name, next }, endpoint))
}

#[cfg(feature = "testing")]
pub fn bind_at(name: &Path) -> io::Result<(Listener, Endpoint)> {
    listen(name.to_string_lossy().into_owned())
}

/// 현재 사용자에게만 모든 권한을 준다. 물려받는 항목은 없다(`P`).
fn open(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let sddl = wide(&format!("D:P(A;;GA;;;{})", my_account()?));
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: 0으로 끝나는 글과 이 함수의 자리를 넘긴다.
    check(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    })?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // SAFETY: `attributes`와 그것이 가리키는 설명자는 부르는 동안 살아 있고, 그 뒤 한 번 놓는다.
    unsafe {
        let server = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&raw mut attributes).cast());
        LocalFree(descriptor);
        server
    }
}

impl Listener {
    pub async fn accept(&mut self) -> io::Result<Stream> {
        let waiting = match &mut self.next {
            Some(next) => next,
            none => none.insert(open(&self.name, false)?),
        };
        let connected = waiting.connect().await;
        // 붙자마자 떠난 자리는 다시 쓸 수 없다. 성공이든 실패든 다음 자리를 연다. 열지 못하면 다음 `accept`가 다시 연다.
        let server = self.next.take();
        self.next = open(&self.name, false).ok();
        connected?;
        Ok(Stream::Server(server.expect("방금 기다린 자리")))
    }
}

fn busy(e: &io::Error, since: Instant) -> bool {
    e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && since.elapsed() < BUSY_LIMIT
}

pub async fn connect(name: &Path) -> io::Result<Stream> {
    let since = Instant::now();
    loop {
        match ClientOptions::new().open(name) {
            Err(e) if busy(&e, since) => tokio::time::sleep(BUSY_RETRY).await,
            opened => return Ok(Stream::Client(opened?)),
        }
    }
}

pub fn connect_blocking(name: &Path) -> io::Result<std::fs::File> {
    let since = Instant::now();
    loop {
        // 받는 쪽이 이 프로세스 행세를 하지 못하게 한다(tokio의 `ClientOptions`와 같은 값).
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name)
        {
            Err(e) if busy(&e, since) => std::thread::sleep(BUSY_RETRY),
            opened => return opened,
        }
    }
}

pub fn split(stream: Stream) -> (ReadHalf, WriteHalf) {
    tokio::io::split(stream)
}

pub fn peer_is_me(stream: &Stream) -> io::Result<bool> {
    let mut pid = 0;
    // SAFETY: 살아 있는 손잡이와 이 함수의 자리를 넘긴다.
    check(unsafe {
        match stream {
            Stream::Server(s) => GetNamedPipeClientProcessId(s.as_raw_handle(), &mut pid),
            Stream::Client(c) => GetNamedPipeServerProcessId(c.as_raw_handle(), &mut pid),
        }
    })?;
    is_mine(pid)
}

/// 상대가 통로를 놓으면 소켓처럼 끝(0바이트)으로 읽는다.
pub fn closed_is_end(read: io::Result<()>) -> io::Result<()> {
    match read {
        Err(e)
            if [ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED]
                .map(|code| Some(code as i32))
                .contains(&e.raw_os_error()) =>
        {
            Ok(())
        }
        read => read,
    }
}

pub async fn pair() -> io::Result<(Stream, Stream)> {
    let (mut listener, endpoint) = bind(Path::new(""))?;
    let client = connect(endpoint.name()).await?;
    Ok((listener.accept().await?, client))
}

macro_rules! each {
    ($self:ident, $s:ident => $do:expr) => {
        match $self.get_mut() {
            Stream::Server($s) => $do,
            Stream::Client($s) => $do,
        }
    };
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        each!(self, s => Pin::new(s).poll_read(cx, buf))
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let buf = &buf[..buf.len().min(PIECE)];
        each!(self, s => Pin::new(s).poll_write(cx, buf))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        each!(self, s => Pin::new(s).poll_flush(cx))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        each!(self, s => Pin::new(s).poll_shutdown(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::wide_str;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    /// 접근 목록을 글로 읽는다.
    fn access_list(pipe: &NamedPipeServer) -> String {
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        let mut text = null_mut();
        // SAFETY: 살아 있는 손잡이와 이 함수의 자리를 넘기고, 받은 것은 읽은 뒤 놓는다.
        unsafe {
            let code = GetSecurityInfo(
                pipe.as_raw_handle(),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            assert_eq!(code, 0);
            check(ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                null_mut(),
            ))
            .unwrap();
            let list = String::from_utf16(wide_str(text)).unwrap();
            LocalFree(text.cast());
            LocalFree(descriptor);
            list
        }
    }

    // 잡는 결함: 같은 기기의 다른 계정이 core에 명령을 보낸다(기본 접근 목록은 모두에게 읽기를 준다). 두 번째 접속부터 쓰는 자리가
    // 첫 자리와 다른 목록으로 열린다.
    #[tokio::test]
    async fn only_the_current_account_may_connect() {
        let whoami = std::process::Command::new("whoami")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()
            .unwrap();
        let whoami = String::from_utf8_lossy(&whoami.stdout);
        let me = whoami.trim().rsplit('"').nth(1).unwrap();
        // Windows는 기본 관리자 계정(끝 번호 500)을 약자로 적는다. GitHub의 실행기가 이 계정이다.
        let me = if me.ends_with("-500") { "LA" } else { me };

        let (mut listener, endpoint) = bind(Path::new("")).unwrap();
        for _ in 0..2 {
            let list = access_list(listener.next.as_ref().unwrap());
            assert_eq!(list, format!("D:P(A;;FA;;;{me})"));
            let _client = connect(endpoint.name()).await.unwrap();
            listener.accept().await.unwrap();
        }
    }
}
