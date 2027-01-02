use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::{fs, io::AsyncWriteExt};

use super::Token;
use crate::auth::{random_secret, setting};

#[derive(Deserialize, Serialize)]
struct SavedSession<T> {
    api_key: String,
    token: T,
}

pub(super) fn path() -> Result<PathBuf> {
    if let Some(path) = setting("ZERODHA_SESSION_FILE")? {
        return Ok(path.into());
    }
    let root = setting("XDG_STATE_HOME")?
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .context("Set ZERODHA_SESSION_FILE when no home directory is available")?;
    Ok(root.join("trend-buddy/zerodha.json"))
}

pub(super) async fn load(path: &Path, key: &str) -> Result<Option<Token>> {
    let data = match fs::read(path).await {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let saved: SavedSession<Token> = serde_json::from_slice(&data)?;
    Ok((saved.api_key == key).then_some(saved.token))
}

pub(super) async fn save(path: &Path, key: &str, token: &Token) -> Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).await?;
    let temporary = parent.join(format!(".zerodha-{}.tmp", random_secret()?));
    let bytes = serde_json::to_vec(&SavedSession {
        api_key: key.to_owned(),
        token,
    })?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary).await?;
    let result = async {
        file.write_all(&bytes).await?;
        file.sync_all().await?;
        drop(file);
        fs::rename(&temporary, path).await
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_file(temporary).await;
    }
    Ok(result?)
}

pub(super) async fn clear(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path).await {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
