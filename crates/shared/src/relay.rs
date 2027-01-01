//! SSH 원격의 중계 규약(spec/03 14.1절 '중계 규약'). 앱이 띄운 `ssh`와 원격의 `ergane relay`가 표준 입출력 하나에 여러 통로를 나눠 싣는다.
//!
//! 첫 줄(`Hello`) 뒤로는 양쪽 모두 프레임만 보낸다: 통로 번호(u32) · 종류(u8) · 길이(u32) · 내용, 수는 big-endian이다.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io::{self, ErrorKind};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf,
};
use tokio::sync::{Notify, mpsc, oneshot, watch};

/// 규약 번호. 다르면 서로 알아듣지 못한다.
pub const PROTOCOL: u32 = 1;
const MARK: &str = "ERGANE-RELAY ";
/// 프레임 하나의 내용.
const FRAME: usize = 64 * 1024;
/// 통로마다 상대가 읽지 않아도 보낼 수 있는 양.
const WINDOW: usize = 1024 * 1024;

const OPEN: u8 = 0;
const DATA: u8 = 1;
const CLOSE: u8 = 2;
const ERROR: u8 = 3;
const CREDIT: u8 = 4;
const REQUEST: u8 = 5;

/// 원격 앱을 띄울 수 없는 운영체제다.
pub const UNSUPPORTED: &str = "unsupported";

/// `relay`가 처음 내는 줄의 내용.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub os: String,
    pub core_version: String,
    /// 살아 있는 데스크톱 앱.
    pub app: Option<App>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub pid: u32,
    pub version: String,
    pub home: String,
    pub client_id: String,
}

/// 상대의 첫 줄.
#[derive(Debug, PartialEq)]
pub enum Greeting {
    Hello(Hello),
    /// 규약 번호가 다르다.
    Other,
}

/// 첫 줄이 나올 때까지 읽는다. 앞의 출력(셸 배너)은 버린다. 첫 줄 없이 끝나면 `None`이다.
pub async fn greeting(from: &mut (impl AsyncBufRead + Unpin)) -> io::Result<Option<Greeting>> {
    let mut line = Vec::new();
    while from.read_until(b'\n', &mut line).await? > 0 {
        let text = String::from_utf8_lossy(&line);
        // 배너가 줄을 바꾸지 않고 끝나기도 한다.
        if let Some((_, rest)) = text.split_once(MARK)
            && let Some((number, body)) = rest.split_once(' ')
        {
            if number != PROTOCOL.to_string() {
                return Ok(Some(Greeting::Other));
            }
            return Ok(Some(Greeting::Hello(serde_json::from_str(body)?)));
        }
        line.clear();
    }
    Ok(None)
}

/// 통로가 닿을 곳.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "to", rename_all = "lowercase")]
pub enum To {
    Core,
    Desktop,
    /// 원격의 `localhost` 포트.
    Tcp {
        port: u16,
    },
}

/// 양쪽으로 흐르는 통로.
pub trait Pipe: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Pipe for T {}
pub type BoxPipe = Box<dyn Pipe>;

/// 둘을 잇는다. 어느 쪽이든 끝나면 그때까지 받은 것을 다 넘기고 함께 놓는다.
pub async fn bridge(a: impl Pipe, b: impl Pipe) {
    let (mut from_a, mut to_a) = tokio::io::split(a);
    let (mut from_b, mut to_b) = tokio::io::split(b);
    tokio::select! {
        _ = tokio::io::copy(&mut from_a, &mut to_b) => { let _ = to_b.shutdown().await; }
        _ = tokio::io::copy(&mut from_b, &mut to_a) => { let _ = to_a.shutdown().await; }
    }
}

/// 상대가 시작한 일.
enum Asked {
    Open(u32, To),
    Request(u64, String),
}

/// 표준 입출력 하나에 실은 통로들. 복제해도 같은 것이다.
#[derive(Clone)]
pub struct Mux(Arc<Inner>);

struct Inner {
    state: Mutex<State>,
    /// 보낼 것이 생겼다.
    work: Notify,
    closed: watch::Sender<bool>,
}

#[derive(Default)]
struct State {
    closed: bool,
    /// 상대가 통로를 열 수 있다(`relay` 쪽). 통로는 앱만 연다.
    accepts: bool,
    last: u32,
    channels: HashMap<u32, Channel>,
    /// 여유와 상관없이 먼저 보낼 프레임.
    first: VecDeque<Vec<u8>>,
    /// 보낼 데이터가 있는 통로. 한 프레임씩 돌아가며 보낸다.
    ready: VecDeque<u32>,
    requests: HashMap<u64, oneshot::Sender<Result<Value, String>>>,
    last_request: u64,
}

enum Peer {
    Open,
    Closed,
    Failed(String),
}

struct Channel {
    inbox: VecDeque<Vec<u8>>,
    /// 맨 앞 조각에서 읽은 자리.
    at: usize,
    /// 읽어 냈지만 아직 여유로 돌려주지 않은 양.
    eaten: usize,
    /// 상대가 더 보내도 되는 양.
    room: usize,
    outbox: Vec<u8>,
    credit: usize,
    /// `ready`에 들어 있다.
    queued: bool,
    /// 이쪽이 놓았다. 남은 것을 다 보내고 닫는다.
    left: bool,
    peer: Peer,
    reader: Option<Waker>,
    writer: Option<Waker>,
}

fn frame(id: u32, kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(9 + body.len());
    out.extend(id.to_be_bytes());
    out.push(kind);
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

fn wake(waker: &mut Option<Waker>) {
    if let Some(w) = waker.take() {
        w.wake();
    }
}

impl State {
    fn add(&mut self, id: u32) {
        let channel = Channel {
            inbox: VecDeque::new(),
            at: 0,
            eaten: 0,
            room: WINDOW,
            outbox: Vec::new(),
            credit: WINDOW,
            queued: false,
            left: false,
            peer: Peer::Open,
            reader: None,
            writer: None,
        };
        self.channels.insert(id, channel);
    }

    fn enqueue(&mut self, id: u32) {
        if let Some(c) = self.channels.get_mut(&id)
            && !c.queued
        {
            c.queued = true;
            self.ready.push_back(id);
        }
    }

    fn next_frame(&mut self) -> Option<Vec<u8>> {
        if let Some(f) = self.first.pop_front() {
            return Some(f);
        }
        while let Some(id) = self.ready.pop_front() {
            let Some(c) = self.channels.get_mut(&id) else {
                continue;
            };
            c.queued = false;
            let n = c.outbox.len().min(c.credit);
            let mut out = Vec::new();
            if n > 0 {
                out = frame(id, DATA, &c.outbox[..n]);
                c.outbox.drain(..n);
                c.credit -= n;
                wake(&mut c.writer);
            }
            if c.left && c.outbox.is_empty() {
                out.extend(frame(id, CLOSE, &[]));
                self.channels.remove(&id);
            }
            if !out.is_empty() {
                return Some(out);
            }
        }
        None
    }

    /// 상대가 통로를 끝냈다.
    fn end(&mut self, id: u32, how: Peer) {
        let Some(c) = self.channels.get_mut(&id) else {
            return;
        };
        if c.left {
            self.channels.remove(&id);
            return;
        }
        c.peer = how;
        c.outbox.clear();
        wake(&mut c.reader);
        wake(&mut c.writer);
    }

    fn receive(&mut self, id: u32, kind: u8, body: Vec<u8>) -> io::Result<Option<Asked>> {
        match kind {
            OPEN if self.accepts => {
                let to = serde_json::from_slice(&body)?;
                self.add(id);
                return Ok(Some(Asked::Open(id, to)));
            }
            DATA => {
                // 없는 통로면 이쪽이 먼저 닫은 것이다.
                if let Some(c) = self.channels.get_mut(&id) {
                    c.room = c
                        .room
                        .checked_sub(body.len())
                        .ok_or(ErrorKind::InvalidData)?;
                    if !c.left && !body.is_empty() {
                        c.inbox.push_back(body);
                        wake(&mut c.reader);
                    }
                }
            }
            CLOSE => self.end(id, Peer::Closed),
            ERROR => self.end(
                id,
                Peer::Failed(String::from_utf8_lossy(&body).into_owned()),
            ),
            CREDIT => {
                let n: [u8; 4] = body.try_into().map_err(|_| ErrorKind::InvalidData)?;
                if let Some(c) = self.channels.get_mut(&id) {
                    c.credit += u32::from_be_bytes(n) as usize;
                    if !c.outbox.is_empty() {
                        self.enqueue(id);
                    }
                }
            }
            REQUEST => {
                let v: Value = serde_json::from_slice(&body)?;
                let n = v["id"].as_u64().unwrap_or_default();
                if let Some(method) = v["method"].as_str() {
                    return Ok(Some(Asked::Request(n, method.to_owned())));
                }
                if let Some(answer) = self.requests.remove(&n) {
                    let _ = answer.send(match v["error"].as_str() {
                        Some(e) => Err(e.to_owned()),
                        None => Ok(v["result"].clone()),
                    });
                }
            }
            // 모르는 종류이거나 앱에 온 '열기'다. 규약이 어긋났다.
            _ => return Err(ErrorKind::InvalidData.into()),
        }
        Ok(None)
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("relay")
    }

    fn close(&self) {
        let mut st = self.lock();
        st.closed = true;
        st.requests.clear();
        for c in st.channels.values_mut() {
            wake(&mut c.reader);
            wake(&mut c.writer);
        }
        drop(st);
        self.closed.send_replace(true);
    }

    async fn send(&self, mut to: impl AsyncWrite + Unpin) -> io::Result<()> {
        loop {
            let next = self.lock().next_frame();
            match next {
                Some(f) => to.write_all(&f).await?,
                None => {
                    to.flush().await?;
                    self.work.notified().await;
                }
            }
        }
    }

    async fn listen(
        &self,
        mut from: impl AsyncRead + Unpin,
        asked: mpsc::UnboundedSender<Asked>,
    ) -> io::Result<()> {
        loop {
            let id = from.read_u32().await?;
            let kind = from.read_u8().await?;
            let len = from.read_u32().await? as usize;
            if len > FRAME {
                return Err(ErrorKind::InvalidData.into());
            }
            let mut body = vec![0; len];
            from.read_exact(&mut body).await?;
            let new = self.lock().receive(id, kind, body)?;
            self.work.notify_one();
            if let Some(new) = new {
                let _ = asked.send(new);
            }
        }
    }
}

impl Mux {
    /// 첫 줄을 주고받은 뒤의 입출력에 통로를 싣는다. 입력이 끝나면 모두 닫힌다.
    fn start(
        from: impl AsyncRead + Send + Unpin + 'static,
        to: impl AsyncWrite + Send + Unpin + 'static,
        accepts: bool,
    ) -> (Mux, mpsc::UnboundedReceiver<Asked>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            state: Mutex::new(State {
                accepts,
                ..State::default()
            }),
            work: Notify::new(),
            closed: watch::Sender::new(false),
        });
        let mux = Mux(inner.clone());
        let me = mux.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = inner.listen(from, tx) => {}
                _ = inner.send(to) => {}
                () = me.closed() => {}
            }
            inner.close();
        });
        (mux, rx)
    }

    /// 붙는 쪽(앱).
    pub fn attach(
        from: impl AsyncRead + Send + Unpin + 'static,
        to: impl AsyncWrite + Send + Unpin + 'static,
    ) -> Mux {
        Mux::start(from, to, false).0
    }

    /// 통로를 연다. 답을 기다리지 않는다: 그곳에 붙지 못했으면 읽을 때 그 사유로 실패한다.
    pub fn open(&self, to: To) -> Stream {
        let mut st = self.0.lock();
        st.last += 1;
        let id = st.last;
        st.add(id);
        st.first.push_back(frame(id, OPEN, &encode(&to)));
        drop(st);
        self.0.work.notify_one();
        Stream {
            mux: self.0.clone(),
            id,
        }
    }

    /// 원격 앱을 띄우고, 뜬 앱의 정보를 받는다. 실패는 그 까닭의 이름이다.
    pub async fn launch(&self) -> Result<App, String> {
        let (tx, rx) = oneshot::channel();
        {
            let mut st = self.0.lock();
            if st.closed {
                return Err("closed".into());
            }
            st.last_request += 1;
            let id = st.last_request;
            st.requests.insert(id, tx);
            let body = json!({ "id": id, "method": "app.launch" });
            st.first.push_back(frame(0, REQUEST, &encode(&body)));
        }
        self.0.work.notify_one();
        let app = rx.await.unwrap_or_else(|_| Err("closed".into()))?;
        serde_json::from_value(app).map_err(|e| e.to_string())
    }

    /// 상대와 이어진 입출력이 끝날 때까지 기다린다.
    pub async fn closed(&self) {
        let _ = self.0.closed.subscribe().wait_for(|c| *c).await;
    }

    pub fn is_closed(&self) -> bool {
        *self.0.closed.borrow()
    }

    /// 입출력을 놓는다.
    pub fn close(&self) {
        self.0.close();
    }
}

fn encode(v: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(v).expect("relay message")
}

/// 통로 하나. 한쪽 방향만 닫을 수 없다: `shutdown`은 아무 일도 하지 않고, 놓으면 쓴 것을 다 보낸 뒤 닫힌다.
pub struct Stream {
    mux: Arc<Inner>,
    id: u32,
}

impl Stream {
    /// 붙지 못했다고 알리고 닫는다.
    fn fail(self, why: &str) {
        let mut st = self.mux.lock();
        if st.channels.remove(&self.id).is_some() {
            st.first.push_back(frame(
                self.id,
                ERROR,
                &why.as_bytes()[..why.len().min(FRAME)],
            ));
        }
        drop(st);
        self.mux.work.notify_one();
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut st = self.mux.lock();
        let closed = st.closed;
        let Some(c) = st.channels.get_mut(&self.id) else {
            return Poll::Ready(Ok(()));
        };
        let before = buf.filled().len();
        while buf.remaining() > 0
            && let Some(part) = c.inbox.front()
        {
            let n = buf.remaining().min(part.len() - c.at);
            buf.put_slice(&part[c.at..c.at + n]);
            c.at += n;
            if c.at == part.len() {
                c.inbox.pop_front();
                c.at = 0;
            }
        }
        let n = buf.filled().len() - before;
        if n > 0 {
            c.eaten += n;
            // 읽을 때마다 돌려주면 작은 프레임이 오가기만 한다.
            if c.eaten >= WINDOW / 4 {
                c.room += c.eaten;
                let back = (std::mem::take(&mut c.eaten) as u32).to_be_bytes();
                st.first.push_back(frame(self.id, CREDIT, &back));
                self.mux.work.notify_one();
            }
            return Poll::Ready(Ok(()));
        }
        match &c.peer {
            Peer::Failed(why) => Poll::Ready(Err(io::Error::other(why.clone()))),
            Peer::Closed => Poll::Ready(Ok(())),
            Peer::Open if closed => Poll::Ready(Ok(())),
            Peer::Open => {
                c.reader = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut st = self.mux.lock();
        let closed = st.closed;
        let broken = || Poll::Ready(Err(ErrorKind::BrokenPipe.into()));
        let Some(c) = st.channels.get_mut(&self.id) else {
            return broken();
        };
        if closed || !matches!(c.peer, Peer::Open) {
            return broken();
        }
        let n = buf.len().min(FRAME - c.outbox.len());
        if n == 0 && !buf.is_empty() {
            c.writer = Some(cx.waker().clone());
            return Poll::Pending;
        }
        c.outbox.extend(&buf[..n]);
        st.enqueue(self.id);
        drop(st);
        self.mux.work.notify_one();
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut st = self.mux.lock();
        let Some(c) = st.channels.get_mut(&self.id) else {
            return;
        };
        if matches!(c.peer, Peer::Open) {
            c.left = true;
            c.inbox.clear();
            st.enqueue(self.id);
        } else {
            st.channels.remove(&self.id);
        }
        drop(st);
        self.mux.work.notify_one();
    }
}

/// `relay`가 도는 기기에서 통로를 잇는 방법.
pub trait Door: Send + Sync + 'static {
    fn connect(&self, to: To) -> impl Future<Output = io::Result<BoxPipe>> + Send;
    /// 앱을 띄우고 붙을 수 있을 때까지 기다린다. 실패는 까닭의 이름이다.
    fn launch(&self) -> impl Future<Output = Result<App, String>> + Send;
}

/// `relay` 노릇. 입력이 닫히면 돌아온다.
pub async fn serve(
    from: impl AsyncRead + Send + Unpin + 'static,
    mut to: impl AsyncWrite + Send + Unpin + 'static,
    hello: &Hello,
    door: impl Door,
) -> io::Result<()> {
    let line = format!("{MARK}{PROTOCOL} {}\n", serde_json::to_string(hello)?);
    to.write_all(line.as_bytes()).await?;
    to.flush().await?;
    let (mux, mut asked) = Mux::start(from, to, true);
    let door = Arc::new(door);
    while let Some(new) = asked.recv().await {
        let (door, inner) = (door.clone(), mux.0.clone());
        match new {
            Asked::Open(id, to) => {
                let stream = Stream { mux: inner, id };
                tokio::spawn(async move {
                    match door.connect(to).await {
                        Ok(there) => bridge(stream, there).await,
                        Err(e) => stream.fail(&e.to_string()),
                    }
                });
            }
            Asked::Request(id, method) => {
                tokio::spawn(async move {
                    let r = match method.as_str() {
                        "app.launch" => door.launch().await,
                        _ => Err(UNSUPPORTED.into()),
                    };
                    let body = match r {
                        Ok(app) => json!({ "id": id, "result": app }),
                        Err(e) => json!({ "id": id, "error": e }),
                    };
                    inner
                        .lock()
                        .first
                        .push_back(frame(0, REQUEST, &encode(&body)));
                    inner.work.notify_one();
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// `core`는 끝없이 보내며 보낸 양을 적고, `desktop`은 정한 만큼 보내고 닫는다.
    struct Source {
        flood: watch::Sender<usize>,
        size: usize,
    }

    impl Door for Source {
        async fn connect(&self, to: To) -> io::Result<BoxPipe> {
            let (near, mut far) = tokio::io::duplex(1024);
            let (flood, size) = (self.flood.clone(), self.size);
            tokio::spawn(async move {
                if to == To::Desktop {
                    return far.write_all(&vec![7; size]).await;
                }
                loop {
                    far.write_all(&[0; 1024]).await?;
                    flood.send_modify(|n| *n += 1024);
                }
            });
            Ok(Box::new(near))
        }

        async fn launch(&self) -> Result<App, String> {
            Err(UNSUPPORTED.into())
        }
    }

    // 잡는 결함: 읽지 않는 통로 하나(멈춘 화면의 세션 출력)가 원격 전체를 멈추거나, 그 통로의 데이터가 메모리에 끝없이 쌓인다.
    #[tokio::test]
    async fn a_channel_nobody_reads_neither_blocks_the_others_nor_piles_up() {
        let size = 3 * 1024 * 1024;
        let flood = watch::Sender::new(0);
        let door = Source {
            flood: flood.clone(),
            size,
        };
        let hello = Hello {
            os: "x".into(),
            core_version: "1".into(),
            app: None,
        };
        let (near, far) = tokio::io::duplex(4096);
        let (from, to) = tokio::io::split(far);
        tokio::spawn(async move { serve(from, to, &hello, door).await });
        let (from, to) = tokio::io::split(near);
        let mut from = tokio::io::BufReader::new(from);
        let first = greeting(&mut from).await.unwrap();
        assert!(matches!(first, Some(Greeting::Hello(h)) if h.os == "x"));
        let mux = Mux::attach(from, to);

        let _unread = mux.open(To::Core);
        flood.subscribe().wait_for(|n| *n > WINDOW).await.unwrap();
        let mut got = Vec::new();
        let mut other = mux.open(To::Desktop);
        tokio::time::timeout(Duration::from_secs(5), other.read_to_end(&mut got))
            .await
            .expect("다른 통로가 끝까지 간다")
            .unwrap();
        assert_eq!(got.len(), size);
        // 여유에 더해 프레임 하나와 중간 버퍼만큼만 앞서 나간다.
        let sent = *flood.borrow();
        assert!(sent < WINDOW + 2 * FRAME, "{sent}");
    }

    // 잡는 결함: 규약이 어긋난 상대가 보낸 것을 받아들여, 통로를 제멋대로 열거나 데이터를 메모리에 끝없이 쌓는다.
    #[tokio::test]
    async fn a_peer_that_breaks_the_protocol_is_cut_off() {
        for opens in [true, false] {
            let (near, mut far) = tokio::io::duplex(4 * FRAME);
            let (from, to) = tokio::io::split(near);
            let mux = Mux::attach(from, to);
            let mut stream = mux.open(To::Core);
            if opens {
                let open = frame(2, OPEN, &encode(&To::Core));
                far.write_all(&open).await.unwrap();
            } else {
                // 준 여유까지는 받는다.
                for _ in 0..WINDOW / FRAME {
                    let full = frame(1, DATA, &vec![0; FRAME]);
                    far.write_all(&full).await.unwrap();
                }
                stream.read_exact(&mut [0; 1]).await.unwrap();
                assert!(!mux.is_closed());
                far.write_all(&frame(1, DATA, &[0])).await.unwrap();
            }
            tokio::time::timeout(Duration::from_secs(5), mux.closed())
                .await
                .unwrap_or_else(|_| panic!("연결을 끝낸다(열기 {opens})"));
        }
    }
}
