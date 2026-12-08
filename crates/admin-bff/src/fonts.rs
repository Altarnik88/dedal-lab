use admin_font_intake::{decode_frame, encode_frame};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

#[derive(Debug)]
pub struct PackagedFont {
    pub meta: Value,
    pub woff2: Vec<u8>,
}

#[derive(Debug)]
pub enum FontFail {
    Timeout,
    Crashed,
    Rejected(&'static str),
}

pub fn font_bin() -> PathBuf {
    if let Ok(path) = std::env::var("UA_FONT_BIN") {
        if !path.is_empty() {
            return PathBuf::from(path);
        }
    }
    crate::sanitize::sibling_bin("admin-font-intake")
}

pub async fn package_font(bin: &Path, bytes: &[u8]) -> Result<PackagedFont, FontFail> {
    let mut child = Command::new(bin)
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FontFail::Crashed)?;
    {
        let mut stdin = child.stdin.take().ok_or(FontFail::Crashed)?;
        stdin
            .write_all(&encode_frame(bytes))
            .await
            .map_err(|_| FontFail::Crashed)?;
    }
    // Wall clock a little over the intake's own CPU limit (5 s release, 30 s debug, R6 n-1).
    let wall = if cfg!(debug_assertions) { 32 } else { 6 };
    let finished = timeout(Duration::from_secs(wall), child.wait_with_output()).await;
    let Ok(output) = finished else {
        return Err(FontFail::Timeout);
    };
    let output = output.map_err(|_| FontFail::Crashed)?;
    // A CPU-limit kill (SIGXCPU at the soft limit, SIGKILL at the hard one) is "took too long",
    // not a crash.
    {
        use std::os::unix::process::ExitStatusExt;
        if matches!(output.status.signal(), Some(9) | Some(24)) {
            return Err(FontFail::Timeout);
        }
    }
    let frame = decode_frame(&output.stdout).ok_or(FontFail::Crashed)?;
    if frame.starts_with(b"err ") {
        let token = std::str::from_utf8(frame).unwrap_or("");
        return Err(match token {
            "err too_large" => FontFail::Rejected("too_large"),
            "err not_font" => FontFail::Rejected("not_font"),
            "err empty" => FontFail::Rejected("empty"),
            "err unreadable" => FontFail::Rejected("unreadable"),
            _ => FontFail::Crashed,
        });
    }
    if !output.status.success() {
        return Err(FontFail::Crashed);
    }
    let split = frame
        .iter()
        .position(|byte| *byte == b'\n')
        .ok_or(FontFail::Crashed)?;
    let meta: Value = serde_json::from_slice(&frame[..split]).map_err(|_| FontFail::Crashed)?;
    let woff2 = frame[split + 1..].to_vec();
    if !woff2.starts_with(b"wOF2") {
        return Err(FontFail::Crashed);
    }
    Ok(PackagedFont { meta, woff2 })
}

pub fn subset_bin() -> Option<std::path::PathBuf> {
    if let Ok(path) = std::env::var("UA_FONT_SUBSET") {
        let candidate = PathBuf::from(path);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let local = PathBuf::from(home).join(".local/bin/pyftsubset");
        if local.is_file() {
            return Some(local);
        }
    }
    for candidate in ["/usr/local/bin/pyftsubset", "/usr/bin/pyftsubset"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

pub async fn subset_latin_cyrillic(bytes: &[u8]) -> Result<Vec<u8>, FontFail> {
    let bin = subset_bin().ok_or(FontFail::Crashed)?;
    let dir = std::env::temp_dir().join(format!("ua-font-{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|_| FontFail::Crashed)?;
    let input = dir.join("in.bin");
    let output = dir.join("out.woff2");
    if tokio::fs::write(&input, bytes).await.is_err() {
        let _ = tokio::fs::remove_dir_all(&dir).await;
        return Err(FontFail::Crashed);
    }
    let finished = timeout(
        Duration::from_secs(8),
        Command::new(bin)
            .env_clear()
            .arg(&input)
            .arg(format!("--output-file={}", output.display()))
            .arg("--flavor=woff2")
            .arg("--unicodes=U+0000-00FF,U+0400-045F,U+0490-0491,U+04B0-04B1,U+2116,U+20BD")
            .arg("--layout-features=*")
            .arg("--no-hinting")
            .output(),
    )
    .await;
    let packed = match finished {
        Ok(Ok(result)) if result.status.success() => tokio::fs::read(&output).await.ok(),
        Ok(_) => None,
        Err(_) => None,
    };
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let Some(packed) = packed else {
        return Err(FontFail::Crashed);
    };
    if packed.starts_with(b"wOF2") {
        Ok(packed)
    } else {
        Err(FontFail::Crashed)
    }
}
