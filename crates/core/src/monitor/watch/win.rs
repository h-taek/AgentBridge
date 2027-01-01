use std::process::Command;

/// Windows PowerShell은 통로로 내는 글을 옛 한글 인코딩으로 쓴다. 항목의 글이 깨지지 않게 UTF-8로 바꾸고 돌린다.
const UTF8: &str = "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); ";

pub fn shell(cmd: &str) -> Command {
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-Command"]);
    command.arg(format!("{UTF8}{cmd}"));
    command
}
