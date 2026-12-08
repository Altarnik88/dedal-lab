use admin_font_intake::{intake, FontError, SourceFormat};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("tests/fixtures/{name}");
    std::fs::read(&path).unwrap_or_else(|_| panic!("missing {path}"))
}

#[test]
fn three_real_cyrillic_fonts_become_woff2() {
    let samples = [
        (
            "Manrope-Regular-cyrillic.woff2",
            SourceFormat::Woff2,
            "Manrope",
        ),
        ("Manrope-Regular-cyrillic.ttf", SourceFormat::Ttf, "Manrope"),
        (
            "IBMPlexMono-Regular.otf",
            SourceFormat::Otf,
            "IBM Plex Mono",
        ),
    ];
    let tool = admin_font_intake::woff2_tool();
    let require = std::env::var("UA_REQUIRE_WOFF2").ok().as_deref() == Some("1");
    for (name, format, family) in samples {
        if format == SourceFormat::Woff2 && !tool.is_file() {
            assert!(
                !require,
                "UA_REQUIRE_WOFF2=1 but {} is missing",
                tool.display()
            );
            eprintln!(
                "SKIP {name}: transformed WOFF2 input needs {} (apt install woff2)",
                tool.display()
            );
            continue;
        }
        let bytes = fixture(name);
        let got = intake(&bytes).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(got.original_format, format, "{name}");
        assert!(got.has_cyrillic, "{name} lost cyrillic");
        assert!(got.family.contains(family), "{name} family {}", got.family);
        assert!(got.woff2.starts_with(b"wOF2"), "{name}");
        assert_eq!(got.bytes_before, bytes.len(), "{name}");
        assert_eq!(got.bytes_after, got.woff2.len(), "{name}");
        assert_ne!(got.bytes_before, 0);
        assert_ne!(got.bytes_after, 0);
        eprintln!(
            "{name}: {before} -> {after} bytes, {family_got}, {range}",
            before = got.bytes_before,
            after = got.bytes_after,
            family_got = got.family,
            range = got.unicode_range
        );
    }
    let plex = intake(&fixture("IBMPlexMono-Regular.otf")).unwrap();
    assert!(plex.has_latin, "IBM Plex Mono keeps Latin");
    assert!(plex.has_cyrillic, "IBM Plex Mono keeps Cyrillic");
}

#[test]
fn the_declared_license_is_read_from_the_name_table() {
    // Plex states "SIL Open Font License, Version 1.1" in ID 13; this Manrope build only has the
    // OFL URL in ID 14, so no version is claimed for it.
    for (name, want) in [
        ("IBMPlexMono-Regular.otf", "OFL-1.1"),
        ("Manrope-Regular-cyrillic.ttf", "OFL"),
    ] {
        let got = intake(&fixture(name)).unwrap();
        assert_eq!(got.declared_license.as_deref(), Some(want), "{name}");
    }
}

#[test]
fn text_and_oversize_are_rejected_in_english() {
    let err = intake(b"this is not a font").unwrap_err();
    assert_eq!(err, FontError::NotAFont);
    assert_eq!(err.to_string(), "the file is not a font");
    let mut big = vec![0u8; admin_font_intake::MAX_BYTES + 1];
    big[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    let err = intake(&big).unwrap_err();
    assert_eq!(err, FontError::TooLarge);
    assert_eq!(err.to_string(), "file is larger than 5 MB");
    assert_eq!(intake(b"").unwrap_err().to_string(), "the file is empty");
}

#[test]
fn woff_container_is_accepted() {
    let ttf = fixture("Manrope-Regular-cyrillic.ttf");
    let woff = wrap_woff(&ttf);
    let got = intake(&woff).expect("woff");
    assert_eq!(got.original_format, SourceFormat::Woff);
    assert!(got.has_cyrillic);
    assert!(got.woff2.starts_with(b"wOF2"));
}

fn wrap_woff(sfnt: &[u8]) -> Vec<u8> {
    let flavor = u32::from_be_bytes(sfnt[0..4].try_into().unwrap());
    let count = u16::from_be_bytes(sfnt[4..6].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    out.extend(0x774F_4646u32.to_be_bytes());
    out.extend(flavor.to_be_bytes());
    out.extend(0u32.to_be_bytes());
    out.extend((count as u16).to_be_bytes());
    out.extend(0u16.to_be_bytes());
    out.extend((sfnt.len() as u32).to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out.extend(0u16.to_be_bytes());
    out.extend([0u8; 20]);
    let directory_at = out.len();
    out.resize(directory_at + count * 20, 0);
    let mut data_at = out.len();
    for index in 0..count {
        let base = 12 + index * 16;
        let tag = &sfnt[base..base + 4];
        let start = u32::from_be_bytes(sfnt[base + 8..base + 12].try_into().unwrap()) as usize;
        let length = u32::from_be_bytes(sfnt[base + 12..base + 16].try_into().unwrap()) as usize;
        let entry = directory_at + index * 20;
        out[entry..entry + 4].copy_from_slice(tag);
        out[entry + 4..entry + 8].copy_from_slice(&(data_at as u32).to_be_bytes());
        out[entry + 8..entry + 12].copy_from_slice(&(length as u32).to_be_bytes());
        out[entry + 12..entry + 16].copy_from_slice(&(length as u32).to_be_bytes());
        out.extend(&sfnt[start..start + length]);
        data_at += length;
    }
    let total = out.len() as u32;
    out[8..12].copy_from_slice(&total.to_be_bytes());
    out
}
