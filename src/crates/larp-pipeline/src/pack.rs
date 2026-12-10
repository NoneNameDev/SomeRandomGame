//! Append-only packed cache store (`.lpc`) with an in-memory hash index and
//! fast sidecar index (`.lpc.idx`).
//!
//! Replaces tens of thousands of loose NTFS files (`blobs/<xx>/<hash>`,
//! `shader_cache/<xx>/<hash>`) with two files:
//! - `<name>.lpc` — append-only data file containing 64-byte self-describing
//!   headers + optional fast-deflate payloads (`zlib-rs` level 1 when it saves
//!   >= 12%, otherwise stored raw).
//! - `<name>.lpc.idx` — append-only 64-byte index records so startup loads
//!   100,000+ entries in a few milliseconds without scanning the data file.
//!
//! Crash safety:
//! - Readers use positional `seek_read` on a shared read handle (zero
//!   `CreateFileW`/`CloseHandle` syscalls per lookup, never contending with
//!   the writer's file pointer).
//! - If `.lpc.idx` is missing, corrupt, or behind `.lpc` (e.g. after a crash),
//!   startup seamlessly resumes scanning `.lpc` from the last indexed offset
//!   and ignores any truncated tail record.
//! - Re-appending an existing key updates the in-memory index to the newest
//!   offset (last-write-wins on rescan).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

#[cfg(windows)]
use std::os::windows::fs::FileExt;
#[cfg(unix)]
use std::os::unix::fs::FileExt;

/// Magic bytes for each data record in `<name>.lpc`.
const REC_MAGIC: &[u8; 8] = b"LARPLPC1";
/// Size of one data record header in bytes.
const REC_HEADER: usize = 64;

/// Magic bytes for `<name>.lpc.idx` header.
const IDX_MAGIC: &[u8; 8] = b"LARPIDX1";
/// Size of one index record in bytes:
/// key (32) + data_offset (8) + raw_len (4) + stored_len (4) + flags (4) + hash (12) = 64 bytes.
const IDX_REC_SIZE: usize = 64;

/// Flag bit: payload is compressed with raw deflate (`zlib-rs`, window_bits = -15).
const FLAG_DEFLATE: u32 = 1;
/// Minimum payload size worth attempting deflate compression on.
const COMPRESS_MIN_BYTES: usize = 512;

/// In-memory location of one entry inside `<name>.lpc`.
#[derive(Debug, Clone, Copy)]
struct EntryLoc {
    /// Byte offset of the payload (immediately after the 64-byte record header).
    payload_offset: u64,
    raw_len: u32,
    stored_len: u32,
    flags: u32,
    /// First 12 bytes of `blake3(stored_payload)`.
    hash: [u8; 12],
}

struct WriterState {
    data_file: File,
    idx_file: Option<File>,
    /// Current valid write cursor in `data_file`.
    data_end: u64,
}

/// Whether the stores of this process only read ([`set_read_only`]).
static READ_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From now on the stores and caches of this process write nothing: a store
/// is opened as it lies (no file made, no torn tail cut off, no index
/// rebuilt), [`PackStore::put`] stores nothing, and a [`crate::Cache`] hands
/// out what it converts without keeping it. For a look at a cache that must
/// leave it as it is (`larp prepare-shaders --check`); set before the first
/// store is opened.
pub fn set_read_only(on: bool) {
    READ_ONLY.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether [`set_read_only`] is on.
pub fn read_only() -> bool {
    READ_ONLY.load(std::sync::atomic::Ordering::Relaxed)
}

/// Concurrent append-only packfile cache store.
pub struct PackStore {
    data_path: PathBuf,
    reader: File,
    index: RwLock<HashMap<[u8; 32], EntryLoc>>,
    writer: Mutex<WriterState>,
}

/// Result of reading an entry from [`PackStore`].
#[derive(Debug)]
pub enum ReadResult {
    Found(Vec<u8>),
    Absent,
    Damaged,
}

impl PackStore {
    /// Opens or creates a packfile store at `data_path` (with sidecar index
    /// `<data_path>.idx`).
    pub fn open(data_path: impl Into<PathBuf>) -> io::Result<Self> {
        let data_path = data_path.into();
        if read_only() {
            return Self::open_as_it_lies(data_path);
        }
        if let Some(parent) = data_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let idx_path = index_path_for(&data_path);

        let mut data_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&data_path)?;
        let actual_data_len = data_file.metadata()?.len();

        let mut map = HashMap::new();
        let (mut scan_from, idx_valid) = load_sidecar_index(&idx_path, actual_data_len, &mut map);

        // Catch up from `scan_from` to `actual_data_len` (handles missing index or crash tail).
        let mut recovered = 0usize;
        let valid_end = if scan_from < actual_data_len {
            let (end, n) = scan_data_records(&mut data_file, scan_from, actual_data_len, &mut map)?;
            recovered = n;
            end
        } else {
            scan_from.min(actual_data_len)
        };

        // If a crash left a truncated tail record, truncate back to the last valid record boundary.
        if valid_end < actual_data_len {
            let _ = data_file.set_len(valid_end);
        }
        scan_from = valid_end;

        // Open or rebuild the sidecar index so future startups stay fast.
        let idx_file = if idx_valid && recovered == 0 {
            OpenOptions::new().write(true).append(true).open(&idx_path).ok()
        } else {
            rebuild_sidecar_index(&idx_path, &map).ok()
        };

        let reader = OpenOptions::new().read(true).open(&data_path)?;

        tracing::debug!(
            path = %data_path.display(),
            entries = map.len(),
            data_mb = format_args!("{:.1}", scan_from as f64 / 1e6),
            recovered,
            "pack store opened"
        );

        Ok(PackStore {
            data_path,
            reader,
            index: RwLock::new(map),
            writer: Mutex::new(WriterState {
                data_file,
                idx_file,
                data_end: scan_from,
            }),
        })
    }

    /// [`PackStore::open`] with [`set_read_only`] on: the store at `data_path`
    /// as it lies, through handles that only read. A file that is not there
    /// is an error (none is made); a tail the sidecar index does not cover is
    /// scanned and left as it is, and the index file is not touched.
    fn open_as_it_lies(data_path: PathBuf) -> io::Result<Self> {
        let mut data_file = OpenOptions::new().read(true).open(&data_path)?;
        let actual_data_len = data_file.metadata()?.len();
        let mut map = HashMap::new();
        let (scan_from, _) = load_sidecar_index(&index_path_for(&data_path), actual_data_len, &mut map);
        let mut recovered = 0usize;
        let valid_end = if scan_from < actual_data_len {
            let (end, n) = scan_data_records(&mut data_file, scan_from, actual_data_len, &mut map)?;
            recovered = n;
            end
        } else {
            scan_from.min(actual_data_len)
        };
        let reader = OpenOptions::new().read(true).open(&data_path)?;
        tracing::debug!(
            path = %data_path.display(),
            entries = map.len(),
            data_mb = format_args!("{:.1}", valid_end as f64 / 1e6),
            recovered,
            "pack store opened to read only"
        );
        Ok(PackStore {
            data_path,
            reader,
            index: RwLock::new(map),
            // Never written: `put` stores nothing while the stores only read.
            writer: Mutex::new(WriterState { data_file, idx_file: None, data_end: valid_end }),
        })
    }

    /// Path of the `.lpc` data file.
    pub fn path(&self) -> &Path {
        &self.data_path
    }

    /// Number of unique keys currently indexed.
    pub fn len(&self) -> usize {
        self.index.read().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether the store has no entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Fast O(1) in-memory existence check (zero filesystem syscalls).
    pub fn contains(&self, key: &[u8; 32]) -> bool {
        self.index
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(key)
    }

    /// Reads and verifies the payload for `key`.
    pub fn get(&self, key: &[u8; 32]) -> ReadResult {
        let loc = {
            let guard = self.index.read().unwrap_or_else(|e| e.into_inner());
            match guard.get(key) {
                Some(&loc) => loc,
                None => return ReadResult::Absent,
            }
        };

        let mut stored = vec![0u8; loc.stored_len as usize];
        if read_exact_at(&self.reader, &mut stored, loc.payload_offset).is_err() {
            return ReadResult::Damaged;
        }

        let digest = blake3::hash(&stored);
        if digest.as_bytes()[..12] != loc.hash {
            return ReadResult::Damaged;
        }

        if loc.flags & FLAG_DEFLATE != 0 {
            match decompress_raw_deflate(&stored, loc.raw_len as usize) {
                Some(raw) => ReadResult::Found(raw),
                None => ReadResult::Damaged,
            }
        } else {
            ReadResult::Found(stored)
        }
    }

    /// Appends `payload` under `key`. If `replace` is false and `key` already
    /// exists, returns `Ok(false)` without writing. Returns `Ok(true)` when written.
    pub fn put(&self, key: [u8; 32], payload: &[u8], replace: bool) -> io::Result<bool> {
        if read_only() || (!replace && self.contains(&key)) {
            return Ok(false);
        }
        let Ok(raw_len) = u32::try_from(payload.len()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "pack store payload exceeds 4 GiB",
            ));
        };

        // Compress outside the writer lock so readers/writers aren't stalled by CPU work.
        let (stored_cow, flags): (std::borrow::Cow<'_, [u8]>, u32) =
            if payload.len() >= COMPRESS_MIN_BYTES {
                if let Some(comp) = compress_raw_deflate_fast(payload) {
                    if comp.len() * 100 < payload.len() * 88 {
                        (std::borrow::Cow::Owned(comp), FLAG_DEFLATE)
                    } else {
                        (std::borrow::Cow::Borrowed(payload), 0)
                    }
                } else {
                    (std::borrow::Cow::Borrowed(payload), 0)
                }
            } else {
                (std::borrow::Cow::Borrowed(payload), 0)
            };

        let stored: &[u8] = &stored_cow;
        let stored_len = stored.len() as u32;
        let digest = blake3::hash(stored);
        let mut hash = [0u8; 12];
        hash.copy_from_slice(&digest.as_bytes()[..12]);

        let mut header = [0u8; REC_HEADER];
        header[0..8].copy_from_slice(REC_MAGIC);
        header[8..40].copy_from_slice(&key);
        header[40..44].copy_from_slice(&flags.to_le_bytes());
        header[44..48].copy_from_slice(&raw_len.to_le_bytes());
        header[48..52].copy_from_slice(&stored_len.to_le_bytes());
        header[52..64].copy_from_slice(&hash);

        let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        if !replace && self.contains(&key) {
            return Ok(false);
        }

        let record_offset = w.data_end;
        let payload_offset = record_offset + REC_HEADER as u64;
        w.data_file.seek(SeekFrom::Start(record_offset))?;
        w.data_file.write_all(&header)?;
        w.data_file.write_all(stored)?;
        w.data_end = payload_offset + stored_len as u64;

        let loc = EntryLoc {
            payload_offset,
            raw_len,
            stored_len,
            flags,
            hash,
        };

        if let Some(idx) = w.idx_file.as_mut() {
            let idx_rec = encode_idx_record(&key, &loc);
            let _ = idx.write_all(&idx_rec);
        }

        // Publish to readers only after the bytes are in the data file.
        self.index
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, loc);

        Ok(true)
    }

    /// Converts a 32-hex-digit (or arbitrary) ASCII key into a 32-byte key.
    /// If `name` is 64 hex chars, decodes directly; otherwise hashes with BLAKE3.
    pub fn key_from_str(name: &str) -> [u8; 32] {
        if name.len() == 64 {
            if let Some(decoded) = decode_hex_32(name) {
                return decoded;
            }
        }
        *blake3::hash(name.as_bytes()).as_bytes()
    }
}

fn index_path_for(data_path: &Path) -> PathBuf {
    let mut os = data_path.as_os_str().to_os_string();
    os.push(".idx");
    PathBuf::from(os)
}

fn encode_idx_record(key: &[u8; 32], loc: &EntryLoc) -> [u8; IDX_REC_SIZE] {
    let mut rec = [0u8; IDX_REC_SIZE];
    rec[0..32].copy_from_slice(key);
    rec[32..40].copy_from_slice(&loc.payload_offset.to_le_bytes());
    rec[40..44].copy_from_slice(&loc.raw_len.to_le_bytes());
    rec[44..48].copy_from_slice(&loc.stored_len.to_le_bytes());
    rec[48..52].copy_from_slice(&loc.flags.to_le_bytes());
    rec[52..64].copy_from_slice(&loc.hash);
    rec
}

fn decode_idx_record(rec: &[u8; IDX_REC_SIZE]) -> ([u8; 32], EntryLoc) {
    let mut key = [0u8; 32];
    key.copy_from_slice(&rec[0..32]);
    let payload_offset = u64::from_le_bytes(rec[32..40].try_into().unwrap());
    let raw_len = u32::from_le_bytes(rec[40..44].try_into().unwrap());
    let stored_len = u32::from_le_bytes(rec[44..48].try_into().unwrap());
    let flags = u32::from_le_bytes(rec[48..52].try_into().unwrap());
    let mut hash = [0u8; 12];
    hash.copy_from_slice(&rec[52..64]);
    (
        key,
        EntryLoc {
            payload_offset,
            raw_len,
            stored_len,
            flags,
            hash,
        },
    )
}

/// Loads `<name>.lpc.idx` if present and consistent with `actual_data_len`.
/// Returns `(highest_data_end_covered, idx_was_clean)`.
fn load_sidecar_index(
    idx_path: &Path,
    actual_data_len: u64,
    map: &mut HashMap<[u8; 32], EntryLoc>,
) -> (u64, bool) {
    let Ok(bytes) = std::fs::read(idx_path) else {
        return (0, false);
    };
    if bytes.len() < 8 || &bytes[0..8] != IDX_MAGIC {
        return (0, false);
    }
    let body = &bytes[8..];
    let complete_records = body.len() / IDX_REC_SIZE;
    let clean = body.len() % IDX_REC_SIZE == 0;
    let mut max_end = 0u64;
    map.reserve(complete_records);
    for chunk in body[..complete_records * IDX_REC_SIZE].chunks_exact(IDX_REC_SIZE) {
        let rec: &[u8; IDX_REC_SIZE] = chunk.try_into().unwrap();
        let (key, loc) = decode_idx_record(rec);
        let Some(end) = loc.payload_offset.checked_add(loc.stored_len as u64) else {
            map.clear();
            return (0, false);
        };
        if loc.payload_offset < REC_HEADER as u64 || end > actual_data_len {
            // Index points past the data file (stale or corrupted): rescan data file cleanly.
            map.clear();
            return (0, false);
        }
        if end > max_end {
            max_end = end;
        }
        map.insert(key, loc);
    }
    (max_end, clean)
}

fn rebuild_sidecar_index(
    idx_path: &Path,
    map: &HashMap<[u8; 32], EntryLoc>,
) -> io::Result<File> {
    let tmp = idx_path.with_extension("idx.tmp");
    {
        let mut f = File::create(&tmp)?;
        let mut buf = Vec::with_capacity(8 + map.len() * IDX_REC_SIZE);
        buf.extend_from_slice(IDX_MAGIC);
        for (key, loc) in map {
            buf.extend_from_slice(&encode_idx_record(key, loc));
        }
        f.write_all(&buf)?;
    }
    std::fs::rename(&tmp, idx_path)?;
    OpenOptions::new().write(true).append(true).open(idx_path)
}

/// Scans `.lpc` record headers starting at `start_offset` up to `file_len`.
/// Returns `(last_valid_end_offset, records_scanned)`.
fn scan_data_records(
    file: &mut File,
    start_offset: u64,
    file_len: u64,
    map: &mut HashMap<[u8; 32], EntryLoc>,
) -> io::Result<(u64, usize)> {
    let mut pos = start_offset;
    let mut count = 0usize;
    let mut hdr = [0u8; REC_HEADER];

    while pos + REC_HEADER as u64 <= file_len {
        file.seek(SeekFrom::Start(pos))?;
        if file.read_exact(&mut hdr).is_err() {
            break;
        }
        if &hdr[0..8] != REC_MAGIC {
            break;
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&hdr[8..40]);
        let flags = u32::from_le_bytes(hdr[40..44].try_into().unwrap());
        let raw_len = u32::from_le_bytes(hdr[44..48].try_into().unwrap());
        let stored_len = u32::from_le_bytes(hdr[48..52].try_into().unwrap());
        let mut hash = [0u8; 12];
        hash.copy_from_slice(&hdr[52..64]);

        let payload_offset = pos + REC_HEADER as u64;
        let Some(next_pos) = payload_offset.checked_add(stored_len as u64) else {
            break;
        };
        if next_pos > file_len {
            // Truncated tail record from a crash: stop here.
            break;
        }
        map.insert(
            key,
            EntryLoc {
                payload_offset,
                raw_len,
                stored_len,
                flags,
                hash,
            },
        );
        pos = next_pos;
        count += 1;
    }

    Ok((pos, count))
}

fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        #[cfg(windows)]
        let n = file.seek_read(buf, offset)?;
        #[cfg(unix)]
        let n = file.read_at(buf, offset)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF in pack store",
            ));
        }
        offset += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

fn compress_raw_deflate_fast(input: &[u8]) -> Option<Vec<u8>> {
    // Fast level 1 raw deflate (window_bits = 15, zlib_header = false).
    let mut def = zlib_rs::Deflate::new(1, false, 15);
    let mut out = vec![0u8; input.len() + 64];
    let mut in_pos = 0usize;
    let mut out_pos = 0usize;
    loop {
        let before_in = def.total_in();
        let before_out = def.total_out();
        let status = def
            .compress(
                &input[in_pos..],
                &mut out[out_pos..],
                zlib_rs::DeflateFlush::Finish,
            )
            .ok()?;
        in_pos += (def.total_in() - before_in) as usize;
        out_pos += (def.total_out() - before_out) as usize;
        match status {
            zlib_rs::Status::StreamEnd => {
                out.truncate(out_pos);
                return Some(out);
            }
            zlib_rs::Status::Ok | zlib_rs::Status::BufError => {
                if out_pos >= input.len() {
                    // Already larger than input, bail out early.
                    return None;
                }
                out.resize(out.len() * 2, 0);
            }
        }
    }
}

fn decompress_raw_deflate(input: &[u8], expected_len: usize) -> Option<Vec<u8>> {
    let mut inf = zlib_rs::Inflate::new(false, 15);
    let mut out = vec![0u8; expected_len];
    let mut in_pos = 0usize;
    let mut out_pos = 0usize;
    loop {
        let before_in = inf.total_in();
        let before_out = inf.total_out();
        let status = inf
            .decompress(
                &input[in_pos..],
                &mut out[out_pos..],
                zlib_rs::InflateFlush::Finish,
            )
            .ok()?;
        in_pos += (inf.total_in() - before_in) as usize;
        out_pos += (inf.total_out() - before_out) as usize;
        match status {
            zlib_rs::Status::StreamEnd => {
                if out_pos == expected_len {
                    return Some(out);
                }
                return None;
            }
            zlib_rs::Status::Ok if inf.total_in() > before_in || inf.total_out() > before_out => {}
            _ => return None,
        }
    }
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = (nibble(bytes[2 * i])? << 4) | nibble(bytes[2 * i + 1])?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_pack(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "larp-pack-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("store.lpc")
    }

    #[test]
    fn put_get_reopen_and_replace() {
        let path = temp_pack("basic");
        let k1 = PackStore::key_from_str("shader_a");
        let k2 = PackStore::key_from_str("shader_b");
        let compressible: Vec<u8> = (0..4096).map(|i| (i % 17) as u8).collect();
        let small = b"tiny".to_vec();

        {
            let store = PackStore::open(&path).unwrap();
            assert!(!store.contains(&k1));
            assert!(store.put(k1, &compressible, false).unwrap());
            assert!(!store.put(k1, b"ignored", false).unwrap());
            assert!(store.put(k2, &small, false).unwrap());
            assert!(store.contains(&k1));
            match store.get(&k1) {
                ReadResult::Found(v) => assert_eq!(v, compressible),
                other => panic!("unexpected: {other:?}"),
            }
            match store.get(&k2) {
                ReadResult::Found(v) => assert_eq!(v, small),
                other => panic!("unexpected: {other:?}"),
            }
            // Replace k2
            assert!(store.put(k2, b"replaced_payload", true).unwrap());
        }

        // Reopen using sidecar index
        {
            let store = PackStore::open(&path).unwrap();
            assert_eq!(store.len(), 2);
            match store.get(&k1) {
                ReadResult::Found(v) => assert_eq!(v, compressible),
                other => panic!("unexpected: {other:?}"),
            }
            match store.get(&k2) {
                ReadResult::Found(v) => assert_eq!(v, b"replaced_payload"),
                other => panic!("unexpected: {other:?}"),
            }
        }

        // Delete sidecar index + append garbage tail to simulate crash recovery
        let _ = std::fs::remove_file(index_path_for(&path));
        {
            let mut f = OpenOptions::new().append(true).open(&path).unwrap();
            f.write_all(b"LARPLPC1truncated_crash_bytes").unwrap();
        }
        {
            let store = PackStore::open(&path).unwrap();
            assert_eq!(store.len(), 2);
            match store.get(&k2) {
                ReadResult::Found(v) => assert_eq!(v, b"replaced_payload"),
                other => panic!("unexpected: {other:?}"),
            }
        }

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
