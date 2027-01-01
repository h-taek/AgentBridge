//! ConPTY로 실행 파일을 바로 띄운다(spec/03 15.4절).
//!
//! 가상 콘솔은 띄울 때 커서 위치를 묻고 답을 받을 때까지 자식의 출력을 붙든다. 화면이 붙어 있지 않아도 떠야 하므로 여기서 답하고
//! 그 물음은 출력에서 뺀다. 묻지 않게 띄울 수도 있지만, 그러면 가상 콘솔이 화면을 지우고 시작해 이어 연 세션의 앞 화면이 사라진다.
//!
//! 자식이 끝나도 가상 콘솔을 닫기 전에는 출력의 끝이 오지 않고, 닫는 동안에도 출력을 읽어 주어야 한다. 그래서 통로는 스레드 하나가
//! 끝까지 읽는다.
//! core가 비정상으로 죽으면 손잡이가 닫혀 가상 콘솔도 닫힌다.

use std::ffi::c_void;
use std::io::{self, PipeReader, PipeWriter, Read as _, Write as _};
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ergane_platform::env::Program;

use ergane_platform::path::native;
use ergane_platform::process::Group;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, PSEUDOCONSOLE_INHERIT_CURSOR,
    ResizePseudoConsole, SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::{Opened, Read, child_env, open_failed, spawn_failed};
use crate::contracts::SpawnPlan;
use crate::error::CoreError;

/// 읽은 출력을 들고 있는 조각 수. 넘으면 통로 읽기가 기다리고, 그동안 자식의 쓰기도 막힌다.
const OUTPUT_PIECES: usize = 16;
/// 끝내는 동안 자손이 남았는지 보는 간격.
const ENDED_POLL: Duration = Duration::from_millis(50);

pub fn open(plan: &SpawnPlan) -> Result<Opened, CoreError> {
    let (console_input, input) = io::pipe().map_err(open_failed)?;
    let (output, console_output) = io::pipe().map_err(open_failed)?;
    let console = Console::open(plan.cols, plan.rows, &console_input, &console_output)
        .map_err(open_failed)?;
    // 가상 콘솔이 복제해 가져갔다. 우리 쪽을 쥐고 있으면 가상 콘솔이 끝나도 출력의 끝이 오지 않는다.
    drop((console_input, console_output));
    let terminal = Terminal(Arc::new(console));
    let output = Output::start(
        output,
        input.try_clone().map_err(open_failed)?,
        terminal.0.clone(),
    )
    .map_err(open_failed)?;
    let child = Child::spawn(plan, terminal.0.clone()).map_err(spawn_failed)?;
    Ok(Opened {
        child,
        terminal,
        output,
        input: Input(input),
    })
}

fn size(cols: u16, rows: u16) -> COORD {
    let side = |n| i16::try_from(n).unwrap_or(i16::MAX);
    COORD {
        X: side(cols),
        Y: side(rows),
    }
}

fn check_hresult(result: i32) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::from_raw_os_error(result))
    } else {
        Ok(())
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// 가상 콘솔. 닫으면 비운다.
struct Console(Mutex<Option<HPCON>>);

impl Console {
    fn open(cols: u16, rows: u16, input: &PipeReader, output: &PipeWriter) -> io::Result<Console> {
        let mut console: HPCON = 0;
        // SAFETY: 살아 있는 통로 둘과 이 함수의 자리를 넘긴다.
        check_hresult(unsafe {
            CreatePseudoConsole(
                size(cols, rows),
                input.as_raw_handle(),
                output.as_raw_handle(),
                PSEUDOCONSOLE_INHERIT_CURSOR,
                &mut console,
            )
        })?;
        Ok(Console(Mutex::new(Some(console))))
    }

    /// 붙은 프로세스에 콘솔이 닫힌다고 알린다. 그 프로세스들이 모두 끝날 때까지 돌아오지 않는 Windows가 있어 따로 돌린다.
    fn close(&self) {
        let console = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(console) = console else { return };
        // SAFETY: 방금 꺼내 다른 곳에서 쓰지 않는 손잡이이고 한 번만 닫는다.
        let close = move || unsafe { ClosePseudoConsole(console) };
        if std::thread::Builder::new()
            .name("pty-close".to_owned())
            .spawn(close)
            .is_err()
        {
            close();
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.close();
    }
}

/// 버리면 가상 콘솔을 닫는다.
pub struct Terminal(Arc<Console>);

impl Terminal {
    /// 이미 닫았으면 할 일이 없다.
    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let console = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        match *console {
            // SAFETY: 잠금 안이라 아직 닫지 않은 손잡이다.
            Some(console) => {
                check_hresult(unsafe { ResizePseudoConsole(console, size(cols, rows)) })
            }
            None => Ok(()),
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.0.close();
    }
}

pub struct Child {
    process: OwnedHandle,
    pid: u32,
    group: Group,
    console: Arc<Console>,
}

impl Child {
    fn spawn(plan: &SpawnPlan, console: Arc<Console>) -> io::Result<Child> {
        let handle = console.0.lock().unwrap_or_else(PoisonError::into_inner);
        let attributes = Attributes::new(handle.ok_or(io::ErrorKind::BrokenPipe)?)?;
        let mut startup = STARTUPINFOEXW {
            lpAttributeList: attributes.list(),
            ..Default::default()
        };
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // core의 표준 입출력이 파일이나 통로로 돌려져 있으면 자식이 가상 콘솔 대신 그것을 받는다.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;

        let program = native(&plan.program);
        let mut line = command_line(&program.to_string_lossy(), &plan.args);
        let env = environment(plan);
        let mut made = PROCESS_INFORMATION::default();
        // core를 띄운 쪽이 Ctrl+C를 무시하게 해 두었으면(새 프로세스 묶음) 자식이 물려받아 중단되지 않는다.
        // SAFETY: 이 프로세스의 표시 하나를 지운다.
        unsafe { SetConsoleCtrlHandler(None, 0) };
        // SAFETY: 글은 모두 0으로 끝나고, 자리와 속성 목록은 부르는 동안 살아 있다.
        check(unsafe {
            CreateProcessW(
                wide(&program).as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env.as_ptr().cast(),
                wide(&native(&plan.cwd)).as_ptr(),
                &startup.StartupInfo,
                &mut made,
            )
        })?;
        drop(handle);
        // SAFETY: 방금 받은 손잡이 둘이고 여기서만 닫는다.
        let (process, _thread) = unsafe {
            (
                OwnedHandle::from_raw_handle(made.hProcess),
                OwnedHandle::from_raw_handle(made.hThread),
            )
        };
        Ok(Child {
            process,
            pid: made.dwProcessId,
            group: Group::of(made.dwProcessId),
            console,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn wait_end(&self) {
        // SAFETY: 살아 있는 손잡이다.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), INFINITE) };
    }

    /// `0xC000013A`처럼 큰 종료 코드는 비트 그대로 음수가 된다.
    pub fn reap(&self) -> i32 {
        let mut code = 0;
        // SAFETY: 살아 있는 손잡이와 이 함수의 자리를 넘긴다.
        match check(unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) }) {
            Ok(()) => code.cast_signed(),
            Err(e) => {
                tracing::warn!(self.pid, "자식 종료 상태를 얻지 못했다: {e}");
                1
            }
        }
    }

    /// 콘솔을 닫으면 가운데 프로세스가 먼저 끝나 그 아래를 찾을 수 없게 되므로 자손부터 찾아 둔다.
    pub fn terminate(&self) {
        self.group.hold();
        self.console.close();
    }

    /// 콘솔을 따로 연 자손은 콘솔이 닫혀도 남는다.
    pub async fn descendants_ended(&self) {
        while self.group.running() {
            tokio::time::sleep(ENDED_POLL).await;
        }
    }

    pub fn kill(&self) {
        self.group.kill();
    }
}

/// 자식을 가상 콘솔에 붙이는 속성 목록.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(console: HPCON) -> io::Result<Attributes> {
        let mut bytes = 0;
        // SAFETY: 크기만 묻는다. 이 부름은 늘 실패로 끝난다.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes) };
        let mut list = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        // SAFETY: 위에서 물은 크기의 자리다.
        check(unsafe {
            InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 1, 0, &mut bytes)
        })?;
        let list = Attributes(list);
        // SAFETY: 갖춘 목록이다. 이 속성은 값의 자리가 아니라 손잡이 자체를 받는다.
        check(unsafe {
            UpdateProcThreadAttribute(
                list.list(),
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console as *const c_void,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            )
        })?;
        Ok(list)
    }

    fn list(&self) -> *mut c_void {
        self.0.as_ptr().cast_mut().cast()
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: 갖춘 목록이고 더 쓰지 않는다.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// `이름=값` 글을 0으로 잇고 빈 글로 끝낸다.
fn environment(plan: &SpawnPlan) -> Vec<u16> {
    let mut block = Vec::new();
    for (name, value) in child_env(plan) {
        block.extend(format!("{name}={value}\0").encode_utf16());
    }
    block.push(0);
    block
}

/// `CreateProcessW`가 받는 명령줄은 끝의 0까지 32,767자다.
const COMMAND_LINE_MAX: usize = 32_000;

pub fn fits(program: &Program, args: &[String]) -> bool {
    let all = [program.lead.as_slice(), args].concat();
    command_line(&program.exe.to_string_lossy(), &all).len() <= COMMAND_LINE_MAX
}

/// 자식의 C 실행 환경이 다시 나누는 규칙(`CommandLineToArgvW`)에 맞춘 명령줄.
fn command_line(program: &str, args: &[String]) -> Vec<u16> {
    let mut line = format!("\"{program}\"");
    for arg in args {
        line.push(' ');
        quote(arg, &mut line);
    }
    line.encode_utf16().chain([0]).collect()
}

/// 큰따옴표 앞의 `\`만 이스케이프로 읽히므로 그 자리의 것만 두 배로 적는다.
fn quote(arg: &str, line: &mut String) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        line.push_str(arg);
        return;
    }
    line.push('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                line.extend(std::iter::repeat_n('\\', slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n('\\', slashes));
    line.push('"');
}

pub struct Output {
    pieces: Receiver<Vec<u8>>,
    last: Vec<u8>,
    /// 시험은 가상 콘솔 없이 통로만 읽는다.
    console: Option<Arc<Console>>,
}

impl Output {
    fn start(from: PipeReader, answers: PipeWriter, console: Arc<Console>) -> io::Result<Output> {
        Output::reading(from, answers, Some(console))
    }

    #[cfg(test)]
    pub fn of_pipe(pipe: PipeReader) -> Output {
        Output::reading(pipe, io::pipe().unwrap().1, None).unwrap()
    }

    fn reading(
        from: PipeReader,
        answers: PipeWriter,
        console: Option<Arc<Console>>,
    ) -> io::Result<Output> {
        let (to, pieces) = sync_channel(OUTPUT_PIECES);
        std::thread::Builder::new()
            .name("pty-pipe".to_owned())
            .spawn(move || read_pipe(from, answers, to))?;
        Ok(Output {
            pieces,
            last: Vec::new(),
            console,
        })
    }

    pub fn read(&mut self, timeout: Duration) -> Read<'_> {
        match self.pieces.recv_timeout(timeout) {
            Ok(piece) => {
                self.last = piece;
                Read::Data(&self.last)
            }
            Err(RecvTimeoutError::Timeout) => Read::Quiet,
            Err(RecvTimeoutError::Disconnected) => Read::End,
        }
    }

    /// 가상 콘솔을 닫는다. 남은 출력이 모두 나온 뒤 끝이 온다.
    pub fn close(&mut self) -> bool {
        if let Some(console) = &self.console {
            console.close();
        }
        true
    }
}

/// 통로를 끝까지 읽는다. 받는 쪽이 그만 읽어도 이어 읽어, 가상 콘솔이 남은 출력을 쓰느라 닫히지 못하는 일이 없게 한다.
fn read_pipe(mut from: PipeReader, mut answers: PipeWriter, to: SyncSender<Vec<u8>>) {
    let mut questions = Questions::default();
    let mut buf = vec![0; 64 * 1024];
    while let Ok(n @ 1..) = from.read(&mut buf) {
        let (output, answer) = questions.take(&buf[..n]);
        // 답은 여러 조각으로 나눠 쓰면 읽히지 않는다.
        if !answer.is_empty()
            && let Err(e) = answers.write_all(&answer)
        {
            tracing::warn!("가상 콘솔의 물음에 답하지 못했다: {e}");
        }
        if !output.is_empty() {
            let _ = to.send(output);
        }
    }
}

/// 가상 콘솔이 띄울 때 하는 물음과 답. 자식이 묻는 것에는 가상 콘솔이 스스로 답한다.
/// - 커서 위치: 가상 터미널은 띄울 때마다 비어 있으므로 늘 첫 칸이다.
/// - 단말 종류: 새 가상 콘솔만 묻는다. xterm.js와 같은 답을 한다.
const QUESTIONS: [(&[u8], &[u8]); 2] = [(b"\x1b[6n", b"\x1b[1;1R"), (b"\x1b[c", b"\x1b[?1;2c")];

/// 출력에서 물음을 한 번씩 찾아 뺀다.
struct Questions {
    left: Vec<(&'static [u8], &'static [u8])>,
    /// 물음의 앞부분일 수 있어 들고 있는 바이트.
    held: Vec<u8>,
}

impl Default for Questions {
    fn default() -> Questions {
        Questions {
            left: QUESTIONS.to_vec(),
            held: Vec::new(),
        }
    }
}

impl Questions {
    /// 물음을 뺀 출력과 보낼 답.
    fn take(&mut self, bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut output = Vec::with_capacity(bytes.len());
        let mut answer = Vec::new();
        for &b in bytes {
            if b == 0x1b {
                output.append(&mut self.held);
            } else if self.held.is_empty() {
                output.push(b);
                continue;
            }
            self.held.push(b);
            if let Some(i) = self.left.iter().position(|(ask, _)| *ask == self.held) {
                answer.extend_from_slice(self.left.remove(i).1);
                self.held.clear();
            } else if !self.left.iter().any(|(ask, _)| ask.starts_with(&self.held)) {
                output.append(&mut self.held);
            }
        }
        (output, answer)
    }
}

pub struct Input(PipeWriter);

impl Input {
    pub fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.0.write_all(data)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use super::*;
    use crate::contracts::{PtyHandle, PtyHost};
    use crate::pty_host::SystemPtyHost;
    use crate::types::SessionKind;

    // 잡는 결함: 커서 물음이 두 조각으로 와서 답하지 못해 세션이 빈 화면에 멈춘다. 물음이 화면에 나가 xterm.js가 또 답하면 그 글이
    //   입력으로 들어간다.
    // 기존 시험이 못 잡는 이유: 실제 가상 콘솔은 물음을 한 번에 보내 조각이 나지 않는다.
    // 기대값 출처: spec/03 15.4절, 커서 위치 보고(CPR)의 형식.
    // 경우: 물음과 앞부분이 같은 다른 제어 문자열 뒤에 물음이 조각나 온다.
    #[test]
    fn split_cursor_question_is_answered_once_and_hidden() {
        let mut questions = Questions::default();
        let pieces: [&[u8]; 4] = [b"\x1b[6", b"5m\x1b", b"[6", b"nhello"];
        let (mut output, mut answer) = (Vec::new(), Vec::new());
        for piece in pieces {
            let (o, a) = questions.take(piece);
            output.extend(o);
            answer.extend(a);
        }
        assert_eq!(output, b"\x1b[65mhello");
        assert_eq!(answer, b"\x1b[1;1R");
    }

    // 잡는 결함: 탭을 닫아도 하니스가 콘솔을 따로 열어 띄운 프로세스가 남아, 그 폴더를 지우지 못하고 포트를 계속 쥔다.
    // 기존 시험이 못 잡는 이유: `tests/pty.rs`는 신호를 보내는 길을 본다. 콘솔을 닫는 것만으로 끝나는 자손은 이 결함을 드러내지 않는다.
    // 기대값 출처: spec/03 15.4절.
    // 경우: 콘솔을 따로 연 자손.
    #[tokio::test]
    async fn closing_ends_a_descendant_with_its_own_console() {
        let tmp = tempfile::tempdir().unwrap();
        let system = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("System32");
        let handle = SystemPtyHost
            .spawn(SpawnPlan {
                program: system.join("WindowsPowerShell/v1.0/powershell.exe"),
                args: [
                    "-NoProfile",
                    "-Command",
                    "$p = Start-Process ping -ArgumentList '-n 120 127.0.0.1' -WindowStyle Hidden -PassThru; \"pid=$($p.Id);\"; Start-Sleep 120",
                ]
                .map(str::to_owned)
                .to_vec(),
                env: std::env::vars().collect(),
                cwd: tmp.path().to_owned(),
                cols: 80,
                rows: 24,
                kind: SessionKind::Shell,
                replay_dir: tmp.path().join("session"),
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        let pid: u32 = loop {
            let text = handle.screen_text();
            let found = text.split_once("pid=").and_then(|(_, t)| t.split_once(';'));
            if let Some((pid, _)) = found {
                break pid.parse().unwrap();
            }
            assert!(Instant::now() < deadline, "자손이 뜨지 않는다:\n{text}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(ergane_platform::process::alive(pid));

        handle.terminate().await;
        let deadline = Instant::now() + Duration::from_secs(1);
        while ergane_platform::process::alive(pid) {
            assert!(Instant::now() < deadline, "자손 {pid}가 남았다");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}
