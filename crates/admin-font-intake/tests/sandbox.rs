use std::io::Write;
use std::process::{Command, Stdio};

use admin_font_intake::encode_frame;

#[test]
fn process_starts_with_empty_env_and_rlimits() {
    let bin = env!("CARGO_BIN_EXE_admin-font-intake");
    std::env::set_var("UA_SHOULD_NOT_LEAK", "secret");
    let mut child = Command::new(bin)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");
    let pid = child.id();
    let mut limits = String::new();
    for _ in 0..50 {
        limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap_or_default();
        if limits.contains("Max cpu time")
            && limits
                .lines()
                .any(|line| line.contains("Max cpu time") && line.contains(" 5 "))
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let environ = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    assert!(
        !environ
            .windows(b"UA_SHOULD_NOT_LEAK".len())
            .any(|window| window == b"UA_SHOULD_NOT_LEAK"),
        "env_clear did not hide the parent secret"
    );
    assert!(
        limits.contains("Max cpu time") && limits.contains("5"),
        "{limits}"
    );
    assert!(limits.contains("Max address space"), "{limits}");
    assert!(limits.contains("Max open files"), "{limits}");
    let font = std::fs::read("tests/fixtures/Manrope-Regular-cyrillic.ttf").expect("ttf");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&encode_frame(&font))
        .unwrap();
    let output = child.wait_with_output().expect("wait");
    assert!(output.status.success(), "status {:?}", output.status);
    let frame = admin_font_intake::decode_frame(&output.stdout).expect("frame");
    let header = frame.split(|byte| *byte == b'\n').next().unwrap();
    let meta: serde_json::Value = serde_json::from_slice(header).unwrap();
    assert_eq!(meta["has_cyrillic"], true);
    assert!(meta["bytes_before"].as_u64().unwrap() > 0);
    assert!(meta["bytes_after"].as_u64().unwrap() > 0);
}
