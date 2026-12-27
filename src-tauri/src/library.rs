//! Filesystem scanning + archive streaming.
//! Archives (zip/cbz/rar/cbr/7z/cb7/tar family, split volumes, and
//! signature-detected files with foreign extensions) are opened by
//! listing their entries only; individual pages are extracted on demand
//! into a bounded LRU cache. ZIP files are listed and extracted by a
//! built-in central-directory parser (legacy CP949/Shift-JIS/GBK entry
//! names decoded properly, ZipCrypto supported); everything else goes
//! through the embedded 7-Zip console binary (7z.exe + 7z.dll, unpacked
//! to temp on first use so the app stays a single portable exe), with
//! session passwords tried automatically. Archives inside archives
//! surface as nested-archive chapters and are materialized into the
//! cache on open (depth-limited). A multi-GB archive therefore opens
//! as fast as its central directory / header can be read, and only
//! pages the user actually views ever hit the disk. Pages are served
//! to the frontend through Tauri's asset protocol.

use crate::core::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// ComicInfo.xml display metadata, present only when the book has one.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
}

impl From<ComicMetadata> for Metadata {
    fn from(m: ComicMetadata) -> Self {
        Metadata {
            title: m.title,
            series: m.series,
            writer: m.writer,
            number: m.number,
            volume: m.volume,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    pub file_name: String,
    pub path: String,
    /// 'archive' | 'archive-chapter' | 'nested-archive' | 'folder' | 'container'
    pub kind: String,
    pub ext: String,
    pub size: Option<u64>,
    pub mtime: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub self_images: bool,
    /// Leading bracket tags parsed from the name: "[작가][장르] 제목".
    #[serde(default)]
    pub tags: Vec<String>,
    /// Display title with leading tags removed.
    #[serde(default)]
    pub title: String,
    /// For virtual chapter items inside an archive: entry prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_prefix: Option<String>,
    /// Page count for virtual chapter items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_count: Option<usize>,
    /// For nested-archive items: the archive entry name inside the
    /// outer archive at `path`. A chain of two levels is joined with
    /// a unit separator (\u{1f}); the frontend treats it as opaque
    /// and passes it back to get_pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nested_entry: Option<String>,
    /// ComicInfo.xml metadata, when the book carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Metadata>,
    /// Photo culling mark (kind "photo"): 0 unrated, 1..=5
    /// stars; flag "pick" | "reject" | "" (reject only here,
    /// never a negative rating). Filled from the
    /// DB/XMP at scan time by main.rs; 0/"" elsewhere.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub rating: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub flag: String,
    /// RAW+JPEG pair absorbed into this photo item.
    #[serde(default, skip_serializing_if = "is_false")]
    pub paired_jpeg: bool,
}

pub(crate) fn is_zero_i32(v: &i32) -> bool { *v == 0 }

pub(crate) fn is_false(b: &bool) -> bool { !*b }

pub(crate) fn mtime_ms(md: &fs::Metadata) -> f64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}


/* Domain modules. The public interface stays flat at
   `library::` via the re-exports below, so main.rs / db.rs /
   the QA harness keep using the same paths as before the split.
   Explicit #[path]s: the QA harness includes this file with
   #[path = ".../library.rs"], where bare `mod x;` would resolve
   next to library.rs instead of under library/. */
#[path = "library/concurrency.rs"]
mod concurrency;
#[path = "library/password.rs"]
mod password;
#[path = "library/scan.rs"]
mod scan;
#[path = "library/seven.rs"]
mod seven;
#[path = "library/archive.rs"]
mod archive;
#[path = "library/zip.rs"]
mod zip;
#[path = "library/extract.rs"]
mod extract;
#[path = "library/pages.rs"]
mod pages;
#[path = "library/nested.rs"]
mod nested;
#[path = "library/cover.rs"]
mod cover;
#[path = "library/open.rs"]
mod open;
#[path = "library/cache.rs"]
mod cache;
#[path = "library/text.rs"]
mod text;
#[path = "library/photo.rs"]
mod photo;
#[path = "library/plugin.rs"]
mod plugin;

#[cfg(test)]
#[path = "library/tests.rs"]
mod tests;

#[allow(unused_imports)]
pub(crate) use concurrency::*;
#[allow(unused_imports)]
pub use password::{clear_all_passwords, set_filename_encoding, submit_password, set_session_passwords};
#[allow(unused_imports)]
pub(crate) use password::*;
#[allow(unused_imports)]
pub use scan::{fs_path, scan_folder_stream, scan_folder_stream_ex, ScanOutcome, scan_folder, folder_unreadable, PageImage, collect_images, collect_images_cancellable, FolderIndex, build_folder_index, collect_folder_index_names, index_from_entries, folder_index_probe, index_group_for_key};
#[allow(unused_imports)]
pub(crate) use scan::*;
#[allow(unused_imports)]
pub use seven::{kill_all_children};
#[allow(unused_imports)]
pub(crate) use seven::*;
#[allow(unused_imports)]
pub use archive::{ArchiveEntry, entry_norm, ContentEntry, MAX_ARCHIVE_ENTRIES, parse_archive_contents, parse_archive_contents_capped, parse_archive_listing_capped, is_fatal_error, user_error, ArchiveEntryInfo, ArchiveListing, MAX_LISTED_ENTRIES, list_archive_entries};
#[allow(unused_imports)]
pub(crate) use archive::*;
#[allow(unused_imports)]
pub(crate) use zip::*;
#[allow(unused_imports)]
pub(crate) use extract::*;
pub(crate) use text::*;
#[allow(unused_imports)]
pub use pages::{MAX_SINGLE_PAGE_BYTES, MAX_ARCHIVE_PAGES, PAGE_CACHE_CAP_BYTES, TOTAL_CACHE_CAP_BYTES, PageRequest, PageResult, get_archive_pages_nested, get_archive_pages};
#[allow(unused_imports)]
pub(crate) use pages::*;
#[allow(unused_imports)]
pub use nested::{MAX_NESTED_BYTES};
#[allow(unused_imports)]
pub(crate) use nested::*;
#[allow(unused_imports)]
pub use cover::{cover_for_stage, page_thumbnail, migrate_legacy_thumbs};
#[allow(unused_imports)]
pub(crate) use cover::*;
#[allow(unused_imports)]
pub use open::{open_book, resolve_target};
#[allow(unused_imports)]
pub(crate) use open::*;
#[allow(unused_imports)]
pub use cache::{prune_cache, prepare_cache_root, self_check};
pub use photo::{is_raw_name, is_photo_name, raw_preview, photo_exif, jpeg_exif, paired_jpeg, jpeg_has_raw_pair, read_xmp_mark, write_xmp_mark, normalize_mark, xmp_sidecar_path, ExifInfo, PhotoMark, RAW_EXTS};
#[allow(unused_imports)]
pub(crate) use photo::*;
pub use pages::photo_page_jpeg;
pub use plugin::{convert_archive, convert_preview, cancel_convert, check_update, download_update, apply_update_and_restart, cleanup_old_exe, confirm_update_start, set_plugins_base, plugins_dir, plugin_status, all_plugin_status, plugin_available, plugin_page_count, plugin_render, download_plugin, plugin_dll_name, plugin_zip_name, PluginStatus};
#[allow(unused_imports)]
pub(crate) use plugin::*;
#[allow(unused_imports)]
pub(crate) use cache::*;


/// Fill rating/flag on photo items: DB first, XMP sidecar as
/// fallback (imported into the DB so later scans skip the file
/// read). Only photo items pay the sidecar stat.
pub fn decorate_photo_marks(items: &mut [Item]) {
    let paths: Vec<String> = items
        .iter()
        .filter(|i| i.kind == "photo")
        .map(|i| i.path.clone())
        .collect();
    if paths.is_empty() {
        return;
    }
    let marks = crate::db::photo_marks_for(&paths);
    for item in items.iter_mut() {
        if item.kind != "photo" {
            continue;
        }
        if let Some((rating, flag)) = marks.get(&item.path) {
            item.rating = *rating;
            item.flag = flag.clone();
        } else if let Some(mark) =
            photo::read_xmp_mark(std::path::Path::new(&item.path))
        {
            crate::db::save_photo_mark(&item.path, mark.rating, mark.flag);
            item.rating = mark.rating;
            item.flag = mark.flag.to_string();
        }
    }
}
