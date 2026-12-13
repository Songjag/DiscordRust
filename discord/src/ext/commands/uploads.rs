//! Local attachment validation for Context's buffered upload transport.

use std::path::Path;

use serenity::builder::CreateAttachment;
use serenity::model::guild::PremiumTier;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::error::{Error, Result};

/// Discord's documented default per-file upload limit, in bytes (20 MiB).
pub const DEFAULT_ATTACHMENT_SIZE_LIMIT: u64 = 20 * 1024 * 1024;

/// Reject a file larger than the supplied per-file byte limit, before HTTP.
/// This does not validate the aggregate request size or multipart overhead.
pub fn validate_attachment_size(size: u64, limit: u64) -> Result<()> {
    if limit == 0 || size > limit {
        return Err(Error::other(format!(
            "attachment is {size} bytes; upload limit is {limit} bytes per file"
        )));
    }
    Ok(())
}

pub(crate) fn upload_limit(interaction: Option<u32>, tier: Option<PremiumTier>) -> u64 {
    if let Some(limit) = interaction.filter(|limit| *limit > 0) {
        return u64::from(limit);
    }
    match tier {
        Some(PremiumTier::Tier2) => 50 * 1024 * 1024,
        Some(PremiumTier::Tier3) => 100 * 1024 * 1024,
        _ => DEFAULT_ATTACHMENT_SIZE_LIMIT,
    }
}

async fn read_limited(reader: impl AsyncRead + Unpin, limit: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut data)
        .await?;
    validate_attachment_size(data.len() as u64, limit)?;
    Ok(data)
}

pub(crate) async fn read_attachment(path: &Path, limit: u64) -> Result<CreateAttachment> {
    let file = tokio::fs::File::open(path).await?;
    let metadata = file.metadata().await?;
    if !metadata.is_file() {
        return Err(Error::other("attachment must be a regular file"));
    }
    validate_attachment_size(metadata.len(), limit)?;
    // Use the same handle after metadata inspection; a growing file is bounded too.
    let data = read_limited(file, limit).await?;
    let name = path
        .file_name()
        .ok_or_else(|| Error::other("attachment requires a basename"))?;
    Ok(CreateAttachment::bytes(data, name.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_file_boundaries() {
        let limit = DEFAULT_ATTACHMENT_SIZE_LIMIT;
        for size in [0, limit - 1, limit] {
            assert!(validate_attachment_size(size, limit).is_ok());
        }
        for size in [limit + 1, u64::MAX] {
            let error = validate_attachment_size(size, limit)
                .unwrap_err()
                .to_string();
            assert!(error.contains(&size.to_string()));
            assert!(error.contains(&limit.to_string()));
        }
        assert!(validate_attachment_size(0, 0).is_err());
    }

    #[test]
    fn interaction_limit_takes_priority_over_cached_guild() {
        assert_eq!(upload_limit(None, None), DEFAULT_ATTACHMENT_SIZE_LIMIT);
        assert_eq!(
            upload_limit(Some(0), Some(PremiumTier::Tier1)),
            DEFAULT_ATTACHMENT_SIZE_LIMIT
        );
        assert_eq!(
            upload_limit(None, Some(PremiumTier::Tier2)),
            50 * 1024 * 1024
        );
        assert_eq!(
            upload_limit(None, Some(PremiumTier::Tier3)),
            100 * 1024 * 1024
        );
        assert_eq!(upload_limit(Some(123), Some(PremiumTier::Tier3)), 123);
    }

    #[tokio::test]
    async fn bounded_read_checks_actual_bytes_even_after_metadata() {
        assert_eq!(read_limited(&b"abc"[..], 3).await.unwrap(), b"abc");
        assert!(read_limited(&b"abcd extra bytes"[..], 3).await.is_err());
        assert!(read_limited(&b""[..], 3).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn local_file_preflight_without_network() {
        let path =
            std::env::temp_dir().join(format!("discordrust-upload-test-{}", std::process::id()));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let cleanup = Cleanup(path);
        file.set_len(4).unwrap();
        assert!(read_attachment(&cleanup.0, 3)
            .await
            .unwrap_err()
            .to_string()
            .contains("4 bytes"));
        file.set_len(3).unwrap();
        let attachment = read_attachment(&cleanup.0, 3).await.unwrap();
        assert_eq!(attachment.data, [0, 0, 0]);
    }
}
