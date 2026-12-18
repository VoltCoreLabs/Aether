use std::{
    env, fs,
    io::{self, Read},
    num::NonZeroU128,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use browser_storage::{ProfileWriteGuard, SessionStore};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};

const CHILD_MODE: &str = "AETHER_TEST_SESSION_PRECOMMIT_CHILD";
const PREFIX: &str = "aether-session-crash-";
const READY: &str = "test-update-reached";
const OWNER: NonZeroU128 = NonZeroU128::new(0xaced).unwrap();
const BEFORE: &[u8] = b"old complete snapshot\0A";

fn replacement() -> Vec<u8> {
    vec![0xb7; 256 * 1024]
}

// Own the exact process handle. On a panic, kill if needed and reap before
// dropping its disposable directory; close stdin as a fallback to unblock it.
struct OwnedChild(Child);

impl OwnedChild {
    fn wait_until_updated(&mut self, marker: &Path) {
        let start = Instant::now();
        loop {
            assert!(
                self.0.try_wait().unwrap().is_none(),
                "child exited before its UPDATE"
            );
            match fs::metadata(marker) {
                Ok(meta) => {
                    assert!(meta.is_file() && meta.len() == 0);
                    return;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => panic!("could not check readiness: {error}"),
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "child did not stage its UPDATE"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn terminate_and_reap(&mut self) -> ExitStatus {
        assert!(self.0.try_wait().unwrap().is_none());
        self.0.kill().unwrap();
        self.0.wait().unwrap()
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            drop(self.0.stdin.take());
            let _ = self.0.wait();
        }
    }
}

#[test]
#[ignore = "run only as an owned child with a disposable crash fixture"]
fn session_precommit_child() {
    if env::var(CHILD_MODE).as_deref() != Ok("1") {
        return;
    }
    let dir = env::current_dir().unwrap();
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(PREFIX)
    );
    let executable = env::current_exe().unwrap();
    assert_eq!(
        dir.parent().unwrap().canonicalize().unwrap(),
        executable.parent().unwrap().canonicalize().unwrap()
    );
    let _guard = ProfileWriteGuard::try_acquire(&dir).unwrap();
    let a = SessionStore::read_existing(&dir, OWNER).unwrap().unwrap();
    assert_eq!((a.revision(), a.payload()), (1, BEFORE));

    // Test-only failpoint in the v1 store: no production hook or COMMIT call.
    let mut db = Connection::open_with_flags(
        dir.join("browser.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .unwrap();
    db.pragma_update(None, "cache_size", 8).unwrap();
    db.pragma_update(None, "cache_spill", true).unwrap();
    let wal = dir.join("browser.sqlite-wal");
    let original_len = fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    assert_eq!(
        tx.execute(
            "UPDATE session_snapshot SET revision = 2, payload_format = 1, payload = ?1
             WHERE singleton = 1 AND revision = 1 AND owner = ?2",
            params![replacement(), OWNER.get().to_be_bytes()],
        )
        .unwrap(),
        1
    );
    // The bounded cache forces some uncommitted pages out to the real WAL.
    assert!(fs::metadata(&wal).unwrap().len() > original_len.max(32));
    fs::File::create_new(dir.join(READY)).unwrap();
    let _ = io::stdin().read(&mut [0]).unwrap();
    drop(tx);
    panic!("child was not forcibly terminated at the precommit checkpoint");
}

#[test]
fn terminating_the_owned_writer_before_commit_preserves_the_complete_snapshot() {
    let executable = env::current_exe().unwrap();
    let dir = tempfile::Builder::new()
        .prefix(PREFIX)
        .tempdir_in(executable.parent().unwrap())
        .unwrap();
    let root = dir.path();
    let mut store = SessionStore::create_new(root, OWNER).unwrap();
    assert_eq!(store.commit_latest(0, BEFORE).unwrap(), 1);
    drop(store);
    let before = SessionStore::read_existing(root, OWNER).unwrap();
    let mut child = OwnedChild(
        Command::new(executable)
            .args(["--exact", "session_precommit_child", "--ignored"])
            .env(CHILD_MODE, "1")
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    child.wait_until_updated(&root.join(READY));
    assert_eq!(SessionStore::read_existing(root, OWNER).unwrap(), before);
    assert!(!child.terminate_and_reap().success());

    assert_eq!(SessionStore::read_existing(root, OWNER).unwrap(), before);
    let mut store = SessionStore::open_writer(root, OWNER).unwrap();
    let b = replacement();
    assert_eq!(store.commit_latest(1, &b).unwrap(), 2);
    drop(store);
    let after = SessionStore::read_existing(root, OWNER).unwrap().unwrap();
    assert_eq!((after.revision(), after.payload()), (2, b.as_slice()));
}
