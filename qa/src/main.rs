#[path = "../../src-tauri/src/core.rs"] mod core;
#[path = "../../src-tauri/src/db.rs"] mod db;
#[path = "../../src-tauri/src/library.rs"] mod library;
use std::path::{Path, PathBuf};

/// Minimal stored-method zip writer for QA fixtures.
fn write_stored_zip(path: &Path, entries: &[(&str, &[u8])]) {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
            }
        }
        crc ^ 0xFFFF_FFFF
    }
    let mut out: Vec<u8> = Vec::new();
    let mut cd: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let crc = crc32(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        cd.extend_from_slice(b"PK\x01\x02");
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&size.to_le_bytes());
        cd.extend_from_slice(&size.to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&[0u8; 12]);
        cd.extend_from_slice(&offset.to_le_bytes());
        cd.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    std::fs::write(path, out).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("bench-startup") {
        // Startup audit: DB init (quick_check over a full-size thumb
        // DB), policy enforcement, settings load, cache prune scan,
        // self-check (7z unpack+run). Synthetic worst-ish case:
        // 2000 thumbs x ~100KB = ~200MB DB (the default cap).
        let dir = PathBuf::from(&args[2]);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("viewshelf.db");
        db::init(&db_path);
        db::set_policy(db::ThumbPolicy {
            cap_bytes: 500 * 1024 * 1024, cap_count: 5000,
            expire_days: 30, encrypt: true,
        });
        let blob = vec![0xABu8; 100 * 1024];
        let t = std::time::Instant::now();
        for i in 0..2000 {
            db::put_thumb_at(&format!("cover:item{i}"), "cover", &blob,
                9_999_999_999_000 - i);
        }
        println!("BENCH seed 2000x100KB thumbs: {:.0}ms", t.elapsed().as_secs_f64() * 1000.0);
        assert!(db::save_settings_json("{\"title\":\"x\"}"));
        db::shutdown_for_test();
        let size = std::fs::metadata(&db_path).unwrap().len();
        println!("BENCH db size: {}MB", size / 1024 / 1024);
        for round in 0..3 {
            let t = std::time::Instant::now();
            let status = db::init(&db_path);
            println!("BENCH db init (quick_check+schema) #{round}: {:.1}ms status={status}",
                t.elapsed().as_secs_f64() * 1000.0);
            let t = std::time::Instant::now();
            let _ = db::load_settings_json();
            println!("BENCH load settings: {:.2}ms", t.elapsed().as_secs_f64() * 1000.0);
            let t = std::time::Instant::now();
            db::set_policy(db::ThumbPolicy::default());
            println!("BENCH set_policy expire+enforce: {:.1}ms",
                t.elapsed().as_secs_f64() * 1000.0);
            db::shutdown_for_test();
        }
        // Cache prune scan: 3000 page files across 60 book dirs.
        let cache = dir.join("cache");
        for b in 0..60 {
            let book = cache.join("pages").join(format!("book{b}"));
            std::fs::create_dir_all(&book).unwrap();
            for i in 0..50 {
                std::fs::write(book.join(format!("page-{i:06}.jpg")), vec![0u8; 4096]).unwrap();
            }
        }
        let t = std::time::Instant::now();
        library::prune_cache(&cache, 2 * 1024 * 1024 * 1024);
        println!("BENCH prune_cache scan 3000 files: {:.1}ms",
            t.elapsed().as_secs_f64() * 1000.0);
        let t = std::time::Instant::now();
        let lines = library::self_check(&cache);
        println!("BENCH self_check (7z unpack+run): {:.1}ms lines={}",
            t.elapsed().as_secs_f64() * 1000.0, lines.len());
        let t = std::time::Instant::now();
        let _ = library::self_check(&cache);
        println!("BENCH self_check warm: {:.1}ms", t.elapsed().as_secs_f64() * 1000.0);
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("bench-cover") {
        // Cover-fill measurement: decode+thumbnail+JPEG-encode of
        // synthetic 1600x2133 covers at old/new sizes and concurrency.
        // Extraction is excluded (same in both), so this isolates the
        // generation cost the v1.6.0 changes target.
        let dir = PathBuf::from(&args[2]);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let n = 48usize;
        let mut paths = Vec::new();
        for i in 0..n {
            // Gradient + noise-ish blocks so JPEG decode/encode is real.
            let img = image::RgbImage::from_fn(1600, 2133, |x, y| {
                let v = ((x * 31 + y * 17 + (i as u32) * 101) % 251) as u8;
                image::Rgb([v, ((x + y) % 256) as u8, ((x * y / 997) % 256) as u8])
            });
            let path = dir.join(format!("cover{i}.jpg"));
            img.save(&path).unwrap();
            paths.push(path);
        }
        let run = |max_w: u32, max_h: u32, threads: usize| -> (f64, usize) {
            let start = std::time::Instant::now();
            let bytes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let queue = std::sync::Arc::new(std::sync::Mutex::new(
                paths.iter().cloned().collect::<Vec<_>>()));
            let mut handles = Vec::new();
            for _ in 0..threads {
                let queue = queue.clone();
                let bytes = bytes.clone();
                handles.push(std::thread::spawn(move || loop {
                    let path = { queue.lock().unwrap().pop() };
                    let Some(path) = path else { break };
                    let img = image::open(&path).unwrap();
                    let thumb = img.thumbnail(max_w.min(img.width()), max_h.min(img.height()));
                    let mut buf = std::io::Cursor::new(Vec::new());
                    thumb.write_to(&mut buf, image::ImageFormat::Jpeg).unwrap();
                    bytes.fetch_add(buf.into_inner().len(),
                        std::sync::atomic::Ordering::SeqCst);
                }));
            }
            for h in handles { h.join().unwrap(); }
            (start.elapsed().as_secs_f64() * 1000.0,
             bytes.load(std::sync::atomic::Ordering::SeqCst))
        };
        for (label, w, h, t) in [
            ("old 720px x2", 720, 960, 2),
            ("preview 160px x4", 160, 213, 4),
            ("full 480px x4", 480, 640, 4),
            ("full 480px x2", 480, 640, 2),
        ] {
            let (ms, bytes) = run(w, h, t);
            println!("BENCH {label}: {ms:.0}ms total, {:.1}ms/cover, {}KB stored",
                ms / n as f64, bytes / 1024);
        }
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("bench-scan") {
        // First-paint measurement: folder of container subfolders
        // (each holding archives) + top-level archives, the NAS
        // library shape. Reports time to first emitted chunk and
        // to scan completion. Local fs, so absolute numbers are
        // optimistic; the before/after ratio is the point.
        let dir = PathBuf::from(&args[2]);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for s in 0..240 {
            let sub = dir.join(format!("시리즈{s:03}"));
            std::fs::create_dir_all(&sub).unwrap();
            for v in 0..80 {
                std::fs::write(sub.join(format!("{v:02}권.zip")), b"x").unwrap();
            }
        }
        for b in 0..500 {
            std::fs::write(dir.join(format!("책{b:03}.zip")), b"x").unwrap();
        }
        for round in 0..3 {
            let start = std::time::Instant::now();
            let mut first_ms = f64::NAN;
            let mut chunks = 0usize;
            let total = library::scan_folder_stream(&dir, &|| false, &mut |items| {
                if first_ms.is_nan() {
                    first_ms = start.elapsed().as_secs_f64() * 1000.0;
                    println!("BENCH scan #{round} first chunk {} items", items.len());
                }
                chunks += 1;
            });
            println!("BENCH scan #{round}: first={first_ms:.1}ms total={:.1}ms items={total} chunks={chunks}",
                start.elapsed().as_secs_f64() * 1000.0);
        }
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("bench-open") {
        // First-open path for a ZIP with many JPGs: listing
        // (resolve_target), first page extraction original vs
        // display-variant resize. Fresh cache per round = cold.
        let dir = PathBuf::from(&args[2]);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut img = image::RgbImage::new(1400, 2000);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = image::Rgb([((x * 7 + y) % 251) as u8,
                ((y * 5 + x) % 241) as u8, ((x + y) % 233) as u8]);
        }
        let mut jpg: Vec<u8> = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 85)
            .encode_image(&img).unwrap();
        println!("BENCH jpeg {}KB", jpg.len() / 1024);
        // Stored-method zip, 600 pages.
        let zip_path = dir.join("많은책.zip");
        {
            let mut out: Vec<u8> = Vec::new();
            let mut cd: Vec<u8> = Vec::new();
            let mut crc = 0xFFFF_FFFFu32;
            for &b in &jpg {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
                }
            }
            let crc = crc ^ 0xFFFF_FFFF;
            for i in 0..200 {
                let name = format!("{i:04}.jpg");
                let size = jpg.len() as u32;
                let offset = out.len() as u32;
                out.extend_from_slice(b"PK\x03\x04");
                for v in [20u16, 0, 0, 0, 0] { out.extend_from_slice(&v.to_le_bytes()); }
                out.extend_from_slice(&crc.to_le_bytes());
                out.extend_from_slice(&size.to_le_bytes());
                out.extend_from_slice(&size.to_le_bytes());
                out.extend_from_slice(&(name.len() as u16).to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(name.as_bytes());
                out.extend_from_slice(&jpg);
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
            for v in [0u16, 0, 200, 200] { out.extend_from_slice(&v.to_le_bytes()); }
            out.extend_from_slice(&cd_size.to_le_bytes());
            out.extend_from_slice(&cd_offset.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            std::fs::write(&zip_path, out).unwrap();
        }
        for round in 0..3 {
            let cache = dir.join(format!("cache{round}"));
            std::fs::create_dir_all(&cache).unwrap();
            let t = std::time::Instant::now();
            let book = library::resolve_target(&zip_path, &cache, &|_| {}, &|| false).unwrap();
            let list_ms = t.elapsed().as_secs_f64() * 1000.0;
            let pages = book["pages"].as_array().unwrap();
            let req = |i: usize, max_dim: Option<u32>| library::PageRequest {
                index: i,
                entry: pages[i]["entry"].as_str().unwrap().into(),
                size: pages[i]["size"].as_u64().unwrap_or(0),
                max_dim, force: false,
            };
            let t = std::time::Instant::now();
            library::get_archive_pages(&zip_path, &cache, &[req(0, None)], &|| false, false).unwrap();
            let orig_ms = t.elapsed().as_secs_f64() * 1000.0;
            let t = std::time::Instant::now();
            library::get_archive_pages(&zip_path, &cache,
                &[req(1, Some(1600)), req(2, Some(1600)), req(3, Some(1600))],
                &|| false, false).unwrap();
            let disp3_ms = t.elapsed().as_secs_f64() * 1000.0;
            println!("BENCH open #{round}: list={list_ms:.1}ms first-original={orig_ms:.1}ms sample3-display={disp3_ms:.1}ms pages={}",
                pages.len());
        }
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("db-test") {
        // Single-file DB: settings, thumbs, caps/LRU, expiry,
        // encryption on/off, foreign-DB unwrap failure, corruption
        // recovery, legacy file-cache migration. Korean keys included.
        let dir = PathBuf::from(&args[2]);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("viewshelf.db");
        let policy = db::ThumbPolicy {
            cap_bytes: 10_000,
            cap_count: 3,
            expire_days: 30,
            encrypt: true,
        };
        println!("DBTEST init={}", db::init(&db_path));
        db::set_policy(policy);
        // settings roundtrip (Korean values)
        assert!(db::save_settings_json("{\"title\":\"한글 설정\"}"));
        println!("DBTEST settings={:?}", db::load_settings_json());
        // encrypted thumb roundtrip
        let jpeg = vec![0xFFu8, 0xD8, 1, 2, 3, 4, 5];
        db::put_thumb("cover:벙어리123", "cover", &jpeg);
        println!("DBTEST enc-roundtrip={}", db::get_thumb("cover:벙어리123") == Some(jpeg.clone()));
        let stats = db::thumb_stats();
        println!("DBTEST stats count={} encrypted={}", stats.count, stats.encrypted);
        // raw DB file must not contain the plain thumbnail bytes
        let raw = std::fs::read(&db_path).unwrap();
        let needle: &[u8] = &[0xFF, 0xD8, 1, 2, 3, 4, 5];
        println!("DBTEST plain-absent={}", !raw.windows(needle.len()).any(|w| w == needle));
        // LRU + count cap: insert 4 more (cap 3), oldest evicted
        for i in 0..4 {
            db::put_thumb_at(&format!("cover:item{i}"), "cover", &jpeg, 9_999_999_999_000 + i);
        }
        let stats = db::thumb_stats();
        println!("DBTEST cap count={} oldest-evicted={}",
            stats.count, db::get_thumb("cover:벙어리123").is_none());
        // expiry: ancient row dies on policy re-apply
        db::put_thumb_at("cover:ancient", "cover", &jpeg, 1);
        db::set_policy(policy);
        println!("DBTEST expiry={}", db::get_thumb("cover:ancient").is_none());
        // encryption off conversion, then back on
        db::set_policy(db::ThumbPolicy { encrypt: false, ..policy });
        db::convert_encryption();
        let stats = db::thumb_stats();
        println!("DBTEST decrypt-all encrypted={} readable={}",
            stats.encrypted, db::get_thumb("cover:item3") == Some(jpeg.clone()));
        db::set_policy(policy);
        db::convert_encryption();
        let stats = db::thumb_stats();
        println!("DBTEST encrypt-all encrypted={} count={}", stats.encrypted, stats.count);
        // foreign DB: different machine identity -> encrypted thumbs
        // unreadable + purged, settings still readable, new thumbs work
        db::shutdown_for_test();
        std::env::set_var("COMIC_VIEWER_MACHINE_ID", "other-pc");
        println!("DBTEST foreign init={}", db::init(&db_path));
        db::set_policy(policy);
        println!("DBTEST foreign settings-ok={}", db::load_settings_json().is_some());
        // Unwrap failure = session miss only: rows are NOT deleted,
        // and new encrypted stores are skipped (never plaintext).
        let count_before = db::thumb_stats().count;
        println!("DBTEST foreign thumb-miss={}", db::get_thumb("cover:item3").is_none());
        println!("DBTEST foreign rows-kept={}", db::thumb_stats().count == count_before && count_before > 0);
        let stored = db::put_thumb("cover:newpc", "cover", &jpeg);
        println!("DBTEST foreign new-thumb-skipped={}", !stored && db::get_thumb("cover:newpc").is_none());
        // Back on the home machine the same rows decrypt again.
        db::shutdown_for_test();
        std::env::remove_var("COMIC_VIEWER_MACHINE_ID");
        println!("DBTEST home init={}", db::init(&db_path));
        db::set_policy(policy);
        println!("DBTEST home thumb-revived={}", db::get_thumb("cover:item3") == Some(jpeg.clone()));
        // clear + vacuum shrinks / empties
        let removed = db::clear_thumbs();
        println!("DBTEST clear removed={} count={}", removed, db::thumb_stats().count);
        // legacy file-cache migration: covers/<key>/cover.jpg + thumbs/
        let cache = dir.join("cache");
        let cover_dir = cache.join("covers").join("legacykey123-fnv");
        std::fs::create_dir_all(&cover_dir).unwrap();
        std::fs::create_dir_all(cache.join("thumbs")).unwrap();
        // minimal valid JPEG via image crate
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 30, 30]));
        img.save(cover_dir.join("cover.jpg")).unwrap();
        let imported = library::migrate_legacy_thumbs(&cache);
        println!("DBTEST migrate imported={} readable={} dirs-gone={}",
            imported,
            db::get_thumb("cover:legacykey123-fnv:480").is_some(),
            !cache.join("covers").exists() && !cache.join("thumbs").exists());
        // corruption recovery: garbage file -> backup + recreate
        db::shutdown_for_test();
        std::fs::write(&db_path, b"not a sqlite file at all, just garbage bytes......").unwrap();
        println!("DBTEST corrupt init={}", db::init(&db_path));
        db::set_policy(policy);
        println!("DBTEST corrupt settings-empty={}", db::load_settings_json().is_none());
        let backups = std::fs::read_dir(&dir).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("corrupt")).count();
        println!("DBTEST corrupt backups={backups}");
        // H1: init must not enforce the default policy. Store under
        // a raised cap, restart (init only), rows must survive;
        // enforcement happens only when the real policy is applied.
        let big_policy = db::ThumbPolicy { cap_bytes: 10_000_000, cap_count: 5000, expire_days: 3650, encrypt: true };
        db::set_policy(big_policy);
        for i in 0..10 {
            db::put_thumb_at(&format!("cover:keep{i}"), "cover", &jpeg, 9_999_999_999_000 + i);
        }
        db::shutdown_for_test();
        println!("DBTEST h1 init={}", db::init(&db_path));
        println!("DBTEST h1 kept-after-init={}", db::thumb_stats().count >= 10);
        db::set_policy(policy); // cap_count=3 now enforces
        println!("DBTEST h1 enforced-after-policy={}", db::thumb_stats().count <= 3);
        // M11: a single thumbnail larger than the cap is refused.
        let huge = vec![0xFFu8; 20_000];
        println!("DBTEST oversize-refused={}", !db::put_thumb("cover:huge", "cover", &huge));
        // M1: saved passwords wrap roundtrip, no plaintext in file,
        // foreign machine cannot read them.
        db::set_policy(big_policy);
        let pws = vec!["qa1234".to_string(), "한글비밀번호".to_string()];
        println!("DBTEST pw stored={}", db::store_saved_passwords(&pws));
        println!("DBTEST pw roundtrip={}", db::load_saved_passwords() == Some(pws.clone()));
        let raw = std::fs::read(&db_path).unwrap();
        let needle = "한글비밀번호".as_bytes();
        println!("DBTEST pw plain-absent={}", !raw.windows(needle.len()).any(|w| w == needle));
        db::shutdown_for_test();
        std::env::set_var("COMIC_VIEWER_MACHINE_ID", "other-pc");
        db::init(&db_path);
        println!("DBTEST pw foreign-none={}", db::load_saved_passwords().is_none());
        db::shutdown_for_test();
        std::env::remove_var("COMIC_VIEWER_MACHINE_ID");
        db::init(&db_path);
        db::set_policy(big_policy);
        println!("DBTEST pw home-roundtrip={}", db::load_saved_passwords() == Some(pws));
        println!("DBTEST pw erased={}", db::store_saved_passwords(&[]) && db::load_saved_passwords().is_none());
        // M12: corrupt backups are capped.
        for _ in 0..5 {
            db::shutdown_for_test();
            std::fs::write(&db_path, b"garbage again, not sqlite............").unwrap();
            db::init(&db_path);
        }
        let backups = std::fs::read_dir(&dir).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("corrupt")).count();
        println!("DBTEST corrupt backups-capped={}", backups <= 3);
        // v1.5.0 schema takeover: old-shape DB upgrades in place,
        // incompatible table resets without losing settings.
        db::shutdown_for_test();
        let _ = std::fs::remove_file(&db_path);
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL);
                 CREATE TABLE settings (
                     id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL);
                 CREATE TABLE thumbs (
                     key TEXT PRIMARY KEY, kind TEXT NOT NULL,
                     data BLOB NOT NULL,
                     encrypted INTEGER NOT NULL DEFAULT 0,
                     bytes INTEGER NOT NULL, created_at INTEGER NOT NULL,
                     accessed_at INTEGER NOT NULL);
                 INSERT INTO settings VALUES (1, '{\"librarySort\":\"author\"}');
                 PRAGMA user_version=1;",
            ).unwrap();
        }
        println!("DBTEST schema old-init={}", db::init(&db_path));
        println!("DBTEST schema old-settings-kept={}",
            db::load_settings_json().map(|j| j.contains("author")).unwrap_or(false));
        println!("DBTEST folder-view save={} get={:?}",
            db::save_folder_view("path:D:/comics", "author", "desc"),
            db::get_folder_view("path:D:/comics"));
        println!("DBTEST resume save={} load={}",
            db::save_resume("{\"item\":{\"path\":\"D:/comics/book.zip\"},\"page\":42}"),
            db::load_resume().map(|j| j.contains("\"page\":42")).unwrap_or(false));
        println!("DBTEST resume clear={} gone={}",
            db::clear_resume(), db::load_resume().is_none());
        db::shutdown_for_test();
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "DROP TABLE thumbs;
                 CREATE TABLE thumbs (key TEXT PRIMARY KEY, payload TEXT);",
            ).unwrap();
        }
        println!("DBTEST schema reset-init={}", db::init(&db_path));
        println!("DBTEST schema reset-settings-kept={}",
            db::load_settings_json().map(|j| j.contains("author")).unwrap_or(false));
        println!("DBTEST DONE");
        return;
    }


    if args.get(1).map(|s| s.as_str()) == Some("sec-test") {
        // Security regression: hostile archives generated at runtime
        // (traversal, declared-size lie / zip bomb, entry flood,
        // listing flood, '@' entry, symlink entry, batch caps).
        let dir = PathBuf::from(&args[2]);
        let fixtures = PathBuf::from(&args[3]);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("cache");
        let no_cancel = || false;
        let progress = |_p: u32| {};
        let jpg: Vec<u8> = {
            // Minimal JPEG-ish payload; content only needs a size.
            let mut v = vec![0xFFu8, 0xD8];
            v.extend(std::iter::repeat(0x11u8).take(2000));
            v
        };
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in data {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
                }
            }
            crc ^ 0xFFFF_FFFF
        }
        // Stored-method zip writer with a declared-size override.
        fn write_zip(path: &Path, entries: &[(&str, &[u8], Option<u32>)]) {
            let mut out: Vec<u8> = Vec::new();
            let mut cd: Vec<u8> = Vec::new();
            for (name, data, declared) in entries {
                let crc = crc32(data);
                let size = declared.unwrap_or(data.len() as u32);
                let offset = out.len() as u32;
                out.extend_from_slice(b"PK\x03\x04");
                out.extend_from_slice(&20u16.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(&crc.to_le_bytes());
                out.extend_from_slice(&size.to_le_bytes());
                out.extend_from_slice(&size.to_le_bytes());
                out.extend_from_slice(&(name.len() as u16).to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(name.as_bytes());
                out.extend_from_slice(data);
                cd.extend_from_slice(b"PK\x01\x02");
                cd.extend_from_slice(&20u16.to_le_bytes());
                cd.extend_from_slice(&20u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&crc.to_le_bytes());
                cd.extend_from_slice(&size.to_le_bytes());
                cd.extend_from_slice(&size.to_le_bytes());
                cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u32.to_le_bytes());
                cd.extend_from_slice(&offset.to_le_bytes());
                cd.extend_from_slice(name.as_bytes());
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
            std::fs::write(path, out).unwrap();
        }
        fn pages_of(v: &serde_json::Value) -> Vec<library::PageRequest> {
            v["pages"].as_array().map(|pages| {
                pages.iter().enumerate().map(|(i, p)| library::PageRequest {
                    index: i,
                    entry: p["entry"].as_str().unwrap_or("").into(),
                    size: p["size"].as_u64().unwrap_or(0), max_dim: None, force: false,
                }).collect()
            }).unwrap_or_default()
        }

        // 1. Traversal entries stay contained; normal page served.
        let target = fixtures.join("evil-traversal.zip");
        let resolved = library::resolve_target(&target, &cache, &progress, &no_cancel);
        let (mut ok, mut contained) = (false, true);
        if let Ok(v) = &resolved {
            let reqs = pages_of(v);
            if let Ok(got) = library::get_archive_pages_nested(&target, &cache, &reqs, None, &no_cancel, false) {
                ok = !got.is_empty();
                contained = got.iter().all(|r| r.path.as_ref().map(|p| p.starts_with(&cache)).unwrap_or(true));
            }
        }
        let escaped = dir.join("evil.jpg").exists() || dir.join("evil2.jpg").exists()
            || cache.join("evil.jpg").exists();
        println!("SECTEST traversal served={ok} contained={} no-escape={}",
            contained, !escaped);

        // 2. '@' entry in tar: bounded extract-all route serves it.
        let target = fixtures.join("evil-at.tar");
        let resolved = library::resolve_target(&target, &cache, &progress, &no_cancel);
        let mut ok = false;
        if let Ok(v) = &resolved {
            let reqs = pages_of(v);
            if let Ok(got) = library::get_archive_pages_nested(&target, &cache, &reqs, None, &no_cancel, false) {
                ok = got.len() == 2;
            }
        }
        println!("SECTEST at-entry served={ok}");

        // 3. Symlink entry excluded at listing; normal page served.
        let target = fixtures.join("evil-symlink.tar");
        let resolved = library::resolve_target(&target, &cache, &progress, &no_cancel);
        let (mut excluded, mut served) = (false, false);
        if let Ok(v) = &resolved {
            let reqs = pages_of(v);
            excluded = reqs.len() == 1 && reqs[0].entry == "002.jpg";
            if let Ok(got) = library::get_archive_pages_nested(&target, &cache, &reqs, None, &no_cancel, false) {
                served = got.iter().any(|r| r.path.is_some());
            }
        }
        println!("SECTEST symlink excluded={excluded} served={served}");

        // 4. Declared-size lie: deflate expands to 64MB, listing
        // claims 10 bytes. Built-in ZIP rejects on size; the 7z
        // fallback must be killed by the staging cap, quickly, with
        // no staging leftovers.
        let bomb = dir.join("bomb.zip");
        {
            use std::io::Write as _;
            let raw = vec![0u8; 64 * 1024 * 1024];
            let mut enc = flate2::write::DeflateEncoder::new(
                Vec::new(), flate2::Compression::fast());
            enc.write_all(&raw).unwrap();
            let comp = enc.finish().unwrap();
            // Hand-write deflate zip with declared size 10.
            let name = "001.jpg";
            let crc = crc32(&raw);
            let mut out: Vec<u8> = Vec::new();
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            out.extend_from_slice(&10u32.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&comp);
            let cd_offset = out.len() as u32;
            let mut cd: Vec<u8> = Vec::new();
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&8u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            cd.extend_from_slice(&10u32.to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
            let cd_size = cd.len() as u32;
            out.extend_from_slice(&cd);
            out.extend_from_slice(b"PK\x05\x06");
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&cd_size.to_le_bytes());
            out.extend_from_slice(&cd_offset.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            std::fs::write(&bomb, out).unwrap();
        }
        let t0 = std::time::Instant::now();
        let resolved = library::resolve_target(&bomb, &cache, &progress, &no_cancel);
        let mut bomb_refused = false;
        if let Ok(v) = &resolved {
            let reqs = pages_of(v);
            match library::get_archive_pages_nested(&bomb, &cache, &reqs, None, &no_cancel, false) {
                Err(e) => bomb_refused = e.contains("너무 커"),
                Ok(got) => bomb_refused = got.is_empty(),
            }
        }
        fn has_staging(dir: &Path) -> bool {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    if e.file_name().to_string_lossy().contains("staging") {
                        return true;
                    }
                    if e.path().is_dir() && has_staging(&e.path()) {
                        return true;
                    }
                }
            }
            false
        }
        println!("SECTEST bomb refused={bomb_refused} fast={} staging-clean={}",
            t0.elapsed() < std::time::Duration::from_secs(60),
            !has_staging(&cache));

        // 5. Entry flood: 100_001 entries refused at listing parse.
        let many = dir.join("many.zip");
        {
            let names: Vec<String> = (0..100_001).map(|i| format!("{i:06}.jpg")).collect();
            let entries: Vec<(&str, &[u8], Option<u32>)> =
                names.iter().map(|n| (n.as_str(), &jpg[..], None)).collect();
            write_zip(&many, &entries);
        }
        let resolved = library::resolve_target(&many, &cache, &progress, &no_cancel);
        println!("SECTEST many-entries refused={}",
            matches!(&resolved, Err(e) if e.contains("너무 많")));

        // 6. Listing flood: fake7z spews >64MB for a 7z archive.
        std::env::set_var("FAKE7Z_FLOOD", "1");
        let t0 = std::time::Instant::now();
        let resolved = library::resolve_target(
            &fixtures.join("book.7z"), &cache, &progress, &no_cancel);
        std::env::remove_var("FAKE7Z_FLOOD");
        println!("SECTEST listing-flood refused={} fast={}",
            matches!(&resolved, Err(e) if e.contains("목록이 너무 커")),
            t0.elapsed() < std::time::Duration::from_secs(60));

        // 7. get_pages batch cap: 200 requests -> at most 128 served.
        let target = fixtures.join("big.zip");
        let resolved = library::resolve_target(&target, &cache, &progress, &no_cancel);
        let mut capped = false;
        if let Ok(v) = &resolved {
            let reqs: Vec<_> = pages_of(v).into_iter().take(200).collect();
            if let Ok(got) = library::get_archive_pages_nested(&target, &cache, &reqs, None, &no_cancel, false) {
                capped = got.len() <= 128 && !got.is_empty();
            }
        }
        println!("SECTEST batch-cap capped={capped}");

        // 8. ComicInfo entity bomb parses in linear time.
        let xml = format!("<ComicInfo><Title>{}</Title></ComicInfo>",
            "&".repeat(1_000_000));
        let t0 = std::time::Instant::now();
        let _ = core::parse_comic_info(&xml);
        println!("SECTEST xml-entity fast={}",
            t0.elapsed() < std::time::Duration::from_secs(2));

        // 9. Listing parser entry cap (unit level).
        let mut text = String::from("----------\n");
        for i in 0..100_001 {
            text.push_str(&format!("Path = {i:06}.jpg\nSize = 1\n\n"));
        }
        let (entries, truncated) = library::parse_archive_contents_capped(&text);
        println!("SECTEST parse-cap truncated={} len={}",
            truncated, entries.len());
        println!("SECTEST DONE");
        return;
    }


    if args.get(1).map(|s| s.as_str()) == Some("photo-test") {
        // v2.8.0: RAW preview/EXIF/XMP/pairing + PDF plugin-missing.
        let fixtures = PathBuf::from(&args[2]);
        let work = PathBuf::from(&args[3]);
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).unwrap();
        let photos = fixtures.join("photos");
        let items = library::scan_folder(&photos);
        let photo_items: Vec<_> = items.iter().filter(|i| i.kind == "photo").collect();
        let paired = photo_items.iter().filter(|i| i.paired_jpeg).count();
        println!("PHOTOTEST scan photos={} paired={} total={}",
            photo_items.len(), paired, items.len());
        let dng = photos.join("한강 노을.dng");
        let preview = library::raw_preview(&dng);
        println!("PHOTOTEST preview ok={} w={} h={}",
            preview.is_some(),
            preview.as_ref().map(|p| p.width).unwrap_or(0),
            preview.as_ref().map(|p| p.height).unwrap_or(0));
        let exif = library::photo_exif(&dng);
        println!("PHOTOTEST exif summary={}",
            exif.as_ref().map(|e| e.summary()).unwrap_or_default());
        let jpg_exif = library::photo_exif(&photos.join("한강 노을.jpg"));
        println!("PHOTOTEST jpeg-exif ok={}",
            jpg_exif.map(|e| !e.summary().is_empty()).unwrap_or(false));
        // XMP roundtrip on a copy, preserving unknown fields.
        let copy = work.join("복사본.dng");
        std::fs::copy(&dng, &copy).unwrap();
        let sidecar = library::xmp_sidecar_path(&copy);
        std::fs::write(&sidecar,
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:CreatorTool=\"OtherTool\"/></rdf:RDF></x:xmpmeta>").unwrap();
        let wrote = library::write_xmp_mark(&copy,
            library::PhotoMark { rating: 4, flag: "pick" },
            Some("pick")).is_ok();
        let read = library::read_xmp_mark(&copy);
        let preserved = std::fs::read_to_string(&sidecar)
            .map(|s| s.contains("OtherTool")).unwrap_or(false);
        println!("PHOTOTEST xmp wrote={} rating={} flag={} preserved={}",
            wrote,
            read.as_ref().map(|m| m.rating).unwrap_or(0),
            read.as_ref().map(|m| m.flag).unwrap_or(""),
            preserved);
        // v2.8.5 XMP: rating-only write preserves a foreign Label;
        // Rating -1 reads back as rating 0 + reject flag.
        std::fs::write(&sidecar,
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"2\" xmp:Label=\"Blue\"/></rdf:RDF></x:xmpmeta>").unwrap();
        let _ = library::write_xmp_mark(&copy,
            library::PhotoMark { rating: 5, flag: "" }, None);
        let label_kept = std::fs::read_to_string(&sidecar)
            .map(|x| x.contains("xmp:Label=\"Blue\"")).unwrap_or(false);
        std::fs::write(&sidecar,
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"-1\"/></rdf:RDF></x:xmpmeta>").unwrap();
        let neg = library::read_xmp_mark(&copy);
        println!("PHOTOTEST xmp-label kept={} neg-rating={} neg-flag={}",
            label_kept,
            neg.as_ref().map(|m| m.rating).unwrap_or(-99),
            neg.as_ref().map(|m| m.flag).unwrap_or(""));
        // PDF without plugin -> notice token.
        let pdf_item = library::scan_folder(&fixtures).into_iter()
            .find(|i| i.kind == "pdf");
        println!("PHOTOTEST pdf-item found={}", pdf_item.is_some());
        if let Some(item) = pdf_item {
            let opened = library::open_book(&item, &work, &|_| {}, &|| false);
            println!("PHOTOTEST pdf-open err={}",
                opened.err().unwrap_or_default());
        }
        // Plugin hash refusal: bogus dll + wrong sidecar.
        library::set_plugins_base(&work);
        let plugins = work.join("plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        std::fs::write(plugins.join("viewshelf-raw.dll"), b"not a dll").unwrap();
        std::fs::write(plugins.join("viewshelf-raw.dll.sha256"),
            "0".repeat(64)).unwrap();
        let status = library::plugin_status("raw");
        println!("PHOTOTEST plugin-hash state={}", status.state);
        // v2.8.5 manual placement: a plugin ZIP in plugins/ reads
        // as installed on a status query WITHOUT being unpacked
        // or loaded; first actual use unpacks it.
        let _ = std::fs::remove_file(plugins.join("viewshelf-raw.dll"));
        let _ = std::fs::remove_file(plugins.join("viewshelf-raw.dll.sha256"));
        write_stored_zip(&plugins.join("viewshelf-plugin-raw.zip"),
            &[("viewshelf-raw.dll", b"not a dll")]);
        let status = library::plugin_status("raw");
        let before_use = plugins.join("viewshelf-raw.dll").is_file();
        let _ = library::plugin_render("raw", &dng, 0);
        println!("PHOTOTEST plugin-local-zip installed={} state={} before-use={}",
            plugins.join("viewshelf-raw.dll").is_file(), status.state,
            before_use);
        // v2.8.4 convert replaces the original in place.
        let conv_dir = work.join("conv");
        std::fs::create_dir_all(&conv_dir).unwrap();
        let conv_src = conv_dir.join("변환대상.zip");
        std::fs::copy(fixtures.join("plain.zip"), &conv_src).unwrap();
        let conv_item = library::scan_folder(&conv_dir).into_iter()
            .find(|i| i.kind == "archive");
        let conv = conv_item.as_ref().map(|item|
            library::convert_archive(item, &work.join("conv-cache"), &|_| {}));
        let conv_ok = matches!(&conv, Some(Ok(v)) if v["replaced"] == true
            && v["path"].as_str() == Some(conv_src.to_string_lossy().as_ref()));
        let leftovers = std::fs::read_dir(&conv_dir).map(|d| d.count())
            .unwrap_or(0);
        println!("PHOTOTEST convert-replace ok={} files={}", conv_ok, leftovers);
        // v2.8.5 convert refusals: virtual kinds, duplicate entry
        // names; preview counts non-image entries for the dialog.
        let mut chapter = conv_item.clone().unwrap();
        chapter.kind = "archive-chapter".to_string();
        let chapter_err = library::convert_archive(
            &chapter, &work.join("conv-cache"), &|_| {})
            .err().unwrap_or_default();
        let dup_src = conv_dir.join("dup.zip");
        write_stored_zip(&dup_src, &[
            ("001.jpg", b"a"), ("001.jpg", b"b"), ("info.txt", b"x")]);
        let dup_item = library::scan_folder(&conv_dir).into_iter()
            .find(|i| i.path.ends_with("dup.zip"));
        let dup_err = dup_item.as_ref().map(|item|
            library::convert_preview(item).err().unwrap_or_default())
            .unwrap_or_default();
        let ci_src = conv_dir.join("ci.cbz");
        std::fs::copy(fixtures.join("comicinfo.cbz"), &ci_src).unwrap();
        let ci_item = library::scan_folder(&conv_dir).into_iter()
            .find(|i| i.path.ends_with("ci.cbz"));
        let ci_preview = ci_item.as_ref()
            .and_then(|item| library::convert_preview(item).ok());
        println!("PHOTOTEST convert-refuse chapter={} dup={} nonimage={}",
            chapter_err, dup_err,
            ci_preview.as_ref()
                .map(|v| v["nonImageCount"].as_u64().unwrap_or(99))
                .unwrap_or(99));
        println!("PHOTOTEST DONE");
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("cancel-test") {
        // Slow listing must abort promptly when cancelled.
        let target = PathBuf::from(&args[2]);
        let cache = PathBuf::from(&args[3]);
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag2 = flag.clone();
        let t0 = std::time::Instant::now();
        let handle = std::thread::spawn(move || {
            library::resolve_target(&target, &cache, &|_| {}, &move || {
                flag2.load(std::sync::atomic::Ordering::SeqCst)
            })
        });
        std::thread::sleep(std::time::Duration::from_millis(400));
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        let res = handle.join().unwrap();
        println!("CANCEL elapsed={:?} result={:?}", t0.elapsed(),
            res.map(|_| "ok".to_string()).unwrap_or_else(|e| e));
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("kill-test") {
        // kill_all_children must terminate a hung 7z child.
        let target = PathBuf::from(&args[2]);
        let cache = PathBuf::from(&args[3]);
        let handle = std::thread::spawn(move || {
            library::resolve_target(&target, &cache, &|_| {}, &|| false)
        });
        std::thread::sleep(std::time::Duration::from_millis(600));
        let t0 = std::time::Instant::now();
        library::kill_all_children();
        let res = handle.join().unwrap();
        println!("KILL elapsed={:?} result={:?}", t0.elapsed(),
            res.map(|_| "ok".to_string()).unwrap_or_else(|e| e));
        return;
    }
    let cache = PathBuf::from(&args[2]);
    let target = PathBuf::from(&args[1]);
    let no_cancel = || false;
    let progress = |_p: u32| {};
    // NOTE: QA_PASSWORD is set by run_qa.sh password cases, but the
    // backend API cannot receive a password yet. When it can, pass
    // std::env::var("QA_PASSWORD") through here.
    if let Ok(pw) = std::env::var("QA_PASSWORD") {
        library::submit_password(&pw);
        println!("QA_PASSWORD submitted to backend session");
    }
    match library::resolve_target(&target, &cache, &progress, &no_cancel) {
        Ok(v) => {
            println!("RESOLVE OK type={} pages={} chapters={}",
                v["type"].as_str().unwrap_or("?"),
                v["pages"].as_array().map(|a| a.len()).unwrap_or(0),
                v["chapters"].as_array().map(|a| a.len()).unwrap_or(0));
            // Dump any metadata-ish fields the backend may add
            // (ComicInfo title/series, password flags, ...) so run_qa.sh
            // can assert on them without another harness change.
            if let Some(obj) = v.as_object() {
                let keys: Vec<&String> = obj.keys().collect();
                println!("  keys={keys:?}");
                for k in ["title", "series", "author", "writer", "summary",
                          "metadata", "comicInfo", "comic_info",
                          "passwordRequired", "password_required",
                          "encrypted", "needsPassword"] {
                    if let Some(val) = obj.get(k) {
                        println!("  {k}={val}");
                    }
                }
            }
            if let Some(pages) = v["pages"].as_array() {
                for p in pages.iter().take(3) { println!("  page name={} entry={} size={} path={}", p["name"], p["entry"], p["size"], p["path"]); }
                // try get first pages if streaming
                if v["streaming"].as_bool() == Some(true) {
                    let reqs: Vec<library::PageRequest> = pages.iter().take(3).enumerate().map(|(i,p)| library::PageRequest{
                        index: i, entry: p["entry"].as_str().unwrap_or("").into(), size: p["size"].as_u64().unwrap_or(0), max_dim: None, force: false}).collect();
                    let nested = v["item"]["nestedEntry"].as_str();
                    match library::get_archive_pages_nested(&target, &cache, &reqs, nested, &no_cancel, false) {
                        Ok(got) => println!("GET_PAGES OK {} -> {:?}", got.len(), got.iter().map(|r| (r.index, r.path.as_ref().map(|p| p.exists()).unwrap_or(false), r.path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m|m.len()).unwrap_or(0))).collect::<Vec<_>>()),
                        Err(e) => println!("GET_PAGES ERR {e}"),
                    }
                }
            }
            if let Some(ch) = v["chapters"].as_array() {
                for c in ch { println!("  chapter {}", c["name"]); }
            }
        }
        Err(e) => println!("RESOLVE ERR {e}"),
    }
    // cover test for archive/folder item via scan of parent
    if let Some(parent) = target.parent() {
        let items = library::scan_folder(parent);
        println!("SCAN parent {} items: {:?}", items.len(), items.iter().map(|i| format!("{}:{}", i.kind, i.name)).collect::<Vec<_>>());
        for it in items.iter().filter(|i| Path::new(&i.path)==target) {
            match library::cover_for_stage(it, &cache, 0, &no_cancel, "full").map(|(u, _)| u) {
                Some(p) if p.starts_with("data:") => {
                    println!("COVER OK data-url len={}", p.len())
                }
                Some(p) => println!("COVER OK {p} exists={}", Path::new(&p).exists()),
                None => println!("COVER NONE"),
            }
        }
    }
}
