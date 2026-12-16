use browser_storage::{ProfileWriteError, ProfileWriteGuard};
use std::{
    env, fs,
    io::{self, Read},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

const CHILD_MODE: &str = "AETHER_TEST_PROFILE_WRITER_CHILD";
const READY_FILE: &str = "test-writer-ready";
const LOCK_FILE: &str = ".aether-writer.lock";

fn fixture() -> tempfile::TempDir {
    let binary = env::current_exe().unwrap();
    tempfile::Builder::new()
        .prefix("aether-profile-writer-")
        .tempdir_in(binary.parent().unwrap())
        .unwrap()
}

fn wait_for<T>(mut ready: impl FnMut() -> Option<T>) -> Option<T> {
    let started = Instant::now();
    loop {
        if let Some(result) = ready() {
            return Some(result);
        }
        if started.elapsed() >= Duration::from_secs(8) {
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

struct TestWriter(Child);

impl TestWriter {
    fn spawn(dir: &Path, mode: &str) -> Self {
        Self(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", "writer_child", "--ignored", "--nocapture"])
                .env(CHILD_MODE, mode)
                .current_dir(dir)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap(),
        )
    }

    fn finish(mut self) -> ExitStatus {
        drop(self.0.stdin.take());
        wait_for(|| self.0.try_wait().unwrap()).expect("writer child did not exit")
    }
}

impl Drop for TestWriter {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
#[ignore = "invoked only as a child using a disposable fixture"]
fn writer_child() {
    let Ok(mode) = env::var(CHILD_MODE) else {
        return;
    };
    let dir = env::current_dir().unwrap();
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("aether-profile-writer-")
    );
    match mode.as_str() {
        "hold" => {
            let _guard = ProfileWriteGuard::try_acquire(&dir).unwrap();
            fs::write(dir.join(READY_FILE), []).unwrap();
            let _ = io::stdin().read(&mut [0]).unwrap();
            // Exercise OS cleanup even when Rust destructors do not run.
            std::process::exit(0);
        }
        "busy" => assert!(matches!(
            ProfileWriteGuard::try_acquire(&dir),
            Err(ProfileWriteError::Busy)
        )),
        "free" => {
            let _guard = ProfileWriteGuard::try_acquire(&dir).unwrap();
        }
        _ => panic!("unexpected test child mode"),
    }
}

#[test]
fn one_writer_per_profile_across_processes_until_the_owner_exits() {
    let first = fixture();
    let second = fixture();
    let mut holder = TestWriter::spawn(first.path(), "hold");
    wait_for(|| {
        assert!(holder.0.try_wait().unwrap().is_none());
        first.path().join(READY_FILE).is_file().then_some(())
    })
    .expect("writer child did not acquire the lock");

    assert!(TestWriter::spawn(first.path(), "busy").finish().success());
    assert!(TestWriter::spawn(second.path(), "free").finish().success());
    assert!(holder.finish().success());
    assert!(TestWriter::spawn(first.path(), "free").finish().success());
    assert_eq!(fs::metadata(first.path().join(LOCK_FILE)).unwrap().len(), 0);
}

#[test]
fn dropping_a_guard_releases_the_lock_without_removing_the_file() {
    let dir = fixture();
    let guard = ProfileWriteGuard::try_acquire(dir.path()).unwrap();
    assert!(dir.path().join(LOCK_FILE).is_file());
    drop(guard);
    assert_eq!(fs::metadata(dir.path().join(LOCK_FILE)).unwrap().len(), 0);
    assert!(TestWriter::spawn(dir.path(), "free").finish().success());
}

#[test]
fn invalid_roots_are_io_errors_not_busy() {
    let dir = fixture();
    for (path, expected) in [
        (dir.path().join("not-created"), io::ErrorKind::NotFound),
        ("relative-profile".into(), io::ErrorKind::InvalidInput),
    ] {
        match ProfileWriteGuard::try_acquire(&path) {
            Err(ProfileWriteError::Io(error)) => assert_eq!(error.kind(), expected),
            _ => panic!("invalid profile root did not return an I/O error"),
        }
    }
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}
