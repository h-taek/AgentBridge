use std::path::Path;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use tokio::process::Command;

use crate::{harness::Harness, paths::HomeEnv, proc};

use super::{Ticket, normalize::iso_ms};

#[derive(Deserialize)]
struct ClaudeFile {
    #[serde(rename = "claudeAiOauth")]
    oauth: ClaudeOauth,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeOauth {
    access_token: String,
    #[serde(default, deserialize_with = "optional_string")]
    subscription_type: Option<String>,
    #[serde(default, deserialize_with = "optional_string")]
    rate_limit_tier: Option<String>,
}

#[derive(Deserialize)]
struct CodexFile {
    tokens: CodexTokens,
}

#[derive(Deserialize)]
struct CodexTokens {
    access_token: String,
    #[serde(default, deserialize_with = "optional_string")]
    account_id: Option<String>,
}

#[derive(Deserialize)]
struct AgyFile {
    token: AgyToken,
}

#[derive(Deserialize)]
struct AgyToken {
    access_token: String,
    #[serde(default)]
    expiry: serde_json::Value,
}

fn optional_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
}

fn parse_claude(raw: &[u8]) -> Option<Ticket> {
    let cred = serde_json::from_slice::<ClaudeFile>(raw).ok()?.oauth;
    let plan_name = cred.subscription_type.map(|plan| {
        let mut chars = plan.chars();
        let first = chars.next().expect("nonempty subscription");
        let base = format!("{}{}", first.to_uppercase(), chars.as_str());
        let mult = cred
            .rate_limit_tier
            .as_deref()
            .and_then(|tier| tier.rsplit_once('_'))
            .and_then(|(_, suffix)| suffix.strip_suffix('x'))
            .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
        mult.map_or_else(|| base.clone(), |digits| format!("{base} {digits}x"))
    });
    (!cred.access_token.is_empty()).then_some(Ticket {
        access_token: cred.access_token,
        plan_name,
        ..Ticket::default()
    })
}

fn parse_codex(raw: &[u8]) -> Option<Ticket> {
    let cred = serde_json::from_slice::<CodexFile>(raw).ok()?.tokens;
    (!cred.access_token.is_empty()).then_some(Ticket {
        access_token: cred.access_token,
        account_id: cred.account_id,
        ..Ticket::default()
    })
}

fn parse_agy(raw: &[u8]) -> Option<Ticket> {
    let decoded;
    let bytes = if let Some(payload) = raw.strip_prefix(b"go-keyring-base64:") {
        decoded = STANDARD.decode(payload.trim_ascii()).ok()?;
        decoded.as_slice()
    } else {
        raw
    };
    let cred = serde_json::from_slice::<AgyFile>(bytes).ok()?.token;
    (!cred.access_token.is_empty()).then_some(Ticket {
        access_token: cred.access_token,
        expires_at: iso_ms(&cred.expiry),
        ..Ticket::default()
    })
}

fn newer(first: Option<Ticket>, second: Option<Ticket>) -> Option<Ticket> {
    match (first, second) {
        (Some(a), Some(b)) if b.expires_at > a.expires_at => Some(b),
        (a, b) => a.or(b),
    }
}

async fn read_file(path: &Path, parse: fn(&[u8]) -> Option<Ticket>) -> Option<Ticket> {
    parse(&tokio::fs::read(path).await.ok()?)
}

async fn keychain(service: &str, account: Option<&str>) -> Option<Vec<u8>> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let mut command = Command::new("/usr/bin/security");
    command.args(["find-generic-password", "-s", service, "-w"]);
    if let Some(account) = account {
        command.args(["-a", account]);
    }
    let output = proc::capture(&mut command, Duration::from_secs(5))
        .await
        .ok()?;
    output.status.success().then_some(output.stdout)
}

pub(super) async fn read(harness: Harness, home: &HomeEnv) -> Option<Ticket> {
    match harness {
        Harness::Opencode | Harness::Hermes => None,
        Harness::Claude => {
            if let Some(ticket) = keychain("Claude Code-credentials", None)
                .await
                .as_deref()
                .and_then(parse_claude)
            {
                return Some(ticket);
            }
            read_file(&home.claude_dir().join(".credentials.json"), parse_claude).await
        }
        Harness::Codex => read_file(&home.codex_dir().join("auth.json"), parse_codex).await,
        Harness::Agy => {
            let path = home
                .gemini_dir()
                .join("antigravity-cli/antigravity-oauth-token");
            // agy 1.6은 `antigravity-unified`에 쓰고, 옛 항목은 만료된 채 남아 있다.
            let (unified, key, file) = tokio::join!(
                keychain("gemini", Some("antigravity-unified")),
                keychain("gemini", Some("antigravity")),
                read_file(&path, parse_agy)
            );
            let parse = |raw: Option<Vec<u8>>| raw.as_deref().and_then(parse_agy);
            newer(newer(parse(unified), parse(key)), file)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_metadata_is_optional_and_agy_prefers_later_expiry() {
        let claude = parse_claude(br#"{"claudeAiOauth":{"accessToken":"c","subscriptionType":"max","rateLimitTier":"default_claude_max_5x"}}"#).unwrap();
        assert_eq!(claude.plan_name.as_deref(), Some("Max 5x"));
        let codex = parse_codex(br#"{"tokens":{"access_token":"c","account_id":null}}"#).unwrap();
        assert!(codex.account_id.is_none());
        let older = br#"{"token":{"access_token":"old","expiry":"2026-09-07T12:00:00Z"}}"#;
        let keychain = format!("go-keyring-base64:{}", STANDARD.encode(older));
        let file = br#"{"token":{"access_token":"new","expiry":"2026-09-08T12:00:00Z"}}"#;
        assert_eq!(
            newer(parse_agy(keychain.as_bytes()), parse_agy(file))
                .unwrap()
                .access_token,
            "new"
        );
    }

    // 잡는 결함(spec/02 1.1): 자격증명 파일을 쓰거나(갱신 결과 저장) 리프레시 토큰을 읽어 쓰는 코드가 들어온다. 파일은 바이트·수정
    // 시각·폴더 구성이 그대로이고, 접근 토큰이 없으면 리프레시 토큰이 있어도 자격증명이 없는 것이다.
    #[tokio::test]
    async fn credential_files_are_only_read_and_refresh_tokens_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        type Parse = fn(&[u8]) -> Option<Ticket>;
        let files: [(&str, &str, Parse); 3] = [
            (
                "claude.json",
                r#"{"claudeAiOauth":{"accessToken":"ACCESS","refreshToken":"REFRESH-C","subscriptionType":"max"}}"#,
                parse_claude,
            ),
            (
                "codex.json",
                r#"{"tokens":{"access_token":"ACCESS","refresh_token":"REFRESH-X","id_token":"ID","account_id":"acct"}}"#,
                parse_codex,
            ),
            (
                "agy.json",
                r#"{"token":{"access_token":"ACCESS","refresh_token":"REFRESH-A","expiry":"2026-09-08T12:00:00Z"}}"#,
                parse_agy,
            ),
        ];
        let listing = || {
            let mut v: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .map(|e| {
                    let m = e.metadata().unwrap();
                    (e.file_name(), m.len(), m.modified().unwrap())
                })
                .collect();
            v.sort();
            v
        };
        for (name, body, _) in &files {
            std::fs::write(dir.path().join(name), body).unwrap();
        }
        let before = listing();
        for (name, _, parse) in &files {
            let t = read_file(&dir.path().join(name), *parse).await.unwrap();
            assert_eq!(t.access_token, "ACCESS");
            for field in [t.account_id.as_deref(), t.plan_name.as_deref()]
                .into_iter()
                .flatten()
            {
                assert!(!field.starts_with("REFRESH") && field != "ID", "{field}");
            }
        }
        assert_eq!(
            listing(),
            before,
            "읽기만 한다: 파일도 새 파일도 바뀌지 않는다"
        );
        // 접근 토큰 없이 리프레시 토큰만 있으면 자격증명이 없다.
        assert!(parse_claude(br#"{"claudeAiOauth":{"refreshToken":"R"}}"#).is_none());
        assert!(parse_codex(br#"{"tokens":{"refresh_token":"R","id_token":"I"}}"#).is_none());
        assert!(parse_agy(br#"{"token":{"refresh_token":"R"}}"#).is_none());
        assert!(
            parse_claude(br#"{"claudeAiOauth":{"accessToken":"","refreshToken":"R"}}"#).is_none()
        );
    }
}
