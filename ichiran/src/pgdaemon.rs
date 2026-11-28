use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
};

use tokio::process::Command;
use win32job::{Job, JobError};

use crate::{error::IchiranError, ConnParams, CREATE_NO_WINDOW};

/// A PostgreSQL server for this process, stopped when dropped.
pub struct PostgresDaemon {
    pg_bin_dir: PathBuf,
    data_path: PathBuf,
}
impl PostgresDaemon {
    /// Starts the server and waits until it accepts connections. Its log goes
    /// to `log/postgres.log` beside the data directory.
    pub async fn start(
        pg_bin_dir: impl Into<PathBuf>,
        data_path: impl Into<PathBuf>,
        conn_params: ConnParams,
    ) -> Result<Self, IchiranError> {
        let pg_bin_dir = pg_bin_dir.into();
        let data_path = data_path.into();
        kill_children_on_exit();

        let pg_ctl_path = Self::pg_bin_path(&pg_bin_dir, "pg_ctl");
        let pg_ctl = || {
            let mut pg_ctl = Command::new(&pg_ctl_path);
            pg_ctl.creation_flags(CREATE_NO_WINDOW);
            pg_ctl
        };
        let cannot_run = |err: std::io::Error| {
            IchiranError::Postgres(format!("{}: {err}", pg_ctl_path.display()))
        };

        // Starting over a running server waits out its lock before failing.
        let status = pg_ctl()
            .args(["status", "-D"])
            .arg(&data_path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map_err(cannot_run)?;
        match status.code() {
            Some(0) => {
                return Err(IchiranError::Postgres(format!(
                    "a server is already running on {}",
                    data_path.display()
                )))
            }
            // pg_ctl's code for an inaccessible data directory.
            Some(4) => {
                return Err(IchiranError::Postgres(format!(
                    "no database at {}",
                    data_path.display()
                )))
            }
            _ => {}
        }

        // The server's log and pg_ctl's messages, of the latest run only, next
        // to the data directory: recovery after a crash syncs every file in
        // it, and the server's log is held open by a shell that needs it to
        // itself, so neither can share a file or live inside it.
        let log_dir = data_path.parent().unwrap_or(&data_path).join("log");
        std::fs::create_dir_all(&log_dir)?;
        let log_path = log_dir.join("postgres.log");
        let pg_ctl_log_path = log_dir.join("pg_ctl.log");
        let _ = std::fs::remove_file(&log_path);
        let pg_ctl_log = std::fs::File::create(&pg_ctl_log_path)?;

        tracing::info!(?pg_bin_dir, ?data_path, "starting");
        let status = pg_ctl()
            .args(["start", "--wait", "-D"])
            .arg(&data_path)
            .arg("-l")
            .arg(&log_path)
            .args(["-o", &format!("-p {}", conn_params.port)])
            .stdout(pg_ctl_log.try_clone()?)
            .stderr(pg_ctl_log)
            .status()
            .await
            .map_err(cannot_run)?;
        if !status.success() {
            let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
            let (pg_ctl_log, log) = (read(&pg_ctl_log_path), read(&log_path));
            let why: Vec<&str> = pg_ctl_log
                .lines()
                .filter(|line| line.starts_with("pg_ctl:"))
                .chain(log.lines().filter(|line| line.contains("FATAL")))
                .collect();
            return Err(IchiranError::Postgres(why.join("\n")));
        }
        tracing::info!("started");

        Ok(PostgresDaemon {
            pg_bin_dir,
            data_path,
        })
    }
    fn pg_bin_path(pg_bin_dir: impl AsRef<Path>, name: impl Into<PathBuf>) -> PathBuf {
        let mut bin = name.into();
        bin.set_extension(std::env::consts::EXE_EXTENSION);
        pg_bin_dir.as_ref().join(bin)
    }
}
impl Drop for PostgresDaemon {
    fn drop(&mut self) {
        tracing::info!("stopping");
        use std::os::windows::process::CommandExt;
        let status = std::process::Command::new(Self::pg_bin_path(&self.pg_bin_dir, "pg_ctl"))
            .creation_flags(CREATE_NO_WINDOW)
            .args(["stop", "--wait", "-D"])
            .arg(&self.data_path)
            .status();
        match status {
            Ok(status) if status.success() => tracing::info!("stopped"),
            Ok(status) => tracing::warn!(?status, "stop failed"),
            Err(err) => tracing::warn!(%err, "stop failed"),
        }
    }
}

/// Puts this process in a job that kills every process in it when its last
/// handle closes, which is when this process exits. Children started from
/// then on, postgres among them, so never outlive a crash.
fn kill_children_on_exit() {
    static JOB: OnceLock<Option<Job>> = OnceLock::new();
    JOB.get_or_init(|| {
        let job = || -> Result<Job, JobError> {
            let job = Job::create()?;
            let mut info = job.query_extended_limit_info()?;
            info.limit_kill_on_job_close();
            job.set_extended_limit_info(&info)?;
            job.assign_current_process()?;
            Ok(job)
        };
        job()
            .inspect_err(|err| tracing::warn!(%err, "children may outlive a crash"))
            .ok()
    });
}
