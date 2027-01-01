use crate::model::ProgressMetrics;
use regex::Regex;
use std::ffi::OsStr;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio_util::sync::CancellationToken;

static ACTIVE_CHILDREN: AtomicUsize = AtomicUsize::new(0);

pub fn get_active_child_count() -> usize {
    ACTIVE_CHILDREN.load(Ordering::SeqCst)
}

fn progress_pct_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[download\]\s+(\d+(?:\.\d+)?)%").unwrap())
}

fn progress_speed_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bat\s+([^\s]+)").unwrap())
}

fn progress_eta_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bETA\s+([0-9:]+|Unknown)\b").unwrap())
}

pub fn parse_yt_dlp_progress_line(line: &str) -> Option<ProgressMetrics> {
    let trimmed = line.trim();
    if !trimmed.starts_with("[download]") {
        return None;
    }
    let caps = progress_pct_regex().captures(trimmed)?;
    let pct: f64 = caps.get(1)?.as_str().parse().ok()?;
    if !pct.is_finite() {
        return None;
    }
    let speed = progress_speed_regex()
        .captures(trimmed)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());
    let eta = progress_eta_regex()
        .captures(trimmed)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());

    Some(ProgressMetrics {
        percent: pct.clamp(0.0, 100.0),
        speed,
        eta,
    })
}

pub type LineCallback = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default, Clone)]
pub struct RunOptions {
    pub timeout: Option<Duration>,
    pub cancel_token: Option<CancellationToken>,
    pub on_stdout_line: Option<LineCallback>,
    pub on_stderr_line: Option<LineCallback>,
}

#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

#[derive(Debug, Clone)]
pub struct CommandError {
    pub message: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub aborted: bool,
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for CommandError {}

pub async fn kill_process_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        if let Some(pid) = child.id() {
            let mut killer = Command::new("taskkill");
            killer
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x08000000);
            if let Ok(mut k) = killer.spawn() {
                let _ = tokio::time::timeout(Duration::from_secs(2), k.wait()).await;
            }
        }
        let _ = child.kill().await;
    }

    #[cfg(not(windows))]
    {
        let _ = child.kill().await;
    }
}

struct ActiveChildGuard;
impl ActiveChildGuard {
    fn enter() -> Self {
        ACTIVE_CHILDREN.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for ActiveChildGuard {
    fn drop(&mut self) {
        ACTIVE_CHILDREN.fetch_sub(1, Ordering::SeqCst);
    }
}

pub async fn run_tracked_command<S: AsRef<OsStr>>(
    program: S,
    args: &[String],
    options: RunOptions,
) -> Result<CommandOutput, CommandError> {
    if let Some(ref token) = options.cancel_token {
        if token.is_cancelled() {
            return Err(CommandError {
                message: "Operation canceled".to_string(),
                stdout: String::new(),
                stderr: String::new(),
                exit_code: None,
                timed_out: false,
                aborted: true,
            });
        }
    }

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let mut child = cmd.spawn().map_err(|e| CommandError {
        message: format!("Failed to spawn process: {e}"),
        stdout: String::new(),
        stderr: String::new(),
        exit_code: None,
        timed_out: false,
        aborted: false,
    })?;

    let _guard = ActiveChildGuard::enter();

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let on_out = options.on_stdout_line.clone();
    let stdout_task = tokio::spawn(async move {
        let mut collected = String::new();
        if let Some(pipe) = stdout_pipe {
            let mut reader = BufReader::new(pipe);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) => break,
                    Ok(_) => {
                        let chunk = String::from_utf8_lossy(&buf);
                        collected.push_str(&chunk);
                        if let Some(ref cb) = on_out {
                            for part in chunk.split(['\r', '\n']) {
                                if !part.is_empty() {
                                    cb(part);
                                }
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        collected
    });

    let on_err = options.on_stderr_line.clone();
    let stderr_task = tokio::spawn(async move {
        let mut collected = String::new();
        if let Some(pipe) = stderr_pipe {
            let mut reader = BufReader::new(pipe);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) => break,
                    Ok(_) => {
                        let chunk = String::from_utf8_lossy(&buf);
                        collected.push_str(&chunk);
                        if let Some(ref cb) = on_err {
                            for part in chunk.split(['\r', '\n']) {
                                if !part.is_empty() {
                                    cb(part);
                                }
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        collected
    });

    let mut timed_out = false;
    let mut aborted = false;

    let cancel_token = options.cancel_token.clone().unwrap_or_default();
    let status_res = if let Some(dur) = options.timeout {
        tokio::select! {
            res = child.wait() => Some(res),
            _ = tokio::time::sleep(dur) => {
                timed_out = true;
                kill_process_tree(&mut child).await;
                let _ = child.wait().await;
                None
            }
            _ = cancel_token.cancelled() => {
                aborted = true;
                kill_process_tree(&mut child).await;
                let _ = child.wait().await;
                None
            }
        }
    } else {
        tokio::select! {
            res = child.wait() => Some(res),
            _ = cancel_token.cancelled() => {
                aborted = true;
                kill_process_tree(&mut child).await;
                let _ = child.wait().await;
                None
            }
        }
    };

    let stdout = if timed_out || aborted {
        match tokio::time::timeout(Duration::from_millis(250), stdout_task).await {
            Ok(Ok(s)) => s,
            _ => String::new(),
        }
    } else {
        stdout_task.await.unwrap_or_default()
    };

    let stderr = if timed_out || aborted {
        match tokio::time::timeout(Duration::from_millis(250), stderr_task).await {
            Ok(Ok(s)) => s,
            _ => String::new(),
        }
    } else {
        stderr_task.await.unwrap_or_default()
    };

    if timed_out {
        let secs = options
            .timeout
            .map(|d| d.as_secs_f64().round() as u64)
            .unwrap_or(0);
        return Err(CommandError {
            message: format!("Command timed out after {secs}s"),
            stdout,
            stderr,
            exit_code: None,
            timed_out: true,
            aborted: false,
        });
    }

    if aborted {
        return Err(CommandError {
            message: "Operation canceled".to_string(),
            stdout,
            stderr,
            exit_code: None,
            timed_out: false,
            aborted: true,
        });
    }

    match status_res {
        Some(Ok(status)) => {
            if status.success() {
                Ok(CommandOutput {
                    stdout,
                    stderr,
                    exit_code: status.code().unwrap_or(0),
                })
            } else {
                let code = status.code();
                let msg = if !stderr.trim().is_empty() {
                    stderr.trim().to_string()
                } else if !stdout.trim().is_empty() {
                    stdout.trim().to_string()
                } else {
                    format!(
                        "Process exited with code {}",
                        code.map(|c| c.to_string())
                            .unwrap_or_else(|| "unknown".to_string())
                    )
                };
                Err(CommandError {
                    message: msg,
                    stdout,
                    stderr,
                    exit_code: code,
                    timed_out: false,
                    aborted: false,
                })
            }
        }
        Some(Err(e)) => Err(CommandError {
            message: format!("Failed to wait for process: {e}"),
            stdout,
            stderr,
            exit_code: None,
            timed_out: false,
            aborted: false,
        }),
        None => Err(CommandError {
            message: "Process terminated unexpectedly".to_string(),
            stdout,
            stderr,
            exit_code: None,
            timed_out,
            aborted,
        }),
    }
}
