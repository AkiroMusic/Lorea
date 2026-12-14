//! `--import-worker` subprocess: reads one JSON request from stdin, extracts an
//! offline material file and writes one JSON response. Running parsing in this
//! separate process keeps a hung PDF/EPUB from blocking the GPUI thread and
//! lets the parent terminate it. / `--import-worker` 子进程：stdin 读一条 JSON
//! 请求，离线提取素材并向 stdout 写一条响应；独立进程避免挂起的 PDF/EPUB 阻塞
//! 界面，父进程可终止。

use std::io::{Read as _, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lorea_import::{ExtractedDocument, ImportFormat, ImportLimits};
use serde::{Deserialize, Serialize};

/// Maximum subprocess stdout (the JSON response) kept in memory; a worker
/// emitting more is killed and the import fails with a size-limit error.
/// / 子进程 stdout（JSON 响应）的内存上限；超限即终止子进程并按超限上报失败。
const MAX_RESPONSE_BYTES: usize = 128 * 1024 * 1024;
/// Maximum subprocess stderr (the log) kept in memory. / 子进程 stderr（日志）
/// 的内存上限。
const MAX_LOG_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
struct WorkerRequest {
    path: String,
    format: ImportFormat,
    limits: ImportLimits,
}

#[derive(Debug, Serialize, Deserialize)]
struct WorkerResponse {
    document: Option<ExtractedDocument>,
    error: Option<String>,
}

/// Formats a caught panic payload as a readable reason. / 将捕获的 panic 载荷
/// 转为可读原因。
fn panic_reason(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        message.to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic / 未知 panic".to_owned()
    }
}

/// Worker entry point; call before GPUI initialization. / 在 GPUI 初始化前调用。
pub fn run_worker() {
    let mut input = String::new();
    let response = match std::io::stdin().read_to_string(&mut input) {
        Ok(_) => match serde_json::from_str::<WorkerRequest>(&input) {
            Ok(request) => {
                // Third-party parsers (PDF) panic instead of returning errors on
                // malformed input; catch and report as a normal failure.
                // / 第三方解析器（PDF）对损坏输入会 panic 而非返回错误；捕获后按
                // 普通失败上报。
                match std::panic::catch_unwind(move || {
                    lorea_import::extract_file(
                        std::path::Path::new(&request.path),
                        request.format,
                        &request.limits,
                    )
                }) {
                    Ok(Ok(document)) => WorkerResponse {
                        document: Some(document),
                        error: None,
                    },
                    Ok(Err(error)) => WorkerResponse {
                        document: None,
                        error: Some(error.to_string()),
                    },
                    Err(payload) => WorkerResponse {
                        document: None,
                        error: Some(format!(
                            "文件解析失败 / file parse failed: {}",
                            panic_reason(payload.as_ref())
                        )),
                    },
                }
            }
            Err(error) => WorkerResponse {
                document: None,
                error: Some(format!("worker request: {error}")),
            },
        },
        Err(error) => WorkerResponse {
            document: None,
            error: Some(error.to_string()),
        },
    };
    let _ = std::io::stdout().write_all(
        serde_json::to_string(&response)
            .unwrap_or_else(|_| "{\"document\":null,\"error\":\"serialize\"}".to_owned())
            .as_bytes(),
    );
}

/// Reads at most `cap` bytes from `reader`; returns the bytes plus whether
/// the stream yielded more than the cap. At most one chunk beyond the cap is
/// read to detect the overrun, so memory stays bounded near `cap`.
/// / 最多从 reader 读取 `cap` 字节；返回字节与“流是否超出上限”标志。超限检测
/// 只多读一个数据块，内存始终有界于 `cap` 附近。
fn read_capped<R: std::io::Read>(mut reader: R, cap: usize) -> std::io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 64 * 1024];
    loop {
        let read = reader.read(&mut chunk)?;
        if read == 0 {
            return Ok((bytes, false));
        }
        if bytes.len() + read > cap {
            // Only the bytes up to the cap are kept; a single extra byte past
            // it is enough to know the stream exceeded the limit.
            // / 只保留到上限为止的字节；超出上限哪怕一个字节也足以判定超限。
            let keep = cap - bytes.len();
            bytes.extend_from_slice(&chunk[..keep]);
            return Ok((bytes, true));
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
}

/// Once either byte cap was exceeded: kills the child, drains both reader
/// handles and returns the size-limit reason for the caller to report. The
/// captured stderr (already truncated to its cap by `read_capped`) is kept as
/// a short excerpt for diagnostics.
/// / 任一字节上限被超出时：终止子进程、回收两个读取线程并返回超限原因。
/// 已被 `read_capped` 截断到上限的 stderr 以短摘录形式保留用于诊断。
fn abort_overrun(
    child: &mut std::process::Child,
    stdout_reader: &mut Option<std::thread::JoinHandle<String>>,
    stderr_reader: &mut Option<std::thread::JoinHandle<String>>,
    stdout_exceeded: bool,
    stderr_exceeded: bool,
) -> Option<String> {
    if !(stdout_exceeded || stderr_exceeded) {
        return None;
    }
    let _ = child.kill();
    if let Some(handle) = stdout_reader.take() {
        let _ = handle.join();
    }
    let log = stderr_reader
        .take()
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    Some(if stdout_exceeded {
        "导入响应超出上限 / import response exceeded the size limit".to_owned()
    } else {
        let trimmed = log.trim();
        if trimmed.is_empty() {
            "导入日志超出上限 / import log exceeded the size limit".to_owned()
        } else {
            // Keep the excerpt short: this text lands in the status bar.
            // / 摘录保持简短：这段文本会进入状态栏。
            let excerpt: String = trimmed.chars().take(2000).collect();
            format!("导入日志超出上限 / import log exceeded the size limit: {excerpt}")
        }
    })
}

/// Extracts in a bounded child process; kills it after 120 seconds.
/// / 在受限子进程中提取；120 秒后终止。
pub fn extract_in_subprocess(
    path: &std::path::Path,
    format: ImportFormat,
) -> Result<ExtractedDocument, String> {
    let request = WorkerRequest {
        path: path.to_string_lossy().into_owned(),
        format,
        limits: ImportLimits::default(),
    };
    let mut child =
        std::process::Command::new(std::env::current_exe().map_err(|error| error.to_string())?)
            .arg("--import-worker")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|error| format!("worker spawn failed: {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(
                serde_json::to_string(&request)
                    .map_err(|error| error.to_string())?
                    .as_bytes(),
            )
            .map_err(|error| format!("worker request failed: {error}"))?;
    }
    // Drain stdout/stderr on reader threads while waiting: a response larger
    // than the pipe buffer would block the child on write while the parent
    // waits for exit, deadlocking until the 120 s kill. Each drain is capped
    // so a runaway worker cannot balloon parent memory; hitting the cap is
    // signalled to the main wait, which terminates the child immediately.
    // / 等待期间用独立线程排空 stdout/stderr：响应超过管道缓冲时子进程写阻塞、
    // 父进程等退出，双方互等直到 120 秒被终止。每次排空都有字节上限，失控的
    // worker 无法撑大父进程内存；达到上限时通知主等待立即终止子进程。
    let stdout = child.stdout.take();
    let stdout_exceeded = Arc::new(AtomicBool::new(false));
    let stdout_flag = stdout_exceeded.clone();
    let stdout_reader = std::thread::spawn(move || {
        let Some(stdout) = stdout else {
            return String::new();
        };
        match read_capped(stdout, MAX_RESPONSE_BYTES) {
            Ok((bytes, exceeded)) => {
                stdout_flag.store(exceeded, Ordering::SeqCst);
                String::from_utf8_lossy(&bytes).into_owned()
            }
            Err(_) => String::new(),
        }
    });
    let stderr = child.stderr.take();
    let stderr_exceeded = Arc::new(AtomicBool::new(false));
    let stderr_flag = stderr_exceeded.clone();
    let stderr_reader = std::thread::spawn(move || {
        let Some(stderr) = stderr else {
            return String::new();
        };
        match read_capped(stderr, MAX_LOG_BYTES) {
            Ok((bytes, exceeded)) => {
                stderr_flag.store(exceeded, Ordering::SeqCst);
                String::from_utf8_lossy(&bytes).into_owned()
            }
            Err(_) => String::new(),
        }
    });
    let mut stdout_reader = Some(stdout_reader);
    let mut stderr_reader = Some(stderr_reader);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < Duration::from_secs(120) => {
                if let Some(reason) = abort_overrun(
                    &mut child,
                    &mut stdout_reader,
                    &mut stderr_reader,
                    stdout_exceeded.load(Ordering::SeqCst),
                    stderr_exceeded.load(Ordering::SeqCst),
                ) {
                    return Err(reason);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                if let Some(handle) = stdout_reader.take() {
                    let _ = handle.join();
                }
                if let Some(handle) = stderr_reader.take() {
                    let _ = handle.join();
                }
                return Err("导入超时（120 秒）/ import timed out".to_owned());
            }
            Err(error) => return Err(format!("worker wait failed: {error}")),
        }
    };
    // The child can exit successfully while a reader is mid-overrun: re-check
    // both flags before parsing. / 子进程可能在读取线程超限的同时正常退出：
    // 解析前再检查两个标志。
    if let Some(reason) = abort_overrun(
        &mut child,
        &mut stdout_reader,
        &mut stderr_reader,
        stdout_exceeded.load(Ordering::SeqCst),
        stderr_exceeded.load(Ordering::SeqCst),
    ) {
        return Err(reason);
    }
    let output = stdout_reader
        .take()
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let log = stderr_reader
        .take()
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    // A crashed worker (uncaught panic/abort) leaves no JSON response; surface
    // the captured stderr as the real reason instead of a JSON parse error.
    // / 崩溃的 worker（未捕获 panic/中止）不会产出 JSON 响应；上报捕获的
    // stderr 作为真实原因，而非 JSON 解析错误。
    let response: WorkerResponse = if !status.success() {
        let reason = if log.trim().is_empty() {
            "no stderr output / 无 stderr 输出".to_owned()
        } else {
            log.trim().to_owned()
        };
        WorkerResponse {
            document: None,
            error: Some(format!("文件解析失败 / file parse failed: {reason}")),
        }
    } else {
        serde_json::from_str(&output).map_err(|error| format!("worker response: {error}"))?
    };
    match (response.document, response.error) {
        (Some(document), _) => Ok(document),
        (None, Some(error)) => Err(error),
        (None, None) => Err("worker returned no result".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::read_capped;

    /// A stream within the cap is drained fully and not marked exceeded.
    /// / 未超上限的流完整读出，且不标记超限。
    #[test]
    fn read_capped_keeps_stream_within_cap() {
        let data = vec![7_u8; 32];
        let (bytes, exceeded) = read_capped(std::io::Cursor::new(&data), 32).unwrap();
        assert_eq!(bytes, data, "exactly-cap stream is fully kept");
        assert!(!exceeded, "exact fit is not an overrun");

        let (bytes, exceeded) = read_capped(std::io::Cursor::new(&data), 100).unwrap();
        assert_eq!(bytes, data, "smaller stream is fully kept");
        assert!(!exceeded);

        let (bytes, exceeded) = read_capped(std::io::Cursor::new(&data), 8).unwrap();
        assert_eq!(bytes, vec![7_u8; 8], "capped to the limit");
        assert!(exceeded, "yielding more than the cap is an overrun");
    }

    /// A stream longer than the cap reports `exceeded` and keeps exactly the
    /// first `cap` bytes, even across chunk boundaries larger than one read.
    /// / 超过上限的流报告 exceeded 并恰好保留前 cap 字节；即使单个读取块跨越
    /// 上限亦然。
    #[test]
    fn read_capped_reports_overrun_and_truncates_to_cap() {
        let mut data = vec![0_u8; 64 * 1024];
        data.extend_from_slice(b"tail beyond the cap");
        let (bytes, exceeded) = read_capped(std::io::Cursor::new(&data), 64 * 1024).unwrap();
        assert!(exceeded, "one byte past the cap is detected");
        assert_eq!(bytes.len(), 64 * 1024, "kept bytes truncated to the cap");
        assert_eq!(&bytes, &data[..64 * 1024], "kept bytes are the head");

        // A stream a few bytes over a small cap behaves the same.
        // / 只超出几个字节的小上限场景行为一致。
        let (bytes, exceeded) = read_capped(std::io::Cursor::new(&data[..10]), 8).unwrap();
        assert!(exceeded);
        assert_eq!(bytes, vec![0_u8; 8]);
    }
}
