use std::io::{Read, Write};

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::sfnt;

pub fn encode(flavor: u32, tables: &[(u32, Vec<u8>)], total_sfnt: u32) -> Option<Vec<u8>> {
    let mut tables = tables.to_vec();
    tables.sort_by_key(|(name, _)| *name);
    let mut directory = Vec::new();
    let mut plain = Vec::new();
    for (name, data) in &tables {
        // glyf and loca go in untransformed, which WOFF2 marks as transform version 3 (null);
        // version 0 would mean the glyf transform, and browsers (OTS) reject the font (R5 WF-4).
        directory.push(if is_glyf_or_loca(*name) {
            0xC0 | 0x3F
        } else {
            0x3F
        });
        directory.extend(name.to_be_bytes());
        write_base128(&mut directory, u32::try_from(data.len()).ok()?);
        plain.extend(data);
    }
    let compressed = brotli_compress(&plain)?;
    let count = u16::try_from(tables.len()).ok()?;
    let mut header = Vec::with_capacity(48);
    header.extend(0x774F_4632u32.to_be_bytes());
    header.extend(flavor.to_be_bytes());
    header.extend(0u32.to_be_bytes());
    header.extend(count.to_be_bytes());
    header.extend(0u16.to_be_bytes());
    header.extend(total_sfnt.to_be_bytes());
    header.extend(u32::try_from(compressed.len()).ok()?.to_be_bytes());
    header.extend(1u16.to_be_bytes());
    header.extend(0u16.to_be_bytes());
    header.extend([0u8; 20]);
    let mut out = header;
    out.extend(directory);
    out.extend(compressed);
    // Decoders (woff2, OTS) read the compressed block as ending on a 4-byte boundary.
    while out.len() % 4 != 0 {
        out.push(0);
    }
    let length = u32::try_from(out.len()).ok()?;
    out[8..12].copy_from_slice(&length.to_be_bytes());
    Some(out)
}

#[allow(clippy::type_complexity)]
pub fn decode_plain(data: &[u8]) -> Option<(u32, Vec<(u32, Vec<u8>)>)> {
    if data.len() < 48 || u32::from_be_bytes(data.get(0..4)?.try_into().ok()?) != 0x774F_4632 {
        return None;
    }
    let flavor = u32::from_be_bytes(data[4..8].try_into().ok()?);
    if !sfnt::accepted_flavor(flavor) {
        return None;
    }
    let count = u16::from_be_bytes(data[12..14].try_into().ok()?) as usize;
    let mut cursor = 48usize;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let flags = *data.get(cursor)?;
        cursor += 1;
        if flags & 0x3F != 63 {
            return None;
        }
        let name = u32::from_be_bytes(data.get(cursor..cursor + 4)?.try_into().ok()?);
        cursor += 4;
        // Plain means no transform: version 3 for glyf/loca, version 0 for every other table.
        let null = if is_glyf_or_loca(name) { 0xC0 } else { 0 };
        if flags & 0xC0 != null {
            return None;
        }
        let length = read_base128(data, &mut cursor)? as usize;
        entries.push((name, length));
    }
    let mut plain = Vec::new();
    brotli::Decompressor::new(data.get(cursor..)?, 4096)
        .read_to_end(&mut plain)
        .ok()?;
    let mut tables = Vec::with_capacity(entries.len());
    let mut at = 0usize;
    for (name, length) in entries {
        let end = at.checked_add(length)?;
        tables.push((name, plain.get(at..end)?.to_vec()));
        at = end;
    }
    Some((flavor, tables))
}

/// Location of the system `woff2_decompress` tool (Debian/Ubuntu package `woff2`).
/// `UA_WOFF2_DECOMPRESS` overrides the default path.
pub fn woff2_tool() -> std::path::PathBuf {
    std::env::var_os("UA_WOFF2_DECOMPRESS")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/usr/bin/woff2_decompress"))
}

/// Transformed WOFF2 (the glyf preprocess used by subset files) is decoded by
/// `woff2_decompress`. The tool is started with an empty environment and rlimits.
#[allow(clippy::type_complexity)]
pub fn decode_with_tool(data: &[u8]) -> Option<(u32, Vec<(u32, Vec<u8>)>)> {
    let tool = woff2_tool();
    let tool = tool.as_path();
    if !tool.is_file() {
        return None;
    }
    let dir = std::env::temp_dir().join(format!(
        "ua-font-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).ok()?;
    let source = dir.join("in.woff2");
    let result = (|| {
        std::fs::write(&source, data).ok()?;
        let mut command = Command::new(tool);
        command
            .env_clear()
            .current_dir(&dir)
            .arg(&source)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        limit_child(&mut command);
        let mut child = command.spawn().ok()?;
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().ok()? {
                break status;
            }
            if started.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if !status.success() {
            return None;
        }
        let ttf = std::fs::read(dir.join("in.ttf")).ok()?;
        let (flavor, tables) = sfnt::directory(&ttf)?;
        sfnt::accepted_flavor(flavor).then_some((flavor, tables))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn is_glyf_or_loca(name: u32) -> bool {
    name == u32::from_be_bytes(*b"glyf") || name == u32::from_be_bytes(*b"loca")
}

fn brotli_compress(data: &[u8]) -> Option<Vec<u8>> {
    let mut writer = brotli::CompressorWriter::new(Vec::new(), 4096, 11, 22);
    writer.write_all(data).ok()?;
    Some(writer.into_inner())
}

fn write_base128(out: &mut Vec<u8>, mut value: u32) {
    let mut stack = [0u8; 5];
    let mut count = 0usize;
    loop {
        stack[count] = (value & 0x7F) as u8;
        count += 1;
        value >>= 7;
        if value == 0 {
            break;
        }
    }
    for index in (0..count).rev() {
        let mut byte = stack[index];
        if index != 0 {
            byte |= 0x80;
        }
        out.push(byte);
    }
}

fn read_base128(data: &[u8], cursor: &mut usize) -> Option<u32> {
    let mut value = 0u32;
    for _ in 0..5 {
        let byte = *data.get(*cursor)?;
        *cursor += 1;
        if value > (u32::MAX >> 7) {
            return None;
        }
        value = (value << 7) | u32::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

#[allow(unsafe_code)]
fn limit_child(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    unsafe {
        command.pre_exec(|| {
            crate::apply_rlimits(5, 256 * 1024 * 1024, 32)?;
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_plain, encode, write_base128};

    #[test]
    fn glyf_and_loca_carry_the_null_transform() {
        let tag = |t: &[u8; 4]| u32::from_be_bytes(*t);
        let tables = vec![
            (tag(b"head"), vec![1u8; 54]),
            (tag(b"glyf"), vec![2u8; 40]),
            (tag(b"loca"), vec![3u8; 8]),
        ];
        let out = encode(0x0001_0000, &tables, 200).unwrap();
        let mut flags = Vec::new();
        let mut cursor = 48;
        for _ in 0..3 {
            flags.push((out[cursor], &out[cursor + 1..cursor + 5]));
            cursor += 5;
            while out[cursor] & 0x80 != 0 {
                cursor += 1;
            }
            cursor += 1;
        }
        assert_eq!(flags[0], (0xFF, &b"glyf"[..]));
        assert_eq!(flags[1], (0x3F, &b"head"[..]));
        assert_eq!(flags[2], (0xFF, &b"loca"[..]));
        assert_eq!(out.len() % 4, 0, "padded to 4 bytes");
        assert_eq!(
            u32::from_be_bytes(out[8..12].try_into().unwrap()) as usize,
            out.len()
        );
        let (_, back) = decode_plain(&out).unwrap();
        assert_eq!(back.len(), 3);
        assert_eq!(back[0].1, vec![2u8; 40]);
    }

    #[test]
    fn base128_matches_the_woff2_examples() {
        let mut out = Vec::new();
        write_base128(&mut out, 0);
        assert_eq!(out, [0]);
        out.clear();
        write_base128(&mut out, 127);
        assert_eq!(out, [127]);
        out.clear();
        write_base128(&mut out, 128);
        assert_eq!(out, [0x81, 0x00]);
    }
}
