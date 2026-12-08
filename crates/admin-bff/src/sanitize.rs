use admin_media_sanitizer::{decode_frame, encode_frame};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(debug_assertions)]
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

#[derive(Debug)]
pub struct CleanImage {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    /// 8×8 max-luminance grid as 128 hex digits (`;l=` suffix of the frame mime), when measured.
    pub luma: Option<String>,
}

#[derive(Debug)]
pub enum SanitizeFail {
    Timeout,
    Crashed,
    Rejected(&'static str),
}

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

pub fn sanitizer_peak() -> usize {
    PEAK.load(Ordering::SeqCst)
}

pub fn reset_sanitizer_peak() {
    PEAK.store(0, Ordering::SeqCst);
}

struct Flight;

impl Drop for Flight {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

fn enter_flight() -> Flight {
    let now = IN_FLIGHT.fetch_add(1, Ordering::SeqCst) + 1;
    PEAK.fetch_max(now, Ordering::SeqCst);
    Flight
}

#[cfg(debug_assertions)]
static SANITIZER_OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(debug_assertions)]
pub fn set_sanitizer_override(path: Option<PathBuf>) {
    *SANITIZER_OVERRIDE.lock().expect("sanitizer override") = path;
}

pub fn sanitizer_bin() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(path) = SANITIZER_OVERRIDE
        .lock()
        .expect("sanitizer override")
        .clone()
    {
        return path;
    }
    #[cfg(debug_assertions)]
    if let Ok(path) = std::env::var("UA_SANITIZER_BIN") {
        if !path.is_empty() {
            return PathBuf::from(path);
        }
    }
    sibling_bin("admin-media-sanitizer")
}

/// Helper binaries ship next to `admin-bff`. Under `cargo test` the running
/// executable lives in `<target>/<profile>/deps`, so the parent directory is used.
/// This respects `CARGO_TARGET_DIR` and installed layouts alike.
pub fn sibling_bin(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(name));
    let mut dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    if dir.file_name().is_some_and(|last| last == "deps") {
        dir.pop();
    }
    dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

pub async fn run_derivative(
    bin: &Path,
    bytes: &[u8],
    preset: &str,
    crop: (u32, u32, u32, u32),
) -> Result<CleanImage, SanitizeFail> {
    let mut payload = format!(
        "derv {preset} {} {} {} {}\n",
        crop.0, crop.1, crop.2, crop.3
    )
    .into_bytes();
    payload.extend_from_slice(bytes);
    run_framed(bin, &payload).await
}

pub async fn run_sanitizer(bin: &Path, bytes: &[u8]) -> Result<CleanImage, SanitizeFail> {
    run_framed(bin, bytes).await
}

async fn run_framed(bin: &Path, bytes: &[u8]) -> Result<CleanImage, SanitizeFail> {
    let _flight = enter_flight();
    let mut child = Command::new(bin)
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| SanitizeFail::Crashed)?;
    {
        let mut stdin = child.stdin.take().ok_or(SanitizeFail::Crashed)?;
        stdin
            .write_all(&encode_frame(bytes))
            .await
            .map_err(|_| SanitizeFail::Crashed)?;
    }
    let finished = timeout(Duration::from_secs(6), child.wait_with_output()).await;
    let Ok(output) = finished else {
        return Err(SanitizeFail::Timeout);
    };
    let output = output.map_err(|_| SanitizeFail::Crashed)?;
    if !output.status.success() {
        return Err(SanitizeFail::Crashed);
    }
    let payload = decode_frame(&output.stdout).ok_or(SanitizeFail::Crashed)?;
    parse_ok(payload)
}

fn parse_ok(payload: &[u8]) -> Result<CleanImage, SanitizeFail> {
    let text = std::str::from_utf8(payload).unwrap_or("");
    if let Some(rest) = text.strip_prefix("err ") {
        return Err(match rest.trim() {
            "unsupported" => SanitizeFail::Rejected("unsupported_type"),
            "bytes" => SanitizeFail::Rejected("too_large"),
            "pixels" => SanitizeFail::Rejected("too_large"),
            "side" => SanitizeFail::Rejected("too_large"),
            "preset" => SanitizeFail::Rejected("unknown_preset"),
            "crop" => SanitizeFail::Rejected("invalid_crop"),
            "empty" => SanitizeFail::Rejected("invalid_crop"),
            "decode" => SanitizeFail::Rejected("unsupported_type"),
            _ => SanitizeFail::Crashed,
        });
    }
    let Some(rest) = payload.strip_prefix(b"ok ") else {
        return Err(SanitizeFail::Crashed);
    };
    let split = rest
        .iter()
        .position(|byte| *byte == b' ')
        .ok_or(SanitizeFail::Crashed)?;
    let field = std::str::from_utf8(&rest[..split]).map_err(|_| SanitizeFail::Crashed)?;
    let (mime, luma) = match field.split_once(";l=") {
        Some((mime, grid)) if adapter_protocol::parse_luma(grid).is_some() => {
            (mime.to_owned(), Some(grid.to_ascii_lowercase()))
        }
        Some(_) => return Err(SanitizeFail::Crashed),
        None => (field.to_owned(), None),
    };
    let rest = &rest[split + 1..];
    if rest.len() < 8 {
        return Err(SanitizeFail::Crashed);
    }
    let width = u32::from_be_bytes(rest[0..4].try_into().unwrap());
    let height = u32::from_be_bytes(rest[4..8].try_into().unwrap());
    Ok(CleanImage {
        mime,
        luma,
        width,
        height,
        bytes: rest[8..].to_vec(),
    })
}

#[cfg(test)]
pub async fn run_probe(bin: &Path, command: u8) -> Result<String, SanitizeFail> {
    let mut child = Command::new(bin)
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| SanitizeFail::Crashed)?;
    {
        let mut stdin = child.stdin.take().ok_or(SanitizeFail::Crashed)?;
        stdin
            .write_all(&[command])
            .await
            .map_err(|_| SanitizeFail::Crashed)?;
    }
    let finished = timeout(Duration::from_secs(2), child.wait_with_output()).await;
    let Ok(output) = finished else {
        return Err(SanitizeFail::Timeout);
    };
    let output = output.map_err(|_| SanitizeFail::Crashed)?;
    if command == b'C' {
        return if output.status.success() {
            Err(SanitizeFail::Crashed)
        } else {
            Ok(String::new())
        };
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod probe_tests {
    use super::{run_probe, sibling_bin, SanitizeFail};
    use std::path::PathBuf;

    fn probe() -> PathBuf {
        sibling_bin("admin-media-sanitizer-probe")
    }

    #[tokio::test]
    async fn ua2_n04_probe_hang_and_crash_store_nothing() {
        let bin = probe();
        assert!(bin.exists(), "probe binary is missing at {}", bin.display());
        let hung = run_probe(&bin, b'H').await;
        assert!(matches!(hung, Err(SanitizeFail::Timeout)), "{hung:?}");
        let crashed = run_probe(&bin, b'C').await;
        assert!(
            matches!(crashed, Ok(ref text) if text.is_empty()),
            "{crashed:?}"
        );
    }

    #[tokio::test]
    async fn ua2_n05_probe_environment_is_empty() {
        let bin = probe();
        assert!(bin.exists(), "probe binary is missing at {}", bin.display());
        let printed = run_probe(&bin, b'E').await.expect("probe");
        assert!(printed.is_empty(), "env leaked: {printed}");
        assert!(!printed.contains("PATH") && !printed.contains("HOME"));
    }
}
