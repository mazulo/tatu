//! Small filesystem helpers shared by providers.

use anyhow::Result;
use std::path::Path;

/// Atomic write: write to a sibling temp file, then rename over the target.
/// Readers (and crashing writers) never see a half-written file.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tatu.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
