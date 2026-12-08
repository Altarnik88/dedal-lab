pub fn tag(value: &str) -> u32 {
    let bytes = value.as_bytes();
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

pub fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut offset = 0;
    while offset < data.len() {
        let mut chunk = [0u8; 4];
        let end = (offset + 4).min(data.len());
        chunk[..end - offset].copy_from_slice(&data[offset..end]);
        sum = sum.wrapping_add(u32::from_be_bytes(chunk));
        offset += 4;
    }
    sum
}

/// Rebuild an sfnt and set `head.checkSumAdjustment` so the file sums to `0xB1B0AFBA`.
/// The directory stores the `head` checksum taken while that field is still zero.
pub fn rebuild(flavor: u32, tables: &[(u32, Vec<u8>)]) -> Option<Vec<u8>> {
    let head = tag("head");
    let mut tables = tables.to_vec();
    tables.sort_by_key(|(name, _)| *name);
    for (name, data) in &mut tables {
        if *name == head && data.len() >= 12 {
            data[8..12].copy_from_slice(&0u32.to_be_bytes());
        }
    }
    let count = u16::try_from(tables.len()).ok()?;
    let mut power = 1u16;
    while power.saturating_mul(2) <= count {
        power = power.saturating_mul(2);
    }
    let search_range = power.saturating_mul(16);
    let entry_selector = power.trailing_zeros() as u16;
    let range_shift = count.saturating_mul(16).saturating_sub(search_range);
    let mut cursor = 12usize + tables.len() * 16;
    let mut records = Vec::with_capacity(tables.len());
    for (name, data) in &tables {
        let start = (cursor + 3) & !3;
        records.push((*name, checksum(data), start, data.len()));
        cursor = start + data.len();
    }
    let mut out = Vec::with_capacity(cursor + 4);
    out.extend(flavor.to_be_bytes());
    out.extend(count.to_be_bytes());
    out.extend(search_range.to_be_bytes());
    out.extend(entry_selector.to_be_bytes());
    out.extend(range_shift.to_be_bytes());
    for (name, sum, start, length) in &records {
        out.extend(name.to_be_bytes());
        out.extend(sum.to_be_bytes());
        out.extend(u32::try_from(*start).ok()?.to_be_bytes());
        out.extend(u32::try_from(*length).ok()?.to_be_bytes());
    }
    for ((_, data), (_, _, start, _)) in tables.iter().zip(records.iter()) {
        while out.len() < *start {
            out.push(0);
        }
        out.extend(data);
    }
    while out.len() % 4 != 0 {
        out.push(0);
    }
    let adjustment = 0xB1B0AFBAu32.wrapping_sub(checksum(&out));
    let head_at = records.iter().find(|(name, _, _, _)| *name == head)?.2;
    let at = head_at + 8;
    out.get_mut(at..at + 4)?
        .copy_from_slice(&adjustment.to_be_bytes());
    if let Some((_, data)) = tables.iter_mut().find(|(name, _)| *name == head) {
        data.get_mut(8..12)?
            .copy_from_slice(&adjustment.to_be_bytes());
    }
    Some(out)
}

#[allow(clippy::type_complexity)]
pub fn directory(data: &[u8]) -> Option<(u32, Vec<(u32, Vec<u8>)>)> {
    if data.len() < 12 {
        return None;
    }
    let flavor = u32::from_be_bytes(data[0..4].try_into().ok()?);
    let count = u16::from_be_bytes(data[4..6].try_into().ok()?) as usize;
    if data.len() < 12 + count * 16 {
        return None;
    }
    let mut tables = Vec::with_capacity(count);
    for index in 0..count {
        let base = 12 + index * 16;
        let name = u32::from_be_bytes(data[base..base + 4].try_into().ok()?);
        let start = u32::from_be_bytes(data[base + 8..base + 12].try_into().ok()?) as usize;
        let length = u32::from_be_bytes(data[base + 12..base + 16].try_into().ok()?) as usize;
        let end = start.checked_add(length)?;
        let bytes = data.get(start..end)?.to_vec();
        tables.push((name, bytes));
    }
    Some((flavor, tables))
}

pub fn accepted_flavor(flavor: u32) -> bool {
    matches!(flavor, 0x0001_0000 | 0x7472_7565 | 0x4F54_544F)
}
