use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Result, bail};
use sqlx::sqlite::SqliteConnectOptions;

use crate::db::EnvelopeDb;

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
// The first four bytes are SHA256("envelope")[0..4].
pub const MAGIC_NUMBER: &[u8; 12] = b"\x4c\x50\x3c\xa6ENVELOPE";
pub const VERSION_LEN: usize = 1;
pub const SALT_SIZE: usize = 16;
pub const NONCE_SIZE: usize = 24;
pub const HEADER_SIZE: usize = MAGIC_NUMBER.len() + VERSION_LEN + SALT_SIZE + NONCE_SIZE;

pub enum Access {
    ReadOnly,
    ReadWrite,
}

pub enum EnvelopeFile {
    Unlocked(EnvelopeDb),
    /// The file is positioned at the start of the ciphertext.
    Locked {
        header: [u8; HEADER_SIZE],
        file: File,
    },
}

impl EnvelopeFile {
    /// Inspect the header without reading the encrypted payload or creating a database.
    pub async fn open(path: &Path, access: Access) -> Result<Self> {
        let mut file = File::open(path)?;
        let mut header = Vec::with_capacity(HEADER_SIZE);
        file.by_ref()
            .take(HEADER_SIZE as u64)
            .read_to_end(&mut header)?;
        if header.starts_with(SQLITE_MAGIC) {
            let options = SqliteConnectOptions::new()
                .filename(path)
                .read_only(matches!(access, Access::ReadOnly));
            let pool = EnvelopeDb::connect_pool(options).await?;
            return Ok(Self::Unlocked(EnvelopeDb::with(pool)));
        }
        if header.starts_with(MAGIC_NUMBER) {
            let header = header
                .try_into()
                .map_err(|_| anyhow::anyhow!("corrupted .envelope file: header is truncated"))?;
            return Ok(Self::Locked { header, file });
        }
        bail!("unrecognized .envelope file format")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_only_access_rejects_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::DEFAULT_FILENAME);
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true);
        let pool = EnvelopeDb::connect_pool(options).await.unwrap();
        crate::MIGRATOR.run(&pool).await.unwrap();
        pool.close().await;

        let EnvelopeFile::Unlocked(reader) =
            EnvelopeFile::open(&path, Access::ReadOnly).await.unwrap()
        else {
            panic!("expected an unlocked database");
        };
        let EnvelopeFile::Unlocked(writer) =
            EnvelopeFile::open(&path, Access::ReadWrite).await.unwrap()
        else {
            panic!("expected an unlocked database");
        };
        writer.insert("dev", "KEY", "original").await.unwrap();
        assert!(reader.insert("dev", "KEY", "changed").await.is_err());
        assert_eq!(
            reader.list_kv_in_env("dev").await.unwrap()[0].value,
            "original"
        );
    }
}
