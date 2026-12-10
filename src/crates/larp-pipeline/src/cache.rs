use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::Converter;
use crate::pack::{PackStore, ReadResult};

/// Identifies one conversion result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CacheKey(blake3::Hash);

impl CacheKey {
    pub fn new(converter: &dyn Converter, input: &[u8]) -> Self {
        let mut h = blake3::Hasher::new();
        h.update(converter.id().as_bytes());
        h.update(&[0]);
        h.update(&converter.version().to_le_bytes());
        h.update(input);
        CacheKey(h.finalize())
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        self.0.as_bytes()
    }

    pub fn to_hex(&self) -> String {
        self.0.to_hex().to_string()
    }
}

/// Whether the packed `.lpc` store is enabled (`LARP_PACK_CACHE=0` disables it).
pub fn pack_cache_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_PACK_CACHE").is_none_or(|v| v != "0"))
}

/// Content-addressed store under the user's cache directory.
#[derive(Clone)]
pub struct Cache {
    root: PathBuf,
    pack: Option<Arc<PackStore>>,
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cache")
            .field("root", &self.root)
            .field("packed", &self.pack.is_some())
            .finish()
    }
}

impl Cache {
    /// Opens (creating) a cache at `root`. Refuses locations inside the repo.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        larp_core::ensure_outside_repo(&root)?;
        // (Nothing is made while the stores only read, `pack::set_read_only`.)
        if !crate::pack::read_only() {
            std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
        }
        let pack = if pack_cache_enabled() {
            match PackStore::open(root.join("shaders.lpc")) {
                Ok(store) => Some(Arc::new(store)),
                Err(e) => {
                    tracing::warn!(error = %e, "shader cache: cannot open pack store, falling back to loose files");
                    None
                }
            }
        } else {
            None
        };
        Ok(Cache { root, pack })
    }

    pub fn path_for(&self, key: &CacheKey) -> PathBuf {
        let hex = key.to_hex();
        self.root.join(&hex[..2]).join(&hex[2..])
    }

    /// Returns the cached output bytes for `input`, converting and storing it
    /// first if needed. Uses the packed `.lpc` store when enabled, with
    /// transparent fallback to legacy loose files on disk.
    pub fn get_or_convert_bytes(
        &self,
        converter: &dyn Converter,
        input: &[u8],
        force_replace: bool,
    ) -> Result<Vec<u8>> {
        let key = CacheKey::new(converter, input);
        if let Some(pack) = &self.pack {
            if !force_replace {
                let looking = larp_tracy::zone!("cache: pack lookup");
                let res = pack.get(key.as_bytes());
                drop(looking);
                if let ReadResult::Found(bytes) = res {
                    tracing::trace!(converter = converter.id(), key = %key.to_hex(), "cache: pack hit");
                    return Ok(bytes);
                }
                // Legacy loose-file fallback: serve existing entries without re-translating.
                let legacy = self.path_for(&key);
                if let Ok(bytes) = std::fs::read(&legacy) {
                    let _ = pack.put(*key.as_bytes(), &bytes, false);
                    return Ok(bytes);
                }
            }
            let output = converter
                .convert(input)
                .with_context(|| format!("converter {} v{}", converter.id(), converter.version()))?;
            let _zone = larp_tracy::zone!("cache: pack write");
            if let Err(e) = pack.put(*key.as_bytes(), &output, force_replace) {
                tracing::warn!(error = %e, "cache: pack write failed");
            }
            return Ok(output);
        }

        if crate::pack::read_only() {
            // As it lies: an entry there is read, another converted and not kept.
            if !force_replace && let Ok(bytes) = std::fs::read(self.path_for(&key)) {
                return Ok(bytes);
            }
            return converter
                .convert(input)
                .with_context(|| format!("converter {} v{}", converter.id(), converter.version()));
        }
        if force_replace {
            let _ = std::fs::remove_file(self.path_for(&key));
        }
        let path = self.get_or_convert(converter, input)?;
        std::fs::read(&path).with_context(|| format!("reading {}", path.display()))
    }

    /// Returns the cached output for `input`, converting it first if needed.
    pub fn get_or_convert(&self, converter: &dyn Converter, input: &[u8]) -> Result<PathBuf> {
        let looking = larp_tracy::zone!("cache: look up");
        let key = CacheKey::new(converter, input);
        let path = self.path_for(&key);
        let found = path.is_file();
        drop(looking);
        if found {
            tracing::trace!(converter = converter.id(), key = %key.to_hex(), "cache: hit");
            return Ok(path);
        }
        let output = converter
            .convert(input)
            .with_context(|| format!("converter {} v{}", converter.id(), converter.version()))?;
        let _zone = larp_tracy::zone!("cache: write");
        let dir = path.parent().expect("hashed path has a parent");
        std::fs::create_dir_all(dir)?;
        // Write-then-rename so readers never see partial output.
        let tmp = tempfile_in(dir);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        let written = file.write_all(&output);
        drop(file);
        let published = written.and_then(|()| std::fs::rename(&tmp, &path));
        if published.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        published?;
        Ok(path)
    }
}

fn tempfile_in(dir: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".tmp-{}-{n}", std::process::id()))
}
