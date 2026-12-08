use std::io::{Read, Write};
use std::thread;
use std::time::Duration;

#[used]
static SENTINEL: [u8; 23] = *b"UA2_PROBE_SENTINEL_9f3a";

fn main() {
    let _kept = SENTINEL[0];
    let mut command = [0u8; 1];
    if std::io::stdin().read_exact(&mut command).is_err() {
        std::process::exit(2);
    }
    match command[0] {
        b'E' => {
            let mut lines = std::env::vars()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>();
            lines.sort();
            let _ = std::io::stdout().write_all(lines.join("\n").as_bytes());
        }
        b'C' => std::process::exit(9),
        // H, and any other byte (including a sanitizer length prefix), hangs until killed.
        _ => loop {
            thread::sleep(Duration::from_secs(30));
        },
    }
}
