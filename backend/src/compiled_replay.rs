use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, types::Json};

use crate::replay_runs::STRATEGY;

// Bump these when older executables can no longer exchange commands or write replay frames safely.
const PROTOCOL: u32 = 1;
const STORAGE_CONTRACT: u32 = 1;
const TARGET: &str = env!("REPLAY_TARGET");
pub const WORKER_CHECKSUM_ENV: &str = "TREND_BUDDY_REPLAY_WORKER_CHECKSUM";

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledBuild {
    pub strategy_version: String,
    pub worker_checksum: String,
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    toolchain: Option<String>,
    runtime: String,
    protocol: u32,
    storage_contract: u32,
    cargo_lock_checksum: String,
    implementation_checksum: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ArtifactIssue {
    Missing,
    Corrupt,
    Incompatible,
    Launch,
}

impl ArtifactIssue {
    pub fn message(self) -> &'static str {
        match self {
            Self::Missing => {
                "The saved replay worker is missing. Restore the original worker artifact from a deployment backup to resume."
            }
            Self::Corrupt => {
                "The saved replay worker failed checksum verification. Restore the original worker artifact to resume."
            }
            Self::Incompatible => {
                "The saved replay worker is incompatible. Resume on a deployment with a compatible build target and replay protocol."
            }
            Self::Launch => {
                "The saved replay worker could not start. Check that the deployment supports its target and allows private temporary executables."
            }
        }
    }
}

fn checksum(contents: &[u8]) -> String {
    format!("{:x}", Sha256::digest(contents))
}

fn running_path() -> std::io::Result<PathBuf> {
    if cfg!(target_os = "linux") {
        // Use the process's executable inode even if a deployment replaces the installed path.
        Ok(PathBuf::from(format!("/proc/{}/exe", std::process::id())))
    } else {
        std::env::current_exe()
    }
}

fn running_executable() -> anyhow::Result<Vec<u8>> {
    fs::read(running_path()?).context("Read the deploy-built replay worker")
}

pub async fn running_checksum() -> anyhow::Result<String> {
    tokio::task::spawn_blocking(|| Ok(checksum(&running_executable()?))).await?
}

pub async fn register(pool: &PgPool) -> anyhow::Result<CompiledBuild> {
    let (executable, worker_checksum) = tokio::task::spawn_blocking(|| {
        let executable = running_executable()?;
        let worker_checksum = checksum(&executable);
        anyhow::Ok((executable, worker_checksum))
    })
    .await??;
    let cargo_lock = include_str!("../Cargo.lock");
    let build = CompiledBuild {
        strategy_version: STRATEGY.to_owned(),
        worker_checksum,
        target: TARGET.to_owned(),
        toolchain: option_env!("REPLAY_TOOLCHAIN").map(str::to_owned),
        runtime: "nautilus-0.69.0".to_owned(),
        protocol: PROTOCOL,
        storage_contract: STORAGE_CONTRACT,
        cargo_lock_checksum: checksum(cargo_lock.as_bytes()),
        implementation_checksum: checksum(include_bytes!("replay_engine.rs")),
    };
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM replay_worker_artifacts WHERE checksum = $1)",
    )
    .bind(&build.worker_checksum)
    .fetch_one(pool)
    .await?;
    if !exists {
        sqlx::query(
            "INSERT INTO replay_worker_artifacts (checksum, executable, metadata, cargo_lock)
             VALUES ($1, $2, $3, $4) ON CONFLICT (checksum) DO NOTHING",
        )
        .bind(&build.worker_checksum)
        .bind(executable)
        .bind(Json(&build))
        .bind(cargo_lock)
        .execute(pool)
        .await?;
    }
    Ok(build)
}

impl CompiledBuild {
    fn compatible(&self, strategy: &str) -> bool {
        self.strategy_version == strategy
            && self.target == TARGET
            && self.protocol == PROTOCOL
            && self.storage_contract == STORAGE_CONTRACT
    }

    pub async fn issue(
        &self,
        connection: &mut PgConnection,
        strategy: &str,
    ) -> sqlx::Result<Option<ArtifactIssue>> {
        if !self.compatible(strategy) {
            return Ok(Some(ArtifactIssue::Incompatible));
        }
        let stored: Option<(bool, bool)> = sqlx::query_as(
            "SELECT metadata = $2,
                    encode(sha256(executable), 'hex') = checksum
                    AND encode(sha256(convert_to(cargo_lock, 'UTF8')), 'hex') = $3
             FROM replay_worker_artifacts WHERE checksum = $1",
        )
        .bind(&self.worker_checksum)
        .bind(Json(self))
        .bind(&self.cargo_lock_checksum)
        .fetch_optional(connection)
        .await?;
        Ok(match stored {
            None => Some(ArtifactIssue::Missing),
            Some((false, _)) => Some(ArtifactIssue::Incompatible),
            Some((true, false)) => Some(ArtifactIssue::Corrupt),
            Some((true, true)) => None,
        })
    }

    pub async fn installed_path(&self) -> anyhow::Result<Option<PathBuf>> {
        // On Linux the in-use inode cannot be overwritten. On other Unix hosts,
        // fall back to the retained bytes if the installed path changed.
        if cfg!(target_os = "linux")
            || running_checksum()
                .await
                .is_ok_and(|checksum| checksum == self.worker_checksum)
        {
            Ok(Some(running_path()?))
        } else {
            Ok(None)
        }
    }

    pub async fn executable(
        &self,
        pool: &PgPool,
        strategy: &str,
    ) -> anyhow::Result<Result<WorkerExecutable, ArtifactIssue>> {
        if !self.compatible(strategy) {
            return Ok(Err(ArtifactIssue::Incompatible));
        }
        let artifact: Option<(bool, bool, Option<Vec<u8>>)> = sqlx::query_as(
            "SELECT metadata = $2,
                    encode(sha256(convert_to(cargo_lock, 'UTF8')), 'hex') = $3,
                    CASE WHEN metadata = $2 AND encode(sha256(executable), 'hex') = checksum
                         THEN executable END
             FROM replay_worker_artifacts WHERE checksum = $1",
        )
        .bind(&self.worker_checksum)
        .bind(Json(self))
        .bind(&self.cargo_lock_checksum)
        .fetch_optional(pool)
        .await?;
        let bytes = match artifact {
            None => return Ok(Err(ArtifactIssue::Missing)),
            Some((false, _, _)) => return Ok(Err(ArtifactIssue::Incompatible)),
            Some((true, true, Some(bytes))) => bytes,
            Some(_) => return Ok(Err(ArtifactIssue::Corrupt)),
        };

        match tokio::task::spawn_blocking(move || WorkerExecutable::write(&bytes)).await? {
            Ok(executable) => Ok(Ok(executable)),
            Err(error) => {
                eprintln!("Could not prepare the retained replay worker: {error:#}");
                Ok(Err(ArtifactIssue::Launch))
            }
        }
    }
}

pub struct WorkerExecutable {
    directory: PathBuf,
    path: PathBuf,
}

impl WorkerExecutable {
    fn write(bytes: &[u8]) -> anyhow::Result<Self> {
        let mut random = [0_u8; 16];
        getrandom::fill(&mut random).map_err(|error| anyhow::anyhow!("{error}"))?;
        let directory = std::env::temp_dir().join(format!(
            "trend-buddy-replay-{:032x}",
            u128::from_be_bytes(random)
        ));
        DirBuilder::new().mode(0o700).create(&directory)?;
        let worker = Self {
            path: directory.join("worker"),
            directory,
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&worker.path)?;
        file.write_all(bytes)?;
        file.set_permissions(Permissions::from_mode(0o500))?;
        Ok(worker)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkerExecutable {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.directory);
    }
}
