use std::io::Read;

use flate2::read::ZlibDecoder;

use crate::sfnt;

#[allow(clippy::type_complexity)]
pub fn decode(data: &[u8]) -> Option<(u32, Vec<(u32, Vec<u8>)>)> {
    if data.len() < 44 || u32::from_be_bytes(data.get(0..4)?.try_into().ok()?) != 0x774F_4646 {
        return None;
    }
    let flavor = u32::from_be_bytes(data[4..8].try_into().ok()?);
    let count = u16::from_be_bytes(data[12..14].try_into().ok()?) as usize;
    let directory = 44 + count * 20;
    if data.len() < directory {
        return None;
    }
    let mut tables = Vec::with_capacity(count);
    for index in 0..count {
        let base = 44 + index * 20;
        let name = u32::from_be_bytes(data[base..base + 4].try_into().ok()?);
        let start = u32::from_be_bytes(data[base + 4..base + 8].try_into().ok()?) as usize;
        let compressed = u32::from_be_bytes(data[base + 8..base + 12].try_into().ok()?) as usize;
        let original = u32::from_be_bytes(data[base + 12..base + 16].try_into().ok()?) as usize;
        let end = start.checked_add(compressed)?;
        let blob = data.get(start..end)?;
        let bytes = if compressed == original {
            blob.to_vec()
        } else if compressed < original {
            let mut decoder = ZlibDecoder::new(blob);
            let mut plain = Vec::new();
            decoder.read_to_end(&mut plain).ok()?;
            if plain.len() != original {
                return None;
            }
            plain
        } else {
            return None;
        };
        tables.push((name, bytes));
    }
    sfnt::accepted_flavor(flavor).then_some((flavor, tables))
}
