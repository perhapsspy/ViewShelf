//! Unit tests for the library modules (moved verbatim from
//! the pre-split library.rs test module).

use super::*;

fn raw_entry(name_bytes: &[u8]) -> RawZipEntry {
    RawZipEntry {
        name_bytes: name_bytes.to_vec(),
        utf8_flag: false,
        unicode_name: None,
        method: 8,
        flags: 0,
        crc: 0,
        comp_size: 0,
        size: 0,
        local_offset: 0,
        encrypted: false,
        aes: false,
        dos_time: 0,
        is_symlink: false,
    }
}

#[test]
fn zip_name_decoding_auto() {
    // CP949 "페이지 001.jpg", Shift-JIS "ページ001.jpg",
    // GBK "第1话 封面.jpg" — raw bytes, no UTF-8 flag.
    let cp949 = vec![raw_entry(b"\xc6\xe4\xc0\xcc\xc1\xf6 001.jpg")];
    assert_eq!(decode_zip_names(&cp949), vec!["페이지 001.jpg"]);
    let sjis = vec![raw_entry(b"\x83y\x81[\x83W001.jpg")];
    assert_eq!(decode_zip_names(&sjis), vec!["ページ001.jpg"]);
    let gbk = vec![raw_entry(b"\xb5\xda1\xbb\xb0 \xb7\xe2\xc3\xe6.jpg")];
    assert_eq!(decode_zip_names(&gbk), vec!["第1话 封面.jpg"]);
    // UTF-8 without the flag still wins when valid.
    let utf8 = vec![raw_entry("페이지 001.jpg".as_bytes())];
    assert_eq!(decode_zip_names(&utf8), vec!["페이지 001.jpg"]);
    // ASCII is encoding-neutral.
    let ascii = vec![raw_entry(b"001.jpg")];
    assert_eq!(decode_zip_names(&ascii), vec!["001.jpg"]);
}

#[test]
fn seven_listing_parse() {
    let text = "7-Zip\n\nListing archive: x\n\n--\nPath = x.7z\nType = 7z\n----------\n\
                Path = 001.jpg\nFolder = -\nSize = 100\nEncrypted = +\n\n\
                Path = sub\nFolder = +\nSize = 0\nEncrypted = -\n\n\
                Path = sub\\002.jpg\nFolder = -\nSize = 200\nEncrypted = -\n";
    let entries = parse_archive_contents(text);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "001.jpg");
    assert!(entries[0].encrypted);
    assert_eq!(entries[1].name, "sub\\002.jpg");
    assert!(!entries[1].encrypted);
}

#[test]
fn password_candidates_capped() {
    let passwords: Vec<String> = (0..32).map(|i| format!("pw{i}")).collect();
    let cands = password_candidates(&None, &passwords, true);
    assert_eq!(cands.len(), MAX_AUTO_PASSWORD_CANDIDATES);
    assert_eq!(cands[0].as_deref(), Some("pw0"));
    let cands = password_candidates(&Some(Some("known".into())), &passwords, false);
    assert_eq!(cands[0], None);
    assert_eq!(cands[1].as_deref(), Some("known"));
    assert!(cands.len() <= MAX_AUTO_PASSWORD_CANDIDATES + 2);
}

#[test]
fn staging_scan_and_containment() {
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-staging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub/001.jpg"), vec![0u8; 100]).unwrap();
    let (size, link) = staging_scan(&dir, 1000);
    assert_eq!(size, 100);
    assert!(!link);
    assert!(contained_file(&dir, &dir.join("sub/001.jpg")));
    assert!(!contained_file(&dir, Path::new("/etc/hostname")));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc/hostname", dir.join("002.jpg")).unwrap();
        let (_, link) = staging_scan(&dir, 1000);
        assert!(link);
        assert!(!contained_file(&dir, &dir.join("002.jpg")));
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn extract_limits_bounded() {
    let small = extract_limits(10);
    assert!(small.output_cap < 32 * 1024 * 1024);
    assert!(small.timeout.as_secs() >= 90);
    let huge = extract_limits(u64::MAX / 2);
    assert!(huge.timeout.as_secs() <= 1800);
}

#[test]
fn parse_contents_entry_cap() {
    let mut text = String::from("----------\n");
    for i in 0..(MAX_ARCHIVE_ENTRIES + 5) {
        text.push_str(&format!("Path = {i:06}.jpg\nSize = 1\n\n"));
    }
    let (entries, truncated) = parse_archive_contents_capped(&text);
    assert!(truncated);
    assert_eq!(entries.len(), MAX_ARCHIVE_ENTRIES);
}

#[test]
fn safe_join_blocks_traversal() {
    let dest = Path::new("/tmp/dest");
    assert_eq!(
        safe_join(dest, "a/b.jpg"),
        Some(PathBuf::from("/tmp/dest/a/b.jpg"))
    );
    assert_eq!(
        safe_join(dest, "../evil.jpg"),
        Some(PathBuf::from("/tmp/dest/evil.jpg"))
    );
    assert_eq!(safe_join(dest, ".."), None);
    assert_eq!(safe_join(dest, "C:/evil.jpg"), None);
    // Trailing dot/space disguises: Win32 strips them, so each of
    // these would resolve differently than spelled. All refused,
    // including a disguised parent segment mid-path.
    for evil in [
        ".. /evil.jpg",
        ".../evil.jpg",
        ". /evil.jpg",
        "a/.. /evil.jpg",
        "a/.../evil.jpg",
        "foo./evil.jpg",
        "foo /evil.jpg",
        "evil.jpg ",
        "evil.jpg.",
        ".. \\evil.jpg",
    ] {
        assert_eq!(safe_join(dest, evil), None, "{evil:?}");
    }
    // Ordinary names with interior dots/spaces still join.
    assert_eq!(
        safe_join(dest, "제목 1.5권/001.jpg"),
        Some(PathBuf::from("/tmp/dest/제목 1.5권/001.jpg"))
    );
    assert_eq!(
        safe_join(dest, "./a/b.jpg"),
        Some(PathBuf::from("/tmp/dest/a/b.jpg"))
    );
}

/// Build a minimal ZIP in memory: (name bytes, method, data, password).
fn build_zip(entries: &[(&[u8], u16, &[u8], Option<&str>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut cd: Vec<u8> = Vec::new();
    for (name, method, data, password) in entries {
        let crc = crc32_of(data);
        let mut comp: Vec<u8> = match method {
            0 => data.to_vec(),
            8 => {
                use std::io::Write as _;
                let mut enc =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                enc.write_all(data).unwrap();
                enc.finish().unwrap()
            }
            _ => unreachable!(),
        };
        let flags: u16 = if password.is_some() { 0x0001 } else { 0 };
        if let Some(pw) = password {
            let mut crypto = ZipCrypto::new(pw.as_bytes());
            let mut plain = [0x41u8; 12];
            plain[11] = (crc >> 24) as u8;
            let mut cipher: Vec<u8> = Vec::new();
            for byte in plain.iter().chain(comp.iter()) {
                cipher.push(byte ^ crypto.decrypt_byte());
                crypto.update_keys(*byte);
            }
            comp = cipher;
        }
        let local_offset = out.len() as u32;
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // time
        out.extend_from_slice(&0u16.to_le_bytes()); // date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(name);
        out.extend_from_slice(&comp);

        cd.extend_from_slice(b"PK\x01\x02");
        cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
        cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
        cd.extend_from_slice(&flags.to_le_bytes());
        cd.extend_from_slice(&method.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes()); // extra
        cd.extend_from_slice(&0u16.to_le_bytes()); // comment
        cd.extend_from_slice(&0u16.to_le_bytes()); // disk
        cd.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        cd.extend_from_slice(&local_offset.to_le_bytes());
        cd.extend_from_slice(name);
    }
    let cd_offset = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn temp_zip(bytes: &[u8], tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "viewshelf-test-{}-{tag}.zip",
        std::process::id()
    ));
    fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn zip_parse_and_extract() {
    let page = vec![0xABu8; 5000];
    let bytes = build_zip(&[
        (b"\xc6\xe4\xc0\xcc\xc1\xf6 001.jpg", 8, &page, None), // CP949 name
        (b"002.jpg", 0, b"stored-data", None),
    ]);
    let path = temp_zip(&bytes, "plain");
    let zip = parse_zip(&path).unwrap();
    assert_eq!(zip.entries.len(), 2);
    assert_eq!(zip.entries[0].name, "페이지 001.jpg");
    let mut out: Vec<u8> = Vec::new();
    zip_extract_entry(&path, &zip.entries[0], None, &mut out, &|| false).unwrap();
    assert_eq!(out, page);
    let mut out: Vec<u8> = Vec::new();
    zip_extract_entry(&path, &zip.entries[1], None, &mut out, &|| false).unwrap();
    assert_eq!(out, b"stored-data");
    let _ = fs::remove_file(&path);
}

#[test]
fn zipcrypto_passwords() {
    let bytes = build_zip(&[(b"001.jpg", 8, b"secret page data", Some("hunter2"))]);
    let path = temp_zip(&bytes, "crypto");
    let zip = parse_zip(&path).unwrap();
    assert!(zip.entries[0].encrypted);
    let mut out: Vec<u8> = Vec::new();
    let err = zip_extract_entry(&path, &zip.entries[0], None, &mut out, &|| false)
        .unwrap_err();
    assert!(err.password);
    let mut out: Vec<u8> = Vec::new();
    let err = zip_extract_entry(&path, &zip.entries[0], Some("wrong"), &mut out, &|| false)
        .unwrap_err();
    assert!(err.password);
    let mut out: Vec<u8> = Vec::new();
    zip_extract_entry(&path, &zip.entries[0], Some("hunter2"), &mut out, &|| false).unwrap();
    assert_eq!(out, b"secret page data");
    let _ = fs::remove_file(&path);
}
#[test]
fn seven_listing_real_format_golden() {
    // Shape of real 7-Zip 26.x `-slt` output (from documented
    // samples), NOT the QA fake's reduced field set:
    // - 7z format: no Folder field, Attributes = D.... for folders
    // - extra fields (Modified/CRC/Method/Block/...) interleaved
    let text = "7-Zip 26.06 (x64) : Copyright (c) 1999-2026 Igor Pavlov\r\n\r\nScanning the drive for archives:\r\n1 file, 12345 bytes (13 KiB)\r\n\r\nListing archive: book.7z\r\n\r\n--\r\nPath = book.7z\r\nType = 7z\r\nPhysical Size = 12345\r\nHeaders Size = 200\r\nMethod = LZMA2:26\r\nSolid = +\r\nBlocks = 1\r\n\r\n----------\r\nPath = folder\r\nSize = 0\r\nPacked Size = 0\r\nModified = 2026-01-01 00:00:00\r\nAttributes = D....\r\nCRC = \r\nEncrypted = -\r\nMethod = Copy\r\nBlock = \r\n\r\nPath = folder\\001.jpg\r\nSize = 1000\r\nPacked Size = 900\r\nModified = 2026-01-01 00:00:00\r\nAttributes = ....A\r\nCRC = DEADBEEF\r\nEncrypted = -\r\nMethod = LZMA2:26\r\nBlock = 0\r\n\r\nPath = folder\\002.jpg\r\nSize = 2000\r\nPacked Size = 1900\r\nAttributes = ....A\r\nEncrypted = +\r\nMethod = LZMA2:26\r\nBlock = 0\r\n";
    let entries = parse_archive_contents(text);
    assert_eq!(entries.len(), 2, "folder entry must be excluded: {entries:?}");
    assert_eq!(entries[0].name, "folder\\001.jpg");
    assert_eq!(entries[0].size, 1000);
    assert!(!entries[0].encrypted);
    assert!(entries[1].encrypted);
}

#[test]
fn rar_listing_real_format_golden() {
    // RAR -slt shape: Multivolume header, Folder/Encrypted/Solid/
    // Split Before/After fields per entry.
    let text = "Listing archive: book.part1.rar\n\n--\nPath = book.part1.rar\nType = Rar5\nPhysical Size = 9999\nMultivolume = +\nVolumes = 3\n\n----------\nPath = 001.jpg\nFolder = -\nSize = 1000\nPacked Size = 900\nAttributes = ..A....\nEncrypted = -\nSolid = -\nSplit Before = -\nSplit After = -\nCRC = 12345678\nMethod = v6:20\n\nPath = 002.jpg\nFolder = -\nSize = 2000\nPacked Size = 1900\nEncrypted = +\nSolid = +\nSplit Before = -\nSplit After = +\n";
    let entries = parse_archive_contents(text);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].size, 2000);
    assert!(entries[1].encrypted);
}

#[test]
fn tar_listing_real_format_golden() {
    // tar -slt shape: Folder/Mode/User/Group, no Encrypted field.
    let text = "Listing archive: book.tar\n\n--\nPath = book.tar\nType = tar\nPhysical Size = 20480\nCode Page = UTF-8\n\n----------\nPath = dir\nFolder = +\nSize = 0\nModified = 2026-01-01 00:00:00\nMode = drwxr-xr-x\nUser = user\nGroup = group\n\nPath = dir/001.jpg\nFolder = -\nSize = 1000\nMode = -rw-r--r--\n";
    let entries = parse_archive_contents(text);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "dir/001.jpg");
    assert!(!entries[0].encrypted);
}

#[test]
fn page_request_max_dim_serde() {
    // Older frontend / QA JSON without maxDim keeps working.
    let req: PageRequest =
        serde_json::from_str(r#"{"index":1,"entry":"001.jpg","size":10}"#).unwrap();
    assert_eq!(req.max_dim, None);
    let req: PageRequest =
        serde_json::from_str(r#"{"index":1,"entry":"001.jpg","size":10,"maxDim":2048}"#)
            .unwrap();
    assert_eq!(req.max_dim, Some(2048));
}

fn downscale_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-downscale-{}-{tag}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn downscale_large_jpeg_and_reuse() {
    let dir = downscale_test_dir("jpeg");
    let original = dir.join("page-000001.jpg");
    image::RgbImage::from_pixel(3000, 2000, image::Rgb([200, 30, 30]))
        .save(&original)
        .unwrap();
    let (served, written) = maybe_downscale(&original, 1000);
    assert!(written > 0);
    assert_eq!(served, dir.join("page-000001.d1000.jpg"));
    assert_eq!(image::image_dimensions(&served).unwrap(), (1000, 667));
    // Second call reuses the cached copy, writes nothing.
    let (served2, written2) = maybe_downscale(&original, 1000);
    assert_eq!(served2, served);
    assert_eq!(written2, 0);
    // Long side within 1.5x of the bound: original served.
    let (served3, _) = maybe_downscale(&original, 2000);
    assert_eq!(served3, original);
    // Absurd bound: original served.
    let (served4, _) = maybe_downscale(&original, 0);
    assert_eq!(served4, original);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn downscale_skips_alpha_apng_gif() {
    let dir = downscale_test_dir("skip");
    // PNG with real alpha: original (JPEG would flatten it).
    let alpha = dir.join("page-000001.png");
    image::RgbaImage::from_pixel(3000, 2000, image::Rgba([200, 30, 30, 128]))
        .save(&alpha)
        .unwrap();
    assert_eq!(maybe_downscale(&alpha, 1000).0, alpha);
    // Opaque PNG: downscaled.
    let opaque = dir.join("page-000002.png");
    image::RgbImage::from_pixel(3000, 2000, image::Rgb([30, 30, 200]))
        .save(&opaque)
        .unwrap();
    let (served, _) = maybe_downscale(&opaque, 1000);
    assert_eq!(served, dir.join("page-000002.d1000.jpg"));
    // APNG (acTL chunk injected after IHDR): original.
    let apng = dir.join("page-000003.png");
    let mut bytes = fs::read(&opaque).unwrap();
    let ihdr_end = 8 + 4 + 4 + 13 + 4; // sig + len/type/data/crc
    let mut actl: Vec<u8> = Vec::new();
    actl.extend_from_slice(&8u32.to_be_bytes());
    actl.extend_from_slice(b"acTL");
    actl.extend_from_slice(&[0; 8]); // num_frames + num_plays
    actl.extend_from_slice(&[0; 4]); // crc (unchecked by the sniff)
    bytes.splice(ihdr_end..ihdr_end, actl);
    fs::write(&apng, &bytes).unwrap();
    assert!(png_is_animated(&apng));
    assert_eq!(maybe_downscale(&apng, 1000).0, apng);
    // GIF: always original (may be animated).
    let gif = dir.join("page-000004.gif");
    image::RgbImage::from_pixel(3000, 2000, image::Rgb([30, 200, 30]))
        .save(&gif)
        .unwrap();
    assert_eq!(maybe_downscale(&gif, 1000).0, gif);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn webp_animation_sniff() {
    let dir = downscale_test_dir("webp");
    // Crafted RIFF: VP8X with the animation flag set.
    let mut bytes: Vec<u8> = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(b"WEBP");
    bytes.extend_from_slice(b"VP8X");
    bytes.extend_from_slice(&10u32.to_le_bytes());
    bytes.extend_from_slice(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let anim = dir.join("anim.webp");
    fs::write(&anim, &bytes).unwrap();
    assert!(webp_is_animated_or_alpha(&anim));
    // VP8X without animation/alpha flags: eligible.
    bytes[20] = 0;
    let still = dir.join("still.webp");
    fs::write(&still, &bytes).unwrap();
    assert!(!webp_is_animated_or_alpha(&still));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn get_pages_applies_max_dim() {
    // End to end through the built-in ZIP path: a 3000px page
    // requested with max_dim=1000 is served as the display copy;
    // without max_dim the extracted original is served.
    let dir = downscale_test_dir("e2e");
    let mut jpeg: Vec<u8> = Vec::new();
    image::RgbImage::from_pixel(3000, 2000, image::Rgb([200, 30, 30]))
        .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
        .unwrap();
    let bytes = build_zip(&[(b"001.jpg", 0, &jpeg, None)]);
    let archive = dir.join("book.zip");
    fs::write(&archive, &bytes).unwrap();
    let cache = dir.join("cache");
    let req = PageRequest {
        index: 0,
        entry: "001.jpg".into(),
        size: jpeg.len() as u64,
        max_dim: Some(1000), force: false,
    };
    let got = get_archive_pages(&archive, &cache, &[req], &|| false, false).unwrap();
    assert_eq!(got.len(), 1);
    assert!(got[0].path.as_ref().unwrap().to_string_lossy().ends_with(".d1000.jpg"), "{:?}", got[0].path);
    assert_eq!(image::image_dimensions(got[0].path.as_ref().unwrap()).unwrap(), (1000, 667));
    let req = PageRequest {
        index: 0,
        entry: "001.jpg".into(),
        size: jpeg.len() as u64,
        max_dim: None, force: false,
    };
    let got = get_archive_pages(&archive, &cache, &[req], &|| false, false).unwrap();
    assert!(got[0].path.as_ref().unwrap().to_string_lossy().ends_with("page-000000.jpg"), "{:?}", got[0].path);
    let _ = fs::remove_dir_all(&dir);
}

fn test_item(name: &str, file_name: &str) -> Item {
    let (tags, title) = parse_name_tags(name);
    Item {
        id: format!("C:/lib/{file_name}"),
        name: name.to_string(),
        file_name: file_name.to_string(),
        path: format!("C:/lib/{file_name}"),
        kind: "archive".to_string(),
        ext: ".zip".to_string(),
        size: Some(1024),
        mtime: 0.0,
        self_images: false,
        tags,
        title,
        entry_prefix: None,
        page_count: None,
        nested_entry: None,
        metadata: None,
        rating: 0,
        flag: String::new(),
        paired_jpeg: false,
    }
}

#[test]
fn folder_index_sections_match_display_order() {
    let items = vec![
        test_item("[나작가] 가나다 1", "[나작가] 가나다 1.zip"),
        test_item("[가작가] 하하 1", "[가작가] 하하 1.zip"),
        test_item("Apple 1", "Apple 1.zip"),
        test_item("123 시작", "123 시작.zip"),
        test_item("까치 1", "까치 1.zip"),
    ];
    // Title asc: 123(#) -> 가나다/까치(ㄱ, folded) -> 하하(ㅎ) -> Apple(A).
    let (total, sections) = build_folder_index(&items, "title", "asc", true);
    assert_eq!(total, 5);
    assert_eq!(sections, vec![
        ("#".to_string(), 0), ("ㄱ".to_string(), 1),
        ("ㅎ".to_string(), 3), ("A".to_string(), 4),
    ]);
    // Desc reverses displayed order and section starts.
    let (_, sections) = build_folder_index(&items, "title", "desc", true);
    assert_eq!(sections[0], ("A".to_string(), 0));
    assert_eq!(sections.last().unwrap(), &("#".to_string(), 4));
    // Author: untagged front block is one # section.
    let (_, sections) = build_folder_index(&items, "author", "asc", true);
    assert_eq!(sections[0], ("#".to_string(), 0));
    assert!(sections.iter().any(|(g, i)| g == "ㄱ" && *i == 3));
    assert!(sections.iter().any(|(g, i)| g == "ㄴ" && *i == 4));
    // Filename basis keys by raw name (bracket -> #).
    let (_, sections) = build_folder_index(&items, "filename", "asc", true);
    assert_eq!(sections[0].0, "#");
    assert_eq!(index_group_for_key("까치"), "ㄱ");
    assert_eq!(index_group_for_key(""), "#");
}

#[test]
fn collect_folder_index_names_covers_whole_folder() {
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-index-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("하위폴더")).unwrap();
    for name in ["가나다.zip", "하하.zip", "Apple.zip", "123.zip",
                 "분할.part1.rar", "분할.part2.rar", "메모.txt"] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    let index = collect_folder_index_names(&dir, "title", "asc", true, &|| false)
        .expect("name collection");
    assert!(!index.complete);
    // 4 archives + 1 split set + 1 tentative container + 1 txt book.
    assert_eq!(index.total, 7);
    assert_eq!(index.entry_count, 8);
    assert!(index.sections.iter().any(|(g, _)| g == "ㄱ"));
    assert!(index.sections.iter().any(|(g, _)| g == "A"));
    let (path, mtime, count) = folder_index_probe(&dir);
    assert_eq!(count, 8);
    assert_eq!(mtime, index.folder_mtime);
    assert!(path.ends_with(dir.file_name().unwrap()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cover_progressive_preview_then_full_and_720_reuse() {
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-cover-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let book = dir.join("book");
    fs::create_dir_all(&book).unwrap();
    let img = image::RgbImage::from_pixel(1200, 1600, image::Rgb([40, 90, 160]));
    img.save(book.join("001.jpg")).unwrap();
    crate::db::shutdown_for_test();
    crate::db::init(&dir.join("viewshelf.db"));
    crate::db::set_policy(crate::db::ThumbPolicy::default());
    let mut item = test_item("표지책", "표지책");
    item.kind = "folder".to_string();
    item.path = book.to_string_lossy().into_owned();
    item.id = item.path.clone();
    let cache = dir.join("cache");
    let (preview_url, quality) =
        cover_for_stage(&item, &cache, 0, &|| false, "preview").unwrap();
    assert_eq!(quality, "preview");
    let stem = cover_key_stem(&item);
    assert!(crate::db::get_thumb(&format!("{stem}:160")).is_some());
    // One decode generates both sizes: the full row already exists,
    // so the upgrade below is a DB hit, not a second decode.
    assert!(crate::db::get_thumb(&format!("{stem}:480")).is_some());
    let (full_url, quality) =
        cover_for_stage(&item, &cache, 0, &|| false, "full").unwrap();
    assert_eq!(quality, "full");
    assert!(full_url.len() > preview_url.len(), "480 row bigger than 160 preview");
    assert!(crate::db::get_thumb(&format!("{stem}:480")).is_some());
    // Preview row is kept (LRU-managed): deleting it on every full
    // hit would add two write queries per cover view.
    // Existing 720 row from an older build is reused as full, never
    // regenerated just because the target size dropped to 480.
    crate::db::delete_thumb(&format!("{stem}:480"));
    let mut legacy720 = vec![0xFFu8, 0xD8, 0xFF, 0xE0];
    legacy720.resize(62, 9);
    legacy720.extend_from_slice(&[0xFF, 0xD9]);
    crate::db::put_thumb(&format!("{stem}:720"), "cover", &legacy720);
    let (_, quality) =
        cover_for_stage(&item, &cache, 0, &|| false, "preview").unwrap();
    assert_eq!(quality, "full", "720 row satisfies preview stage as full");
    assert!(crate::db::get_thumb(&format!("{stem}:480")).is_none(),
        "no regeneration forced");
    // Poisoned rows (non-displayable bytes under every key) are
    // deleted and regenerated, never served as a blank cover.
    crate::db::delete_thumb(&format!("{stem}:720"));
    crate::db::delete_thumb(&format!("{stem}:160"));
    crate::db::put_thumb(&format!("{stem}:480"), "cover", &vec![0xABu8; 64]);
    let (url, quality) =
        cover_for_stage(&item, &cache, 0, &|| false, "preview").unwrap();
    assert_eq!(quality, "preview");
    assert!(url.starts_with("data:image/jpeg;base64,"));
    let regenerated = crate::db::get_thumb(&format!("{stem}:480")).unwrap();
    assert!(valid_thumb_bytes(&regenerated), "480 row regenerated");
    crate::db::shutdown_for_test();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn webp_thumbnail_variants() {
    // v2.5.0: cover thumbnails failed for some WebP books. Variants
    // verified: lossless alpha, mislabeled extension (WebP bytes in
    // a .jpg entry — extension-based decoding rejected these), and
    // an undecodable original over the old 1MB fallback cap.
    let dir = downscale_test_dir("webp-thumb");
    // Lossless alpha WebP via the image crate encoder.
    let alpha = dir.join("alpha.webp");
    image::RgbaImage::from_pixel(800, 1200, image::Rgba([200, 100, 50, 128]))
        .save(&alpha)
        .unwrap();
    let thumb = thumbnail_bytes_for(&alpha, 480, 640).expect("alpha webp thumb");
    assert!(thumb.starts_with(&[0xFF, 0xD8]), "jpeg thumbnail");
    // Same bytes under a .jpg name: magic-byte decoding must win.
    let mislabeled = dir.join("001.jpg");
    fs::copy(&alpha, &mislabeled).unwrap();
    let thumb = thumbnail_bytes_for(&mislabeled, 480, 640)
        .expect("mislabeled webp thumb");
    assert!(thumb.starts_with(&[0xFF, 0xD8]), "jpeg thumbnail");
    assert!(decode_image_file(&mislabeled).is_some());
    // Undecodable 2MB original with displayable magic: stored as-is
    // (cap is the DB row ceiling, not the old 1MB), so the cell is
    // not left blank.
    let big = dir.join("big.webp");
    let mut big_bytes = b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec();
    big_bytes.resize(2 * 1024 * 1024, 0);
    fs::write(&big, &big_bytes).unwrap();
    let stored = thumbnail_bytes_for(&big, 480, 640).expect("original fallback");
    assert_eq!(stored.len(), 2 * 1024 * 1024);
    // Non-displayable bytes are never stored as a thumbnail: a
    // poisoned row would blank the cell forever.
    let garbage = dir.join("garbage.webp");
    fs::write(&garbage, vec![0xAB; 2 * 1024 * 1024]).unwrap();
    assert!(thumbnail_bytes_for(&garbage, 480, 640).is_none());
    assert!(original_data_url(&garbage).is_none());
    // Undecodable but displayable and over the DB ceiling: still
    // served as a data: URL (never a raw path).
    let huge = dir.join("huge.webp");
    let mut huge_bytes = b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec();
    huge_bytes.resize(6 * 1024 * 1024, 0);
    fs::write(&huge, &huge_bytes).unwrap();
    assert!(thumbnail_bytes_for(&huge, 480, 640).is_none());
    let url = original_data_url(&huge).expect("data url fallback");
    assert!(url.starts_with("data:image/webp;base64,"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn truncated_cover_bytes_are_not_valid_thumbs() {
    // A cancelled cover extraction left truncated WebP bytes that
    // magic-only validation stored as a "full" thumbnail; the
    // blank cell survived regeneration. Container completeness
    // (RIFF declared size, JPEG EOI, PNG IEND) now rejects them.
    let dir = downscale_test_dir("truncated-thumb");
    let webp = dir.join("page.webp");
    image::RgbaImage::from_pixel(800, 1200, image::Rgba([200, 100, 50, 128]))
        .save(&webp)
        .unwrap();
    let bytes = fs::read(&webp).unwrap();
    assert!(valid_thumb_bytes(&bytes), "complete webp");
    let truncated = &bytes[..bytes.len() / 2];
    assert!(!valid_thumb_bytes(truncated), "truncated webp rejected");
    let truncated_path = dir.join("truncated.webp");
    fs::write(&truncated_path, truncated).unwrap();
    assert!(thumbnail_bytes_for(&truncated_path, 480, 640).is_none(),
        "truncated original is not stored as a thumbnail");
    assert!(original_data_url(&truncated_path).is_none());
    let mut jpeg = vec![0xFFu8, 0xD8, 0xFF, 0xE0];
    jpeg.resize(64, 9);
    assert!(!valid_thumb_bytes(&jpeg), "jpeg without EOI rejected");
    jpeg.extend_from_slice(&[0xFF, 0xD9]);
    assert!(valid_thumb_bytes(&jpeg), "jpeg with EOI accepted");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn poisoned_partial_cover_extraction_is_reextracted() {
    // Seed the exact failure: cache/covers/<key>/cover.webp holds
    // half of the first entry (cancelled extraction). The next
    // cover request must re-extract instead of reusing it, and a
    // first page that cannot thumbnail falls back to page two.
    let dir = downscale_test_dir("poisoned-cover");
    let page = dir.join("001.webp");
    image::RgbaImage::from_pixel(800, 1200, image::Rgba([30, 120, 200, 255]))
        .save(&page)
        .unwrap();
    let webp_bytes = fs::read(&page).unwrap();
    let archive = dir.join("book.zip");
    fs::write(
        &archive,
        stored_zip(&[("001.webp", &webp_bytes), ("002.webp", &webp_bytes)]),
    )
    .unwrap();
    crate::db::shutdown_for_test();
    crate::db::init(&dir.join("viewshelf.db"));
    crate::db::set_policy(crate::db::ThumbPolicy::default());
    let mut item = test_item("웹피책", "웹피책.zip");
    item.path = archive.to_string_lossy().into_owned();
    item.id = item.path.clone();
    let cache = dir.join("cache");
    // Poison the extracted-cover cache with a truncated file.
    let key = format!("{}-{}", cache_key(&archive), fnv1a_hex(""));
    let dest = cache.join("covers").join(&key);
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("cover.webp"), &webp_bytes[..webp_bytes.len() / 2]).unwrap();
    let (url, _quality) =
        cover_for_stage(&item, &cache, 0, &|| false, "preview")
            .expect("cover regenerated from re-extraction");
    assert!(url.starts_with("data:image/jpeg;base64,"), "real thumbnail");
    // Regeneration also drops the extracted dirs, not just DB rows.
    let dest2 = cache.join("covers").join(&key);
    fs::create_dir_all(&dest2).unwrap();
    fs::write(dest2.join("cover.webp"), b"partial").unwrap();
    delete_extracted_cover_dirs(&item, &cache);
    assert!(!dest2.exists(), "extracted cover dir removed on refresh");
    crate::db::shutdown_for_test();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cover_falls_back_to_next_page() {
    // First page undecodable and too large to serve as-is; the
    // second page becomes the cover instead of a blank cell.
    let dir = downscale_test_dir("cover-next-page");
    let mut garbage = b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec();
    garbage.resize(17 * 1024 * 1024, 0);
    let page = dir.join("002.jpg");
    image::RgbImage::from_pixel(800, 1200, image::Rgb([200, 30, 30]))
        .save(&page)
        .unwrap();
    let jpeg_bytes = fs::read(&page).unwrap();
    let archive = dir.join("book.zip");
    fs::write(
        &archive,
        stored_zip(&[("001.webp", &garbage), ("002.jpg", &jpeg_bytes)]),
    )
    .unwrap();
    crate::db::shutdown_for_test();
    crate::db::init(&dir.join("viewshelf.db"));
    crate::db::set_policy(crate::db::ThumbPolicy::default());
    let mut item = test_item("다음페이지", "다음페이지.zip");
    item.path = archive.to_string_lossy().into_owned();
    item.id = item.path.clone();
    let cache = dir.join("cache");
    let (url, _quality) =
        cover_for_stage(&item, &cache, 0, &|| false, "preview")
            .expect("second page cover");
    assert!(url.starts_with("data:image/jpeg;base64,"));
    crate::db::shutdown_for_test();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scan_stream_parallel_batches() {
    // Many subfolders + archives: parallel classification must
    // preserve the full item set and emit progressively.
    let dir = downscale_test_dir("scan-parallel");
    for i in 0..60 {
        let sub = dir.join(format!("책{i:03}"));
        fs::create_dir_all(&sub).unwrap();
        image::RgbImage::from_pixel(10, 10, image::Rgb([1, 2, 3]))
            .save(sub.join("001.jpg"))
            .unwrap();
    }
    for i in 0..40 {
        fs::write(dir.join(format!("아카이브{i:03}.zip")), b"PK\x03\x04").unwrap();
    }
    let mut chunks = 0usize;
    let mut items = 0usize;
    let total = scan_folder_stream(&dir, &|| false, &mut |chunk| {
        chunks += 1;
        items += chunk.len();
    });
    assert_eq!(total, 100);
    assert_eq!(items, 100);
    assert!(chunks > 1, "progressive emission, got {chunks} chunks");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scan_first_chunk_is_name_known_items() {
    // Phase A: archives emit before any subfolder classification,
    // so first paint never waits on subfolder reads (NAS).
    let dir = downscale_test_dir("scan-first-chunk");
    for i in 0..30 {
        let sub = dir.join(format!("시리즈{i:02}"));
        fs::create_dir_all(&sub).unwrap();
        for v in 0..5 {
            fs::write(sub.join(format!("{v}권.zip")), b"PK\x03\x04").unwrap();
        }
    }
    for i in 0..10 {
        fs::write(dir.join(format!("책{i}.zip")), b"PK\x03\x04").unwrap();
    }
    let mut first: Vec<String> = Vec::new();
    let total = scan_folder_stream(&dir, &|| false, &mut |chunk| {
        if first.is_empty() {
            first = chunk.iter().map(|i| i.kind.clone()).collect();
        }
    });
    assert_eq!(total, 40);
    assert!(!first.is_empty());
    assert!(first.iter().all(|k| k == "archive"),
        "first chunk must be name-known archives, got {first:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn archive_listing_rows_dirs_and_cap() {
    let contents = ArchiveContents {
        entries: vec![
            ContentEntry { name: "sub\\002.jpg".to_string(), size: 200, encrypted: true, is_symlink: false },
            ContentEntry { name: "001.jpg".to_string(), size: 100, encrypted: false, is_symlink: false },
            ContentEntry { name: "sub/deep/003.png".to_string(), size: 300, encrypted: false, is_symlink: false },
        ],
        folders: vec!["empty".to_string(), "sub\\".to_string()],
        zip: None,
    };
    let listing = build_archive_listing(&contents);
    assert!(!listing.truncated);
    assert!(listing.encrypted);
    assert_eq!(listing.total, 6); // 3 files + empty + sub + sub/deep
    let names: Vec<(&str, bool)> = listing
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.is_dir))
        .collect();
    assert_eq!(
        names,
        vec![
            ("001.jpg", false),
            ("empty", true),
            ("sub", true),
            ("sub/002.jpg", false),
            ("sub/deep", true),
            ("sub/deep/003.png", false),
        ]
    );
    let encrypted_row = listing.entries.iter().find(|e| e.name == "sub/002.jpg").unwrap();
    assert!(encrypted_row.encrypted);
    assert_eq!(encrypted_row.size, 200);

    // Return cap: total reports the cut.
    let many = ArchiveContents {
        entries: (0..MAX_LISTED_ENTRIES + 5)
            .map(|i| ContentEntry {
                name: format!("{i:06}.jpg"),
                size: 1,
                encrypted: false,
                is_symlink: false,
            })
            .collect(),
        folders: Vec::new(),
        zip: None,
    };
    let listing = build_archive_listing(&many);
    assert!(listing.truncated);
    assert_eq!(listing.total, MAX_LISTED_ENTRIES + 5);
    assert_eq!(listing.entries.len(), MAX_LISTED_ENTRIES);
}

#[test]
fn seven_listing_parse_keeps_folders() {
    let text = "7-Zip\n\nListing archive: x\n\n--\nPath = x.7z\nType = 7z\n----------\n\
                Path = sub\nFolder = +\nSize = 0\nEncrypted = -\n\n\
                Path = sub\\001.jpg\nFolder = -\nSize = 10\nEncrypted = -\n";
    let (entries, folders, truncated) = parse_archive_listing_capped(text);
    assert!(!truncated);
    assert_eq!(entries.len(), 1);
    assert_eq!(folders, vec!["sub".to_string()]);
}

#[test]
fn decode_pixel_limit_checked_from_header() {
    // Minimal lossless WebP whose VP8L header claims 16383x16383
    // (268M px): refused from the header, before allocating.
    let packed: u32 = 16382 | (16382 << 14);
    let mut vp8l = vec![0x2fu8];
    vp8l.extend_from_slice(&packed.to_le_bytes());
    let mut webp = Vec::new();
    webp.extend_from_slice(b"RIFF");
    webp.extend_from_slice(&((4 + 8 + vp8l.len()) as u32).to_le_bytes());
    webp.extend_from_slice(b"WEBPVP8L");
    webp.extend_from_slice(&(vp8l.len() as u32).to_le_bytes());
    webp.extend_from_slice(&vp8l);
    if vp8l.len() % 2 == 1 {
        webp.push(0);
    }
    let dir = downscale_test_dir("huge-header");
    let path = dir.join("huge.webp");
    fs::write(&path, &webp).unwrap();
    let fail = decode_image_file_detailed(&path).unwrap_err();
    assert_eq!(fail.stage, "limits");
    assert_eq!(fail.kind, "too_large");
    assert_eq!(fail.format, "webp");
    assert_eq!((fail.width, fail.height), (16383, 16383));
    assert!(decode_image_file(&path).is_none());
    // Ceiling is 100Mpx (v2.7.2): 10000x10000 = 100M passes the
    // dimension gate, 10001x10000 does not.
    assert!(!super::pages::dims_over_limit(10_000, 10_000));
    assert!(super::pages::dims_over_limit(10_001, 10_000));
    assert!(image_over_pixel_limit(&path));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn get_pages_withholds_over_pixel_limit_with_notice() {
    // A page whose header claims >100Mpx is not served; the
    // result carries the too_many_pixels notice instead.
    let dir = downscale_test_dir("too-large-page");
    let packed: u32 = 16382 | (16382 << 14);
    let mut vp8l = vec![0x2fu8];
    vp8l.extend_from_slice(&packed.to_le_bytes());
    let mut webp = Vec::new();
    webp.extend_from_slice(b"RIFF");
    webp.extend_from_slice(&((4 + 8 + vp8l.len()) as u32).to_le_bytes());
    webp.extend_from_slice(b"WEBPVP8L");
    webp.extend_from_slice(&(vp8l.len() as u32).to_le_bytes());
    webp.extend_from_slice(&vp8l);
    if vp8l.len() % 2 == 1 {
        webp.push(0);
    }
    let bytes = build_zip(&[(b"001.webp", 0, &webp, None)]);
    let archive = dir.join("book.zip");
    fs::write(&archive, &bytes).unwrap();
    let cache = dir.join("cache");
    let req = PageRequest {
        index: 0,
        entry: "001.webp".into(),
        size: webp.len() as u64,
        max_dim: Some(1000), force: false,
    };
    let got = get_archive_pages(&archive, &cache, &[req], &|| false, false).unwrap();
    assert_eq!(got.len(), 1);
    assert!(got[0].path.is_none(), "oversize page withheld");
    assert_eq!(got[0].notice, Some("too_many_pixels"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn force_retry_reextracts_and_mislabeled_ext_corrected() {
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-force-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // PNG bytes under a .jpg name: served copy must carry .png.
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    png.extend_from_slice(&[0u8; 64]);
    let bytes = build_zip(&[(b"001.jpg", 0, &png, None)]);
    let archive = dir.join("book.zip");
    fs::write(&archive, &bytes).unwrap();
    let cache = dir.join("cache");
    let req = |force: bool| PageRequest {
        index: 0, entry: "001.jpg".into(),
        size: png.len() as u64, max_dim: None, force,
    };
    let got = get_archive_pages(&archive, &cache, &[req(false)], &|| false, false).unwrap();
    let served = got[0].path.clone().unwrap();
    assert!(served.to_string_lossy().ends_with(".png"),
        "mislabeled ext corrected: {served:?}");
    // Poison the cached original with same-size garbage; a plain
    // request re-serves it, a forced retry re-extracts real bytes.
    let key = cache_key(&archive);
    let cached = page_cache_file(&cache, &key, 0, "001.jpg");
    fs::write(&cached, vec![0xEEu8; png.len()]).unwrap();
    let got = get_archive_pages(&archive, &cache, &[req(true)], &|| false, false).unwrap();
    let served = got[0].path.clone().unwrap();
    assert_eq!(fs::read(&served).unwrap(), png, "force re-extracts");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn text_books_epub_txt_korean() {
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-text-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // TXT in CP949 with Korean chapter headings.
    let txt = "제1장 시작\n옛날 옛적에 한 마을이 있었다.\n\n제2장 전개\n주인공은 길을 떠났다.\n";
    let (cp949, _, _) = encoding_rs::EUC_KR.encode(txt);
    fs::write(dir.join("[작가] 소설.txt"), &cp949).unwrap();
    // Minimal EPUB with nav TOC, cover, and a script that must vanish.
    let epub_path = dir.join("책.epub");
    {
        // Stored-method ZIP writer (no zip crate in this build).
        let entries: Vec<(&str, Vec<u8>)> = vec![
            ("mimetype", b"application/epub+zip".to_vec()),
            ("META-INF/container.xml", br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_vec()),
            ("OEBPS/content.opf", r#"<?xml version="1.0"?><package><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>테스트 소설</dc:title><dc:creator>홍길동</dc:creator><meta name="cover" content="cover-img"/></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/><item id="cover-img" href="cover.jpg" media-type="image/jpeg"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#.as_bytes().to_vec()),
            ("OEBPS/nav.xhtml", r#"<html><body><nav><ol><li><a href="c1.xhtml">첫째 장</a></li><li><a href="c2.xhtml">둘째 장</a></li></ol></nav></body></html>"#.as_bytes().to_vec()),
            ("OEBPS/c1.xhtml", r#"<html><head><title>x</title><script>alert(1)</script></head><body><h1>첫째 장</h1><p>본문 &amp; 내용이다.</p><img src="http://evil.example/x.png"/></body></html>"#.as_bytes().to_vec()),
            ("OEBPS/c2.xhtml", r#"<html><body><p>두 번째 본문.</p></body></html>"#.as_bytes().to_vec()),
            ("OEBPS/cover.jpg", vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10]),
        ];
        let mut out: Vec<u8> = Vec::new();
        let mut cd: Vec<u8> = Vec::new();
        for (name, data) in &entries {
            let crc = crc32_of(data);
            let size = data.len() as u32;
            let offset = out.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            for v in [20u16, 0, 0, 0, 0] { out.extend_from_slice(&v.to_le_bytes()); }
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            cd.extend_from_slice(b"PK\x01\x02");
            for v in [20u16, 20, 0, 0, 0, 0] { cd.extend_from_slice(&v.to_le_bytes()); }
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            for _ in 0..4 { cd.extend_from_slice(&0u16.to_le_bytes()); }
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(b"PK\x05\x06");
        for v in [0u16, 0, entries.len() as u16, entries.len() as u16] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        fs::write(&epub_path, out).unwrap();
    }
    // Scan lists both as text items.
    let mut items = Vec::new();
    scan_folder_stream(&dir, &|| false, &mut |chunk| items.extend(chunk));
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|i| i.kind == "text"));
    // TXT open: CP949 decoded, two chapters.
    let txt_item = items.iter().find(|i| i.file_name.ends_with(".txt")).unwrap();
    let book = open_book(txt_item, &dir, &|_| {}, &|| false).unwrap();
    assert_eq!(book["textBook"], true);
    let pages = book["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages[0]["text"].as_str().unwrap().contains("옛날 옛적"));
    assert_eq!(pages[1]["name"], "제2장 전개");
    // EPUB open: nav titles, script stripped, metadata, cover bytes.
    let epub_item = items.iter().find(|i| i.file_name.ends_with(".epub")).unwrap();
    let book = open_book(epub_item, &dir, &|_| {}, &|| false).unwrap();
    let pages = book["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0]["name"], "첫째 장");
    let body = pages[0]["text"].as_str().unwrap();
    assert!(body.contains("본문 & 내용이다."));
    assert!(!body.contains("alert"));
    assert!(!body.contains("evil.example"));
    assert_eq!(book["metadata"]["title"], "테스트 소설");
    assert_eq!(book["metadata"]["writer"], "홍길동");
    assert!(epub_cover_bytes(&epub_path, &|| false).is_some());
    let _ = fs::remove_dir_all(&dir);
}

/* ---- text books in archives/folders, DOCX/HWPX, gates ---- */

fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32_of(data);
        let name_b = name.as_bytes();
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x21u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_b);
        out.extend_from_slice(data);
        central.extend_from_slice(&0x02014b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x21u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // int attr
        central.extend_from_slice(&0u32.to_le_bytes()); // ext attr
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_b);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn tmp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn file_item(path: &Path, kind: &str) -> Item {
    let file_name = path.file_name().unwrap().to_string_lossy().into_owned();
    let (tags, title) = parse_name_tags(&file_name);
    Item {
        id: path.to_string_lossy().into_owned(),
        name: file_name.clone(),
        file_name,
        path: path.to_string_lossy().into_owned(),
        kind: kind.to_string(),
        ext: ext_of(&path.to_string_lossy()),
        size: fs::metadata(path).map(|m| m.len()).ok(),
        mtime: 0.0,
        self_images: false,
        tags,
        title,
        entry_prefix: None,
        page_count: None,
        nested_entry: None,
        metadata: None,
        rating: 0,
        flag: String::new(),
        paired_jpeg: false,
    }
}

fn epub_bytes(chapters: &[(&str, &str)], spine_ids: &[&str]) -> Vec<u8> {
    let manifest: String = chapters
        .iter()
        .enumerate()
        .map(|(i, (href, _))| {
            format!(r#"<item id="c{i}" href="{href}" media-type="application/xhtml+xml"/>"#)
        })
        .collect();
    let spine: String = spine_ids
        .iter()
        .map(|id| format!(r#"<itemref idref="{id}"/>"#))
        .collect();
    let opf = format!(
        r#"<?xml version="1.0"?><package><metadata><dc:title>테스트책</dc:title><dc:creator>작가</dc:creator></metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#
    );
    let container = r#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#;
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", container.as_bytes()),
        ("content.opf", opf.as_bytes()),
    ];
    let bodies: Vec<String> = chapters
        .iter()
        .map(|(_, text)| format!("<html><body><h1>장</h1><p>{text}</p></body></html>"))
        .collect();
    for (i, (href, _)) in chapters.iter().enumerate() {
        entries.push((href, bodies[i].as_bytes()));
    }
    stored_zip(&entries)
}

#[test]
fn epub_budget_and_spine_dedup() {
    let dir = tmp_dir("epub-budget");
    // Duplicate idref reads the chapter once.
    let bytes = epub_bytes(&[("a.xhtml", "첫째 본문")], &["c0", "c0", "c0"]);
    let path = dir.join("책.epub");
    fs::write(&path, &bytes).unwrap();
    let book = parse_epub_budget(&path, &|| false, MAX_TOTAL_TEXT_BYTES).unwrap();
    assert_eq!(book.chapters.len(), 1);
    assert!(book.chapters[0].1.contains("첫째 본문"));
    // A tiny total budget rejects before reading the chapter.
    let err = parse_epub_budget(&path, &|| false, 8).map(|_| ()).unwrap_err();
    assert!(err.contains("너무 커서"), "{err}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn docx_hwpx_korean_extraction() {
    let dir = tmp_dir("office");
    let document = r#"<?xml version="1.0"?><w:document xmlns:w="urn:x"><w:body>
      <w:p><w:r><w:t>제1장 시작</w:t></w:r></w:p>
      <w:p><w:r><w:t>안녕 &amp; 반가워</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>둘째 열</w:t></w:r></w:p>
      <w:p><w:r><w:instrText>HYPERLINK "http://evil.example"</w:instrText></w:r></w:p>
      </w:body></w:document>"#;
    let core = r#"<?xml version="1.0"?><cp:coreProperties xmlns:dc="urn:y"><dc:title>문서제목</dc:title><dc:creator>글쓴이</dc:creator></cp:coreProperties>"#;
    let rels = r#"<?xml version="1.0"?><Relationships><Relationship TargetMode="External" Target="http://evil.example/x"/></Relationships>"#;
    let docx = stored_zip(&[
        ("word/document.xml", document.as_bytes()),
        ("docProps/core.xml", core.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/vbaProject.bin", b"MACROSECRET"),
    ]);
    let path = dir.join("문서.docx");
    fs::write(&path, &docx).unwrap();
    let (chapters, metadata) =
        parse_office_text(&path, ".docx", &|| false, MAX_TOTAL_TEXT_BYTES).unwrap();
    let all: String = chapters.iter().map(|c| c.1.as_str()).collect();
    assert!(all.contains("제1장 시작"), "{all}");
    assert!(all.contains("안녕 & 반가워"), "{all}");
    assert!(!all.contains("evil.example"), "external rel leaked: {all}");
    assert!(!all.contains("MACROSECRET"), "macro leaked: {all}");
    assert_eq!(metadata.as_ref().unwrap().title.as_deref(), Some("문서제목"));
    // Budget is enforced on the declared entry size.
    assert!(parse_office_text(&path, ".docx", &|| false, 16).is_err());

    let section = |text: &str| {
        format!(
            r#"<?xml version="1.0"?><hs:sec xmlns:hp="urn:z"><hp:p><hp:run><hp:t>{text}</hp:t></hp:run></hp:p></hs:sec>"#
        )
    };
    let hwpx = stored_zip(&[
        ("Contents/section1.xml", section("둘째 구역").as_bytes()),
        ("Contents/section0.xml", section("첫째 구역").as_bytes()),
        ("Contents/sectionX.xml", section("가짜 구역").as_bytes()),
        ("Scripts/macro.js", b"MACROSECRET"),
    ]);
    let path = dir.join("한글.hwpx");
    fs::write(&path, &hwpx).unwrap();
    let (chapters, _) =
        parse_office_text(&path, ".hwpx", &|| false, MAX_TOTAL_TEXT_BYTES).unwrap();
    let all: String = chapters.iter().map(|c| c.1.as_str()).collect();
    assert!(all.find("첫째 구역").unwrap() < all.find("둘째 구역").unwrap(), "{all}");
    assert!(!all.contains("가짜 구역"), "{all}");
    assert!(!all.contains("MACROSECRET"), "{all}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn zip_with_txt_opens_and_mixed_archive_lists_both() {
    let dir = tmp_dir("zip-txt");
    let cache = dir.join("cache");
    // Single TXT inside a ZIP opens straight as a text book.
    let zip = stored_zip(&[("소설.txt", "제1장\n본문 내용이다.".as_bytes())]);
    let path = dir.join("소설.zip");
    fs::write(&path, &zip).unwrap();
    let item = file_item(&path, "archive");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    assert_eq!(book["textBook"], true, "{book}");
    assert!(book["pages"][0]["text"].as_str().unwrap().contains("본문 내용"));

    // Images + TXT: chapter list keeps both, neither dropped.
    let zip = stored_zip(&[
        ("001.jpg", b"\xff\xd8\xff\xe0fake"),
        ("002.jpg", b"\xff\xd8\xff\xe0fake"),
        ("설명.txt", "텍스트 챕터".as_bytes()),
        ("자료.doc", b"fake-doc"),
    ]);
    let path = dir.join("혼합.zip");
    fs::write(&path, &zip).unwrap();
    let item = file_item(&path, "archive");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    let chapters = book["chapters"].as_array().unwrap();
    let kinds: Vec<&str> = chapters.iter().map(|c| c["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"archive-chapter"), "{kinds:?}");
    assert!(kinds.contains(&"text"), "{kinds:?}");
    assert!(kinds.contains(&"unsupported"), "{kinds:?}");
    // The text chapter itself opens.
    let text_item: Item = serde_json::from_value(
        chapters.iter().find(|c| c["kind"] == "text").unwrap().clone(),
    )
    .unwrap();
    let opened = open_book(&text_item, &cache, &|_| {}, &|| false).unwrap();
    assert_eq!(opened["textBook"], true);
    assert!(opened["pages"][0]["text"].as_str().unwrap().contains("텍스트 챕터"));

    // Archive with nothing readable still opens as a list + reason.
    let zip = stored_zip(&[("메모.nfo", b"hello")]);
    let path = dir.join("빈.zip");
    fs::write(&path, &zip).unwrap();
    let item = file_item(&path, "archive");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    assert_eq!(book["chapters"].as_array().unwrap().len(), 0);
    assert_eq!(book["unsupportedReason"], "no_readable_entries");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wrapper_folder_with_meta_txt_opens_as_book() {
    let dir = tmp_dir("meta-txt");
    let cache = dir.join("cache");
    let jpg: &[u8] = b"\xff\xd8\xff\xe0fake";
    // One wrapper folder + small root txt files: opens straight
    // as the book, txt content rides along as infoTexts.
    let zip = stored_zip(&[
        ("책/001.jpg", jpg),
        ("책/002.jpg", jpg),
        ("작품정보.txt", "작가: 홍길동\n줄거리: 모험 이야기".as_bytes()),
        ("릴리즈노트.txt", "스캔본 v2".as_bytes()),
    ]);
    let path = dir.join("메타.zip");
    fs::write(&path, &zip).unwrap();
    let item = file_item(&path, "archive");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    assert!(book.get("chapters").is_none(), "{book}");
    assert_eq!(book["pages"].as_array().unwrap().len(), 2);
    let infos = book["infoTexts"].as_array().unwrap();
    assert_eq!(infos.len(), 2, "{infos:?}");
    assert!(infos.iter().any(|i| i["name"] == "작품정보.txt"
        && i["text"].as_str().unwrap().contains("홍길동")), "{infos:?}");

    // Wrapper with chapter subfolders + meta txt: chapter list
    // (without a txt chapter), info still attached; opening a
    // chapter carries the info into the reader.
    let zip = stored_zip(&[
        ("책/01화/001.jpg", jpg),
        ("책/02화/001.jpg", jpg),
        ("정보.txt", "메타 정보".as_bytes()),
    ]);
    let path = dir.join("챕터메타.zip");
    fs::write(&path, &zip).unwrap();
    let item = file_item(&path, "archive");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    let chapters = book["chapters"].as_array().unwrap();
    assert_eq!(chapters.len(), 2, "{chapters:?}");
    assert!(chapters.iter().all(|c| c["kind"] == "archive-chapter"));
    assert_eq!(book["infoTexts"].as_array().unwrap().len(), 1);
    let chapter_item: Item =
        serde_json::from_value(chapters[0].clone()).unwrap();
    let opened = open_book(&chapter_item, &cache, &|_| {}, &|| false).unwrap();
    assert_eq!(opened["infoTexts"].as_array().unwrap().len(), 1);

    // Large txt beside the wrapper: a real text chapter, list kept.
    let big = vec![b'a'; (META_TXT_MAX_EACH_BYTES + 1) as usize];
    let zip = stored_zip(&[
        ("책/001.jpg", jpg),
        ("소설.txt", &big),
    ]);
    let path = dir.join("큰텍스트.zip");
    fs::write(&path, &zip).unwrap();
    let item = file_item(&path, "archive");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    let chapters = book["chapters"].as_array().unwrap();
    assert!(chapters.iter().any(|c| c["kind"] == "text"), "{chapters:?}");
    assert!(book.get("infoTexts").is_none());

    // Many small txt files: list kept as well.
    let zip = stored_zip(&[
        ("책/001.jpg", jpg),
        ("a.txt", b"a"),
        ("b.txt", b"b"),
        ("c.txt", b"c"),
        ("d.txt", b"d"),
    ]);
    let path = dir.join("많은텍스트.zip");
    fs::write(&path, &zip).unwrap();
    let item = file_item(&path, "archive");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    assert!(book.get("chapters").is_some(), "{book}");

    // Txt inside the wrapper is content, not meta: list kept.
    let zip = stored_zip(&[
        ("책/001.jpg", jpg),
        ("책/설명.txt", "안쪽 텍스트".as_bytes()),
    ]);
    let path = dir.join("안쪽텍스트.zip");
    fs::write(&path, &zip).unwrap();
    let item = file_item(&path, "archive");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    assert!(book.get("chapters").is_some(), "{book}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_archive_with_meta_info_opens_as_book() {
    let dir = tmp_dir("nested-meta");
    let cache = dir.join("cache");
    let jpg: &[u8] = b"\xff\xd8\xff\xe0fake";
    let inner = stored_zip(&[("001.jpg", jpg), ("002.jpg", jpg)]);

    // info.txt + one inner image zip: opens straight as the book,
    // info content rides along as infoTexts.
    let zip = stored_zip(&[
        ("info.txt", "작가: 홍길동\n줄거리: 모험 이야기".as_bytes()),
        ("책.zip", &inner),
    ]);
    let path = dir.join("인포중첩.zip");
    fs::write(&path, &zip).unwrap();
    let book = open_book(&file_item(&path, "archive"), &cache, &|_| {}, &|| false).unwrap();
    assert!(book.get("chapters").is_none(), "{book}");
    assert_eq!(book["pages"].as_array().unwrap().len(), 2);
    let infos = book["infoTexts"].as_array().unwrap();
    assert_eq!(infos.len(), 1, "{infos:?}");
    assert!(infos[0]["text"].as_str().unwrap().contains("홍길동"));

    // Exact user report: outer and inner zip share the same Korean
    // file name, info.txt is 210 bytes at the root.
    let info210 = vec![b'a'; 210];
    let zip = stored_zip(&[
        ("info.txt", &info210),
        ("이미지콜렉션.zip", &inner),
    ]);
    let path = dir.join("이미지콜렉션.zip");
    fs::write(&path, &zip).unwrap();
    let book = open_book(&file_item(&path, "archive"), &cache, &|_| {}, &|| false).unwrap();
    assert!(book.get("chapters").is_none(), "{book}");
    assert_eq!(book["pages"].as_array().unwrap().len(), 2);
    assert_eq!(book["item"]["kind"], "nested-archive");
    assert_eq!(book["infoTexts"].as_array().unwrap().len(), 1);

    // Extensionless "info" and .nfo count as meta too.
    let zip = stored_zip(&[
        ("info", "메타 정보".as_bytes()),
        ("릴리즈.nfo", "스캔본 v2".as_bytes()),
        ("책.zip", &inner),
    ]);
    let path = dir.join("인포확장자없음.zip");
    fs::write(&path, &zip).unwrap();
    let book = open_book(&file_item(&path, "archive"), &cache, &|_| {}, &|| false).unwrap();
    assert!(book.get("chapters").is_none(), "{book}");
    assert_eq!(book["infoTexts"].as_array().unwrap().len(), 2);

    // Inner wrapper + its own meta, outer info beside it: both
    // info files survive, outer first.
    let inner_wrapped = stored_zip(&[
        ("책/001.jpg", jpg),
        ("안쪽정보.txt", "안쪽 메타".as_bytes()),
    ]);
    let zip = stored_zip(&[
        ("info.txt", "바깥 메타".as_bytes()),
        ("책.zip", &inner_wrapped),
    ]);
    let path = dir.join("양쪽인포.zip");
    fs::write(&path, &zip).unwrap();
    let book = open_book(&file_item(&path, "archive"), &cache, &|_| {}, &|| false).unwrap();
    assert!(book.get("chapters").is_none(), "{book}");
    let infos = book["infoTexts"].as_array().unwrap();
    assert_eq!(infos.len(), 2, "{infos:?}");
    assert!(infos[0]["text"].as_str().unwrap().contains("바깥"));
    assert!(infos[1]["text"].as_str().unwrap().contains("안쪽"));

    // Several nested archives + info: chapter list kept (nested
    // chapters only, no txt chapter), info attached; opening a
    // chapter carries the outer info into the reader.
    let zip = stored_zip(&[
        ("info.txt", "시리즈 정보".as_bytes()),
        ("1권.zip", &inner),
        ("2권.zip", &inner),
    ]);
    let path = dir.join("인포챕터.zip");
    fs::write(&path, &zip).unwrap();
    let book = open_book(&file_item(&path, "archive"), &cache, &|_| {}, &|| false).unwrap();
    let chapters = book["chapters"].as_array().unwrap();
    assert_eq!(chapters.len(), 2, "{chapters:?}");
    assert!(chapters.iter().all(|c| c["kind"] == "nested-archive"));
    assert_eq!(book["infoTexts"].as_array().unwrap().len(), 1);
    let chapter_item: Item = serde_json::from_value(chapters[0].clone()).unwrap();
    let opened = open_book(&chapter_item, &cache, &|_| {}, &|| false).unwrap();
    assert_eq!(opened["pages"].as_array().unwrap().len(), 2);
    assert_eq!(opened["infoTexts"].as_array().unwrap().len(), 1);

    // Large txt beside the nested archive: a real text chapter,
    // list kept, no info absorption.
    let big = vec![b'a'; (META_TXT_MAX_EACH_BYTES + 1) as usize];
    let zip = stored_zip(&[("소설.txt", &big), ("책.zip", &inner)]);
    let path = dir.join("큰텍스트중첩.zip");
    fs::write(&path, &zip).unwrap();
    let book = open_book(&file_item(&path, "archive"), &cache, &|_| {}, &|| false).unwrap();
    let chapters = book["chapters"].as_array().unwrap();
    assert!(chapters.iter().any(|c| c["kind"] == "text"), "{chapters:?}");
    assert!(book.get("infoTexts").is_none());

    // EPUB beside the nested archive is content, not meta.
    let zip = stored_zip(&[
        ("info.txt", "메타".as_bytes()),
        ("책.epub", &epub_bytes(&[("a.xhtml", "본문")], &["c0"])),
        ("이미지.zip", &inner),
    ]);
    let path = dir.join("이펍중첩.zip");
    fs::write(&path, &zip).unwrap();
    let book = open_book(&file_item(&path, "archive"), &cache, &|_| {}, &|| false).unwrap();
    let chapters = book["chapters"].as_array().unwrap();
    assert!(chapters.iter().any(|c| c["kind"] == "text"), "{chapters:?}");
    assert!(chapters.iter().any(|c| c["kind"] == "nested-archive"), "{chapters:?}");
    assert!(book.get("infoTexts").is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_folder_epub_txt_and_mixed_folder_open() {
    let dir = tmp_dir("nested-folder");
    let cache = dir.join("cache");
    let inner = dir.join("시리즈").join("1권");
    fs::create_dir_all(&inner).unwrap();
    fs::write(inner.join("책.epub"), epub_bytes(&[("a.xhtml", "본문")], &["c0"])).unwrap();
    fs::write(inner.join("메모.txt"), "텍스트").unwrap();
    fs::write(inner.join("자료.pdf"), b"%PDF").unwrap();
    // A sibling keeps the root from single-wrapper unwrapping.
    let sibling = dir.join("다른폴더");
    fs::create_dir_all(&sibling).unwrap();
    fs::write(sibling.join("다른책.txt"), "본문").unwrap();
    // Root lists the series folder as a container (not
    // Empty/invisible); the series folder itself unwraps its
    // single child folder straight to the books.
    let items = scan_folder(&dir);
    assert!(
        items.iter().any(|i| i.kind == "container" && i.file_name == "시리즈"),
        "{items:?}"
    );
    let items = scan_folder(&dir.join("시리즈"));
    assert_eq!(items.iter().filter(|i| i.kind == "text").count(), 2, "{items:?}");
    // Inner folder lists epub + txt + unsupported pdf.
    let items = scan_folder(&inner);
    let kinds: Vec<&str> = items.iter().map(|i| i.kind.as_str()).collect();
    assert!(kinds.contains(&"text"), "{kinds:?}");
    assert!(kinds.contains(&"pdf"), "{kinds:?}");
    assert_eq!(items.iter().filter(|i| i.kind == "text").count(), 2);
    // Folder open_book with no images returns the child list.
    let folder_item = file_item(&inner, "container");
    let book = open_book(&folder_item, &cache, &|_| {}, &|| false).unwrap();
    assert_eq!(book["chapters"].as_array().unwrap().len(), 3);
    // Each text book opens.
    for item in items.iter().filter(|i| i.kind == "text") {
        let opened = open_book(item, &cache, &|_| {}, &|| false).unwrap();
        assert_eq!(opened["textBook"], true, "{}", item.file_name);
    }
    // Image + text folder: self-images item plus the text item.
    let mixed = dir.join("혼합폴더");
    fs::create_dir_all(&mixed).unwrap();
    fs::write(mixed.join("001.jpg"), b"\xff\xd8\xff\xe0fake").unwrap();
    fs::write(mixed.join("소설.txt"), "본문").unwrap();
    let items = scan_folder(&mixed);
    assert!(items.iter().any(|i| i.self_images), "{items:?}");
    assert!(items.iter().any(|i| i.kind == "text"), "{items:?}");
    // Empty folder opens as an empty list, not an error.
    let empty = dir.join("빈폴더");
    fs::create_dir_all(&empty).unwrap();
    let book = open_book(&file_item(&empty, "folder"), &cache, &|_| {}, &|| false).unwrap();
    assert_eq!(book["chapters"].as_array().unwrap().len(), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ipc_kind_extension_mismatch_refused() {
    let dir = tmp_dir("ipc");
    let cache = dir.join("cache");
    let zip_path = dir.join("책.zip");
    fs::write(&zip_path, stored_zip(&[("a.txt", b"x")])).unwrap();
    // kind=text on a .zip path.
    let mut item = file_item(&zip_path, "text");
    assert!(open_book(&item, &cache, &|_| {}, &|| false).is_err());
    // kind=archive on an .epub path.
    let epub_path = dir.join("책.epub");
    fs::write(&epub_path, epub_bytes(&[("a.xhtml", "본문")], &["c0"])).unwrap();
    item = file_item(&epub_path, "archive");
    assert!(open_book(&item, &cache, &|_| {}, &|| false).is_err());
    // kind=folder on a file path.
    item = file_item(&epub_path, "folder");
    assert!(open_book(&item, &cache, &|_| {}, &|| false).is_err());
    // Unknown kind.
    item = file_item(&epub_path, "whatever");
    assert!(open_book(&item, &cache, &|_| {}, &|| false).is_err());
    // file_name/path extension mismatch for text.
    item = file_item(&epub_path, "text");
    item.file_name = "책.txt".to_string();
    assert!(open_book(&item, &cache, &|_| {}, &|| false).is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn password_clear_and_cover_suppression() {
    submit_password("submitted-pw");
    set_session_passwords(vec!["saved-pw".to_string()]);
    remember_password("/tmp/book.zip", Some("known-pw".to_string()));
    assert!(!session_passwords().is_empty());
    without_auto_passwords(|| {
        assert!(session_passwords().is_empty());
    });
    assert!(!session_passwords().is_empty());
    clear_all_passwords();
    assert!(session_passwords().is_empty());
    assert!(known_password("/tmp/book.zip").is_none());
}

#[test]
fn symlink_entries_detected_at_listing_and_excluded() {
    // 7z -slt shapes: tar unix mode + Symbolic Link field, and a
    // hardlink field. Windows attribute strings must not flag.
    let listing = "----------\nPath = 001.jpg
Folder = -
Size = 11
Attributes = lrwxrwxrwx
Symbolic Link = /etc/passwd

Path = 002.jpg
Folder = -
Size = 100
Attributes = -rw-r--r--

Path = 003.jpg
Folder = -
Size = 100
Hard Link = 002.jpg

Path = 004.jpg
Folder = -
Size = 100
Attributes = ....A
";
    let (entries, _folders, truncated) =
        parse_archive_listing_capped(listing);
    assert!(!truncated);
    let by_name = |n: &str| entries.iter().find(|e| e.name == n).unwrap();
    assert!(by_name("001.jpg").is_symlink);
    assert!(!by_name("002.jpg").is_symlink);
    assert!(by_name("003.jpg").is_symlink);
    assert!(!by_name("004.jpg").is_symlink);
    let contents = ArchiveContents {
        entries,
        folders: Vec::new(),
        zip: None,
    };
    let images: Vec<String> = contents
        .images()
        .iter()
        .map(|e| e.name.clone())
        .collect();
    assert_eq!(images, vec!["002.jpg", "004.jpg"]);
    assert!(contents.has_symlink());
}

#[test]
fn zip_symlink_external_attrs_detected() {
    // Unix-created ZIP: version-made-by high byte 3, external
    // attrs high half = symlink mode. Body is the target path.
    let mut bytes = build_zip(&[
        (b"001.jpg", 0, b"/etc/passwd", None),
        (b"002.jpg", 0, &[0xABu8; 64], None),
    ]);
    let cd = bytes
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .unwrap();
    bytes[cd + 5] = 3; // version made by: Unix
    let mode: u32 = (0o120777u32) << 16;
    bytes[cd + 38..cd + 42].copy_from_slice(&mode.to_le_bytes());
    let path = temp_zip(&bytes, "symlink");
    let contents = list_contents(&path, &|| false).unwrap();
    let images: Vec<String> = contents
        .images()
        .iter()
        .map(|e| e.name.clone())
        .collect();
    assert_eq!(images, vec!["002.jpg"]);
    let listing = build_archive_listing(&contents);
    assert!(listing
        .entries
        .iter()
        .any(|e| e.name == "001.jpg" && e.is_symlink));
    let _ = fs::remove_file(&path);
}

#[test]
fn text_parsers_survive_fuzz_cases() {
    // percent_decode: '%' followed by a multi-byte char used to
    // panic on a non-char-boundary slice.
    assert_eq!(super::text::join_href_for_test("", "%가.xhtml"), "%가.xhtml");
    assert_eq!(super::text::join_href_for_test("a", "%41%42.xhtml"), "a/AB.xhtml");
    // strip_tags: 'İ' lowercases to a different byte length; the
    // old index reuse panicked.
    let stripped = super::text::strip_tags("İ<script>x</script>가나다");
    assert!(stripped.contains('İ') && stripped.contains("가나다"));
    assert!(!stripped.contains('x'));
    // decode_entities: '&' repeated without ';' must stay linear.
    let many = "&".repeat(1_000_000);
    let started = std::time::Instant::now();
    let decoded = super::text::decode_entities(&many);
    assert_eq!(decoded.len(), 1_000_000);
    assert!(started.elapsed() < std::time::Duration::from_secs(5),
        "decode_entities regressed to quadratic");
    assert_eq!(super::text::decode_entities("a &amp; b &#65;"), "a & b A");
}

/* ---------------- concurrency + lazy enumeration ---------------- */

#[test]
fn classify_early_exit_stops_enumerating() {
    // 3000 images: classification decides Book at 100 images.
    // The old collect-first enumeration yielded all 3000 entries
    // before the decision; streamed enumeration must stop near
    // the decision point. This is the NAS scan-cost measurement.
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-lazy-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for i in 0..3000 {
        fs::write(dir.join(format!("{i:04}.jpg")), b"x").unwrap();
    }
    reset_dir_entries_yielded();
    let kind = analyze_folder_shallow(&dir);
    let yielded = dir_entries_yielded();
    assert!(matches!(kind, FolderKind::Book));
    assert!(yielded <= 101, "enumerated {yielded} entries, want <=101");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scan_outcome_shares_one_enumeration_with_index() {
    let dir = std::env::temp_dir().join(format!(
        "viewshelf-test-scanex-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("시리즈")).unwrap();
    fs::write(dir.join("시리즈/001.jpg"), b"x").unwrap();
    fs::write(dir.join("[작가] 책.zip"), b"PK\x03\x04").unwrap();
    fs::write(dir.join("plain.rar"), b"Rar!").unwrap();
    fs::write(dir.join("split.part1.rar"), b"Rar!").unwrap();
    fs::write(dir.join("split.part2.rar"), b"Rar!").unwrap();
    let snapshot = std::sync::Mutex::new(None);
    let mut items = Vec::new();
    let outcome = scan_folder_stream_ex(
        &dir,
        &|| false,
        Some(&|entries, unwrapped, mtime, count| {
            *snapshot.lock().unwrap() =
                Some((entries, unwrapped.to_path_buf(), mtime, count));
        }),
        &mut |chunk| items.extend(chunk),
    );
    assert!(outcome.readable);
    assert_eq!(outcome.entry_count, 5);
    assert_eq!(outcome.total, items.len());
    // split set grouped once, plain .rar still shown, folder shown
    assert_eq!(items.len(), 4, "{items:?}");
    let (entries, unwrapped, mtime, count) = snapshot.into_inner().unwrap().unwrap();
    assert_eq!(count, outcome.entry_count);
    let index = index_from_entries(
        &entries, &unwrapped, mtime, count, "title", "asc", true, &|| false,
    )
    .unwrap();
    assert_eq!(index.entry_count, 5);
    assert_eq!(index.total, 4);
    // Unreadable folder reports through the outcome, no items.
    let missing = dir.join("없는폴더");
    let outcome = scan_folder_stream_ex(&missing, &|| false, None, &mut |_| {});
    assert!(!outcome.readable);
    assert_eq!(outcome.total, 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn single_flight_shares_one_execution() {
    let flight = Arc::new(SingleFlight::<u32, String>::new(8));
    let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let flight = flight.clone();
        let runs = runs.clone();
        handles.push(std::thread::spawn(move || {
            flight.run("same", &|| false, &|| "취소됨".to_string(), || {
                runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(120));
                Ok(42)
            })
        }));
    }
    for h in handles {
        assert_eq!(h.join().unwrap(), Ok(42));
    }
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn single_flight_follower_cancels_and_leader_cancel_retries() {
    // Follower with a fired token gives up while leader runs.
    let flight = Arc::new(SingleFlight::<u32, String>::new(8));
    let leader = {
        let flight = flight.clone();
        std::thread::spawn(move || {
            flight.run("k", &|| false, &|| "취소됨".to_string(), || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                Ok(1)
            })
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    let started = std::time::Instant::now();
    let res = flight.run("k", &|| true, &|| "취소됨".to_string(), || Ok(2));
    assert_eq!(res, Err("취소됨".to_string()));
    assert!(started.elapsed() < std::time::Duration::from_millis(300));
    assert_eq!(leader.join().unwrap(), Ok(1));

    // Leader cancelled: a still-interested follower retries and
    // becomes the new leader instead of inheriting cancellation.
    let flight = Arc::new(SingleFlight::<u32, String>::new(8));
    let leader_cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let leader = {
        let flight = flight.clone();
        let leader_cancel = leader_cancel.clone();
        std::thread::spawn(move || {
            flight.run(
                "k",
                &|| leader_cancel.load(std::sync::atomic::Ordering::SeqCst),
                &|| "취소됨".to_string(),
                || {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    Err("취소됨".to_string())
                },
            )
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(30));
    leader_cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    let res = flight.run("k", &|| false, &|| "취소됨".to_string(), || Ok(7));
    assert_eq!(res, Ok(7));
    assert_eq!(leader.join().unwrap(), Err("취소됨".to_string()));
}

#[test]
fn key_lock_wait_is_cancellable() {
    let lock = key_lock("test:cancel");
    let held = lock.lock_cancellable(&|| false).unwrap();
    let started = std::time::Instant::now();
    assert!(lock.lock_cancellable(&|| true).is_none());
    assert!(started.elapsed() < std::time::Duration::from_millis(300));
    // A live waiter acquires once the holder releases, even after
    // a cancelled waiter passed through the queue.
    let waiter_lock = lock.clone();
    let waiter = std::thread::spawn(move || {
        waiter_lock.lock_cancellable(&|| false).is_some()
    });
    std::thread::sleep(std::time::Duration::from_millis(50));
    drop(held);
    assert!(waiter.join().unwrap());
}

#[test]
fn admission_reserves_slots_for_user_and_bounds_queue() {
    // total 3, background max 2, reserve 1, queue 1.
    let gate = Arc::new(AdmissionGate::new(3, 2, 1, 1));
    let bg1 = gate.acquire(Priority::Background, &|| false).unwrap();
    let bg2 = gate.acquire(Priority::Background, &|| false).unwrap();
    // Background cannot take the reserved slot: it queues until
    // its token fires instead of being admitted.
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flip = {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        })
    };
    let started = std::time::Instant::now();
    assert!(gate
        .acquire(Priority::Background, &|| {
            cancel.load(std::sync::atomic::Ordering::SeqCst)
        })
        .is_none());
    assert!(started.elapsed() >= std::time::Duration::from_millis(100));
    flip.join().unwrap();
    // User can.
    let user = gate.acquire(Priority::User, &|| false).unwrap();
    // Queue bound: one waiter queues, the next is rejected fast.
    let waiter = {
        let gate = gate.clone();
        std::thread::spawn(move || {
            gate.acquire(Priority::User, &|| false).is_some()
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(80));
    let started = std::time::Instant::now();
    assert!(gate.acquire(Priority::User, &|| false).is_none());
    assert!(started.elapsed() < std::time::Duration::from_millis(300));
    drop(user);
    assert!(waiter.join().unwrap());
    drop(bg1);
    drop(bg2);
}

#[test]
fn admission_background_yields_to_queued_user() {
    // total 2, background max 2, reserve 0: a queued user action
    // must win the freed slot over queued background work.
    let gate = Arc::new(AdmissionGate::new(2, 2, 0, 8));
    let a = gate.acquire(Priority::User, &|| false).unwrap();
    let b = gate.acquire(Priority::User, &|| false).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let bg = {
        let gate = gate.clone();
        let order = order.clone();
        std::thread::spawn(move || {
            let _g = gate.acquire(Priority::Background, &|| false).unwrap();
            order.lock().unwrap().push("bg");
            std::thread::sleep(std::time::Duration::from_millis(50));
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    let user = {
        let gate = gate.clone();
        let order = order.clone();
        std::thread::spawn(move || {
            let _g = gate.acquire(Priority::User, &|| false).unwrap();
            order.lock().unwrap().push("user");
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    drop(a);
    std::thread::sleep(std::time::Duration::from_millis(30));
    drop(b);
    bg.join().unwrap();
    user.join().unwrap();
    assert_eq!(*order.lock().unwrap(), vec!["user", "bg"]);
}

/* ---- slow removable media + camera DCIM (2026-12-27) ---- */

#[test]
fn slow_media_timeouts_and_gates() {
    // Extraction stall budget assumes removable-media speed,
    // not a local disk: 100MB declared gets minutes, and the
    // budget stays bounded for absurd declarations.
    assert!(extract_limits(10).timeout.as_secs() >= 120);
    assert!(extract_limits(100 * 1024 * 1024).timeout.as_secs() >= 180);
    assert!(extract_limits(u64::MAX / 2).timeout.as_secs() <= 1800);
    // Listing budget scales with archive size.
    assert_eq!(list_timeout_secs(0), 120);
    assert!(list_timeout_secs(4 * 1024 * 1024 * 1024) > 600);
    assert_eq!(list_timeout_secs(u64::MAX / 2), 900);
    // 7z gate: background never takes the last slot and never
    // jumps a queued user action.
    let mut gate = SevenGateState::default();
    gate.active = MAX_SEVEN_CHILDREN - SEVEN_USER_RESERVE;
    assert!(!gate.admissible(true), "background leaves the user reserve");
    assert!(gate.admissible(false), "user takes the reserved slot");
    gate.active = 0;
    gate.waiting_user = 1;
    assert!(!gate.admissible(true), "background yields to queued user");
    // Thumbnail decode charge: bounded both ways.
    assert_eq!(thumb_decode_charge(1), 8_000_000);
    assert_eq!(thumb_decode_charge(45_000_000), 45_000_000);
    assert_eq!(
        thumb_decode_charge(500_000_000),
        THUMB_DECODE_PIXEL_BUDGET
    );
}

#[test]
fn dcim_nikon_zr_folder_streams_pages_on_demand() {
    // Camera card shape: root/DCIM/100NC_ZR/DSC_xxxx.{NEF,JPG,HIF}
    // plus the card-root marker file and a PRIVATE folder.
    let root = tmp_dir("dcim-card");
    let zr = root.join("DCIM").join("100NC_ZR");
    fs::create_dir_all(&zr).unwrap();
    fs::create_dir_all(root.join("PRIVATE")).unwrap();
    fs::write(root.join("NIKON001.DSC"), b"NIKON").unwrap();
    // DSC_0001: RAW+JPEG pair. NEF carries an embedded preview
    // JPEG (scan-fallback shape: TIFF header + JPEG blob).
    let preview = {
        let img = image::RgbImage::from_pixel(1200, 800, image::Rgb([90, 60, 30]));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Jpeg).unwrap();
        buf.into_inner()
    };
    let mut nef = b"II*\0\x08\0\0\0".to_vec();
    nef.extend_from_slice(&preview);
    fs::write(zr.join("DSC_0001.NEF"), &nef).unwrap();
    image::RgbImage::from_pixel(1200, 800, image::Rgb([90, 60, 30]))
        .save(zr.join("DSC_0001.JPG"))
        .unwrap();
    // DSC_0002: HEIF only (Nikon .HIF). DSC_0003: big JPEG.
    fs::write(zr.join("DSC_0002.HIF"), b"\0\0\0\x18ftypmif1\0\0\0\0mif1heic").unwrap();
    image::RgbImage::from_pixel(3000, 2000, image::Rgb([30, 90, 60]))
        .save(zr.join("DSC_0003.JPG"))
        .unwrap();
    assert!(is_image_name("DSC_0002.HIF") && is_heif_name("DSC_0002.HIF"));

    // Root scan surfaces DCIM; DCIM scan surfaces 100NC_ZR.
    let root_items = scan_folder(&root);
    assert!(
        root_items.iter().any(|i| i.name == "DCIM"),
        "DCIM listed at card root: {:?}",
        root_items.iter().map(|i| &i.name).collect::<Vec<_>>()
    );
    // DCIM with a single photo folder unwraps straight to its
    // contents (no extra click through 100NC_ZR).
    let dcim_items = scan_folder(&root.join("DCIM"));
    assert!(
        dcim_items.iter().any(|i| i.kind == "photo"),
        "DCIM unwraps to 100NC_ZR contents: {:?}",
        dcim_items.iter().map(|i| &i.name).collect::<Vec<_>>()
    );
    // Photo list inside 100NC_ZR: RAW item with paired JPEG.
    let zr_items = scan_folder(&zr);
    let photo = zr_items
        .iter()
        .find(|i| i.kind == "photo")
        .expect("RAW photo item");
    assert!(photo.paired_jpeg, "RAW+JPEG pair absorbed");

    // Opening the folder streams: directory listing only, no
    // RAW preview extraction up front, pair collapsed to one
    // page, HEIF page present.
    let cache = root.join("cache");
    let item = file_item(&zr, "folder");
    let book = open_book(&item, &cache, &|_| {}, &|| false).unwrap();
    assert_eq!(book["streaming"], json!(true));
    assert_eq!(book["photoBook"], json!(true));
    let pages = book["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 3, "NEF pair + HIF + JPG: {pages:?}");
    assert!(pages.iter().all(|p| p["path"].is_null()));
    assert!(
        !cache.join("raw").exists(),
        "no preview extraction at open time"
    );

    let req = |index: usize, entry: &Path, max_dim: Option<u32>| PageRequest {
        index,
        entry: entry.to_string_lossy().into_owned(),
        size: 0,
        max_dim,
        force: false,
    };
    // RAW display page: preview extracted on demand + downscaled
    // into the local cache, never beside the original.
    let got = get_archive_pages_nested(
        &zr, &cache,
        &[req(0, &zr.join("DSC_0001.NEF"), Some(512))],
        None, &|| false, false,
    ).unwrap();
    let served = got[0].path.clone().expect("RAW page served");
    assert!(served.starts_with(&cache), "served from cache: {served:?}");
    assert!(image::image_dimensions(&served).unwrap().0 <= 512);
    // Big JPEG display page: downscale copy in cache only.
    let got = get_archive_pages_nested(
        &zr, &cache,
        &[req(2, &zr.join("DSC_0003.JPG"), Some(1024))],
        None, &|| false, false,
    ).unwrap();
    let served = got[0].path.clone().expect("JPEG page served");
    assert!(served.starts_with(&cache));
    assert_eq!(image::image_dimensions(&served).unwrap(), (1024, 683));
    assert!(
        !zr.join("DSC_0003.d1024.jpg").exists(),
        "display copy never written to the card"
    );
    // HEIF without a shell renderer (non-Windows test host):
    // withheld with the unsupported-format reason, not served
    // as undecodable bytes.
    #[cfg(not(windows))]
    {
        let got = get_archive_pages_nested(
            &zr, &cache,
            &[req(1, &zr.join("DSC_0002.HIF"), Some(1024))],
            None, &|| false, false,
        ).unwrap();
        assert!(got[0].path.is_none());
        assert_eq!(got[0].notice, Some("unsupported_format"));
    }
    // Entries cannot escape the opened folder.
    assert!(!loose_entry_allowed(&zr, &zr.join("../DSC_9999.JPG")));
    assert!(loose_entry_allowed(&zr, &zr.join("DSC_0003.JPG")));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn raw_heif_pair_collapses_to_one_page() {
    let dir = tmp_dir("raw-heif-pair");
    fs::write(dir.join("DSC_0004.NEF"), b"II*\0").unwrap();
    fs::write(dir.join("DSC_0004.HIF"), b"\0\0\0\x18ftypmif1").unwrap();
    let images = collect_images(&dir, false);
    assert_eq!(images.len(), 1, "RAW+HEIF is one page");
    assert!(is_raw_name(&images[0].name));
    assert_eq!(
        paired_jpeg(&dir.join("DSC_0004.NEF")),
        Some(dir.join("DSC_0004.HIF")),
        "HEIF companion found as the pair"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fff_uncompressed_rgb_preview_fallback() {
    // Hasselblad FFF shape: big-endian TIFF, no JPEG preview
    // anywhere, only an uncompressed RGB preview IFD. The core
    // must re-encode that raster instead of failing the cell.
    fn be_fff(bits: u16) -> Vec<u8> {
        let (w, h) = (16u32, 16u32);
        let bytes_per_sample = (bits / 8) as usize;
        let raster_len = (w * h * 3) as usize * bytes_per_sample;
        // header(8) + IFD(2 + 10*12 + 4) + bits array(6, padded
        // to 8) + make string(12) -> raster starts after that.
        let ifd_at = 8usize;
        let bits_at = ifd_at + 2 + 10 * 12 + 4;
        let make_at = bits_at + 8;
        let raster_at = make_at + 12;
        let mut out = Vec::new();
        out.extend_from_slice(b"MM");
        out.extend_from_slice(&42u16.to_be_bytes());
        out.extend_from_slice(&(ifd_at as u32).to_be_bytes());
        let short = |v: u16| {
            let mut b = v.to_be_bytes().to_vec();
            b.extend_from_slice(&[0, 0]);
            b
        };
        let long = |v: u32| v.to_be_bytes().to_vec();
        let entries: [(u16, u16, u32, Vec<u8>); 10] = [
            (256, 3, 1, short(w as u16)),
            (257, 3, 1, short(h as u16)),
            (258, 3, 3, long(bits_at as u32)),
            (259, 3, 1, short(1)),
            (262, 3, 1, short(2)),
            (271, 2, 11, long(make_at as u32)),
            (273, 4, 1, long(raster_at as u32)),
            (277, 3, 1, short(3)),
            (279, 4, 1, long(raster_len as u32)),
            (284, 3, 1, short(1)),
        ];
        out.extend_from_slice(&(entries.len() as u16).to_be_bytes());
        for (tag, ty, count, value) in entries {
            out.extend_from_slice(&tag.to_be_bytes());
            out.extend_from_slice(&ty.to_be_bytes());
            out.extend_from_slice(&count.to_be_bytes());
            out.extend_from_slice(&value);
        }
        out.extend_from_slice(&0u32.to_be_bytes());
        for _ in 0..3 {
            out.extend_from_slice(&bits.to_be_bytes());
        }
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(b"Hasselblad\0\0");
        assert_eq!(out.len(), raster_at);
        for i in 0..(w * h * 3) {
            if bits == 8 {
                out.push((i % 251) as u8);
            } else {
                out.extend_from_slice(&((i * 257 % 65536) as u16).to_be_bytes());
            }
        }
        out
    }
    let dir = tmp_dir("fff-rgb-preview");
    assert!(is_raw_name("02709.FFF"));
    for bits in [8u16, 16] {
        let path = dir.join(format!("sample{bits}.fff"));
        fs::write(&path, be_fff(bits)).unwrap();
        let preview = raw_preview(&path).expect("RGB preview fallback");
        assert_eq!((preview.width, preview.height), (16, 16));
        assert_eq!(jpeg_dimensions(&preview.jpeg), Some((16, 16)));
        assert_eq!(preview.exif.make.as_deref(), Some("Hasselblad"));
    }
    let _ = fs::remove_dir_all(&dir);
}
