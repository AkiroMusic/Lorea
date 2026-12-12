//! Serial storage worker: ordered saves, commit receipts and failure
//! classification. / 串行存储 worker：保存顺序、提交回执与失败分类。

use std::path::PathBuf;

use lorea_app::store_worker::{SaveFailureKind, SaveWorker};
use lorea_store::{ExpectedRevision, PersistedDocument, Store};
use uuid::Uuid;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-store-worker-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn document(revision: u64, text: &str) -> PersistedDocument {
    PersistedDocument {
        id: "doc".to_owned(),
        revision,
        text: text.to_owned(),
        anchors: vec![],
    }
}

fn seeded_database(tag: &str) -> (PathBuf, PathBuf) {
    let dir = temp_dir(tag);
    let database = dir.join("data.sqlite3");
    {
        let mut store = Store::open(&database).unwrap();
        store.create_project("proj", "Worker Test").unwrap();
        store.create_chapter("ch", "Chapter", "doc").unwrap();
    }
    (dir, database)
}

/// Two queued saves commit in order; the barrier is a real receipt, so a
/// separate reader observes the newest revision only after it returns.
/// / 两次入队保存按序提交；屏障是真实回执，屏障返回后另一连接能读到最新版本。
#[test]
fn saves_commit_in_order_behind_a_barrier() {
    let (dir, database) = seeded_database("order");
    let worker = SaveWorker::start(&database).expect("worker starts");

    let first = worker
        .enqueue_save(document(1, "one"), ExpectedRevision::Exact(0))
        .expect("enqueue first");
    let second = worker
        .enqueue_save(document(2, "two"), ExpectedRevision::Exact(1))
        .expect("enqueue second");
    assert_eq!(first.recv().expect("first receipt"), Ok(()));
    assert_eq!(second.recv().expect("second receipt"), Ok(()));
    worker.barrier().recv().expect("barrier receipt");

    let mut reader = Store::open(&database).unwrap();
    let loaded = reader.load("doc").unwrap().expect("document row");
    assert_eq!(loaded.text, "two");
    assert_eq!(loaded.revision, 2);

    drop(worker);
    let _ = std::fs::remove_dir_all(dir);
}

/// A revision mismatch is classified as a conflict and does not stop the
/// worker from processing the next valid save.
/// / 版本不一致分类为冲突，且不会阻止 worker 继续处理下一次有效保存。
#[test]
fn conflict_is_classified_and_the_worker_continues() {
    let (dir, database) = seeded_database("conflict");
    let worker = SaveWorker::start(&database).expect("worker starts");

    let rejected = worker
        .enqueue_save(document(1, "stale"), ExpectedRevision::Exact(9))
        .expect("enqueue conflict");
    let failure = rejected
        .recv()
        .expect("conflict receipt")
        .expect_err("mismatched revision is rejected");
    assert_eq!(failure.kind, SaveFailureKind::Conflict);

    let accepted = worker
        .enqueue_save(document(1, "fresh"), ExpectedRevision::Exact(0))
        .expect("enqueue valid");
    assert_eq!(accepted.recv().expect("valid receipt"), Ok(()));
    worker.barrier().recv().expect("barrier");

    let mut reader = Store::open(&database).unwrap();
    assert_eq!(reader.load("doc").unwrap().unwrap().text, "fresh");

    drop(worker);
    let _ = std::fs::remove_dir_all(dir);
}

/// An unopenable database path surfaces at start, so the workbench can fall
/// back instead of mounting editors over a dead writer.
/// / 数据库路径无法打开时在启动处报错，工作台可回退而不是挂载到失效写线程。
#[test]
fn unopenable_database_reports_a_start_error() {
    let dir = temp_dir("bad-path");
    let result = SaveWorker::start(&dir);
    assert!(result.is_err(), "a directory is not a database file");
    let _ = std::fs::remove_dir_all(dir);
}
