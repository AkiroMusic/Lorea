//! `--import-worker` subprocess: reads one JSON request from stdin, extracts an
//! offline material file and writes one JSON response. Running parsing in this
//! separate process keeps a hung PDF/EPUB from blocking the GPUI thread and
//! lets the parent terminate it. / `--import-worker` 子进程：stdin 读一条 JSON
//! 请求，离线提取素材并向 stdout 写一条响应；独立进程避免挂起的 PDF/EPUB 阻塞
//! 界面，父进程可终止。

use std::io::{Read as _, Write as _};
use std::time::{Duration, Instant};

use lorea_import::{ExtractedDocument, ImportFormat, ImportLimits};
use serde::{Deserialize, Serialize};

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
    // waits for exit, deadlocking until the 120 s kill. / 等待期间用独立线程
    // 排空 stdout/stderr：响应超过管道缓冲时子进程写阻塞、父进程等退出，双方
    // 互等直到 120 秒被终止。
    let stdout = child.stdout.take();
    let stdout_reader = std::thread::spawn(move || {
        let mut output = String::new();
        if let Some(mut stdout) = stdout {
            let _ = stdout.read_to_string(&mut output);
        }
        output
    });
    let stderr = child.stderr.take();
    let stderr_reader = std::thread::spawn(move || {
        let mut log = String::new();
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_string(&mut log);
        }
        log
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < Duration::from_secs(120) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err("导入超时（120 秒）/ import timed out".to_owned());
            }
            Err(error) => return Err(format!("worker wait failed: {error}")),
        }
    };
    let output = stdout_reader.join().unwrap_or_default();
    let log = stderr_reader.join().unwrap_or_default();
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
