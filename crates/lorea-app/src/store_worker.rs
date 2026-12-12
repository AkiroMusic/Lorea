//! Serial project storage worker (plan §4/§7.1): one OS thread owns the
//! write connection, so document saves never run on the GPUI main thread.
//! Autosave enqueues a snapshot and applies the result on a later tick;
//! lifecycle transitions (chapter/project switch, close, export, manual save)
//! wait for a real commit receipt instead of trusting the UI state.
//!
//! / 串行项目存储 worker（计划 §4/§7.1）：单个 OS 线程持有写连接，正文保存不再
//! 阻塞 GPUI 主线程。自动保存入队后在后续节拍应用结果；生命周期动作（切章、
//! 切项目、关闭、导出、手动保存）等待真实提交回执，而不是相信 UI 状态。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use lorea_store::{ExpectedRevision, PersistedDocument, Store, StoreError};

/// Why a worker save failed. Conflicts need explicit reconciliation; retryable
/// failures can be retried with the same expected revision once the cause is
/// removed. `/ worker 保存失败原因：冲突需显式处理，可重试失败在原因排除后
/// 可用同一期望版本重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveFailureKind {
    Conflict,
    Retryable,
}

/// A save failure carried across the worker boundary (rusqlite errors stay on
/// the worker thread). / 跨线程传递的保存失败（rusqlite 错误留在 worker 线程）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveFailure {
    pub kind: SaveFailureKind,
    pub message: String,
}

impl SaveFailure {
    fn from_store(error: StoreError) -> Self {
        match error {
            StoreError::RevisionConflict { .. } => Self {
                kind: SaveFailureKind::Conflict,
                message: error.to_string(),
            },
            _ => Self {
                kind: SaveFailureKind::Retryable,
                message: error.to_string(),
            },
        }
    }
}

/// Why the worker could not start. / worker 无法启动的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveWorkerError {
    Open(String),
    Spawn(String),
}

impl std::fmt::Display for SaveWorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open(reason) => write!(f, "store worker open failed: {reason}"),
            Self::Spawn(reason) => write!(f, "store worker spawn failed: {reason}"),
        }
    }
}

enum Command {
    Save {
        document: PersistedDocument,
        expected: ExpectedRevision,
        reply: Sender<Result<(), SaveFailure>>,
    },
    Barrier {
        reply: Sender<()>,
    },
    Shutdown,
}

/// Handle to the serial write thread. Dropping it drains queued saves and
/// joins the thread, so a released project never loses an acknowledged queue.
/// / 串行写线程句柄。析构会排干已入队保存并 join，释放项目不会丢已入队内容。
pub struct SaveWorker {
    tx: Sender<Command>,
    handle: Option<JoinHandle<()>>,
}

impl SaveWorker {
    /// Opens a second connection on `database` on a dedicated thread. The
    /// caller's own connection stays for short metadata/read operations.
    /// / 在专用线程上打开同一数据库的第二连接；调用方连接继续用于短元数据/
    /// 读取操作。
    pub fn start(database: impl Into<PathBuf>) -> Result<Self, SaveWorkerError> {
        let database = database.into();
        let (tx, rx) = mpsc::channel::<Command>();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let handle = thread::Builder::new()
            .name("lorea-store-writer".to_owned())
            .spawn(move || {
                let mut store = match Store::open(&database) {
                    Ok(store) => {
                        let _ = ready_tx.send(Ok(()));
                        store
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string()));
                        return;
                    }
                };
                while let Ok(command) = rx.recv() {
                    match command {
                        Command::Save {
                            document,
                            expected,
                            reply,
                        } => {
                            let result = store
                                .save(&document, expected)
                                .map_err(SaveFailure::from_store);
                            let _ = reply.send(result);
                        }
                        Command::Barrier { reply } => {
                            let _ = reply.send(());
                        }
                        Command::Shutdown => break,
                    }
                }
            })
            .map_err(|error| SaveWorkerError::Spawn(error.to_string()))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                tx,
                handle: Some(handle),
            }),
            Ok(Err(message)) => Err(SaveWorkerError::Open(message)),
            Err(_) => Err(SaveWorkerError::Open(
                "worker thread exited before reporting readiness".to_owned(),
            )),
        }
    }

    /// Enqueues one save. The returned receiver yields exactly one result once
    /// the transaction commits or fails. / 入队一次保存；返回的接收端在事务
    /// 提交或失败后产出一次结果。
    pub fn enqueue_save(
        &self,
        document: PersistedDocument,
        expected: ExpectedRevision,
    ) -> Result<Receiver<Result<(), SaveFailure>>, String> {
        let (reply, receiver) = mpsc::channel();
        self.tx
            .send(Command::Save {
                document,
                expected,
                reply,
            })
            .map_err(|_| "store worker is not running".to_owned())?;
        Ok(receiver)
    }

    /// Waits until every command queued before this call has been processed.
    /// / 等待此前入队的全部命令处理完毕。
    pub fn barrier(&self) -> Receiver<()> {
        let (reply, receiver) = mpsc::channel();
        let _ = self.tx.send(Command::Barrier { reply });
        receiver
    }
}

impl Drop for SaveWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
