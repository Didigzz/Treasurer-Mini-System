//! Updater state shared between the UI thread and one worker thread.
//!
//! `App` is an `Rc<RefCell<..>>`, so the worker never touches it. It publishes
//! plain data through `UpdateShared`; a `slint::Timer` on the UI thread reads it
//! and renders.

pub mod feed;
mod download;

#[cfg(target_os = "android")]
pub mod install;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use treasurer_core::update::ReleaseInfo;


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Network,
    RateLimited,
    BadFeed,
    MissingVersionCode,
    MissingApk,
    MissingChecksum,
    ChecksumMismatch,
    Download,
    Write,
    InstalledVersionUnknown,
    InstallBlocked,
    InstallSignatureMismatch,
    InstallFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate {
        latest: String,
        code: i64,
    },
    Ahead {
        latest_name: String,
        installed: i64,
        latest: i64,
    },
    Available {
        release: ReleaseInfo,
        cancelled: bool,
    },
    Downloading {
        release: ReleaseInfo,
        downloaded: u64,
        total: u64,
    },
    Ready {
        release: ReleaseInfo,
        path: PathBuf,
        incomplete: bool,
    },
    Installing {
        release: ReleaseInfo,
        path: PathBuf,
    },
    NeedsPermission {
        release: ReleaseInfo,
        path: PathBuf,
    },
    Failed {
        kind: FailureKind,
        /// Android's verbatim status name, or a specific download note.
        raw: Option<String>,
        /// The release Retry should download again, when it is still known.
        release: Option<ReleaseInfo>,
    },
}

pub struct UpdateShared {
    pub status: UpdateStatus,
    pub last_checked: Option<Instant>,
    pub cancel: Arc<AtomicBool>,
    pub running: bool,
}

pub type Shared = Arc<Mutex<UpdateShared>>;

pub fn new_shared() -> Shared {
    Arc::new(Mutex::new(UpdateShared {
        status: UpdateStatus::Idle,
        last_checked: None,
        cancel: Arc::new(AtomicBool::new(false)),
        running: false,
    }))
}

fn lock(shared: &Shared) -> MutexGuard<'_, UpdateShared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn set_status(shared: &Shared, status: UpdateStatus) {
    lock(shared).status = status;
}

pub(super) fn finish(shared: &Shared, status: UpdateStatus) {
    let mut state = lock(shared);
    state.status = status;
    state.running = false;
}

/// Shared by feed checks and installer reconciliation. Only a strictly newer
/// release may be downloaded or offered for installation.
pub fn installed_status(release: &ReleaseInfo, installed: i64) -> Option<UpdateStatus> {
    use std::cmp::Ordering;
    match installed.cmp(&release.version_code) {
        Ordering::Less => None,
        Ordering::Equal => Some(UpdateStatus::UpToDate {
            latest: release.version_name.clone(),
            code: installed,
        }),
        Ordering::Greater => Some(UpdateStatus::Ahead {
            latest_name: release.version_name.clone(),
            installed,
            latest: release.version_code,
        }),
    }
}

/// Resolve a return from the system installer even when the app process survived.
pub fn after_install(release: ReleaseInfo, path: PathBuf, installed: i64) -> UpdateStatus {
    if let Some(status) = installed_status(&release, installed) {
        let _ = std::fs::remove_file(path);
        return status;
    }
    UpdateStatus::Ready {
        release,
        path,
        incomplete: true,
    }
}

/// Starts a feed check. Returns false when a check or download is already
/// running, so the Check button can never start concurrent work.
pub fn spawn_check(shared: Shared, installed: i64) -> bool {
    {
        let mut state = lock(&shared);
        if state.running {
            return false;
        }
        state.running = true;
        state.cancel.store(false, Ordering::SeqCst);
        state.status = UpdateStatus::Checking;
        state.last_checked = None;
    }

    std::thread::spawn(move || {
        let outcome = feed::fetch_latest();
        match outcome {
            Err(kind) => finish(
                &shared,
                UpdateStatus::Failed {
                    kind,
                    raw: None,
                    release: None,
                },
            ),
            Ok(release) => {
                if let Some(status) = installed_status(&release, installed) {
                    finish(&shared, status);
                } else {
                    set_status(
                        &shared,
                        UpdateStatus::Available {
                            release: release.clone(),
                            cancelled: false,
                        },
                    );
                    download::run(&shared, release);
                }
            }
        }
        lock(&shared).last_checked = Some(Instant::now());
    });

    true
}

/// Starts (or retries) the APK download for a release the check already found.
pub fn spawn_download(shared: Shared, release: ReleaseInfo) -> bool {
    {
        let mut state = lock(&shared);
        if state.running {
            return false;
        }
        state.running = true;
        state.cancel.store(false, Ordering::SeqCst);
        state.status = UpdateStatus::Downloading {
            release: release.clone(),
            downloaded: 0,
            total: release.apk_size,
        };
    }

    std::thread::spawn(move || download::run(&shared, release));
    true
}

/// Asks the running download to stop. The worker deletes the partial file and
/// returns the state to `Available { cancelled: true }`.
pub fn request_cancel(shared: &Shared) {
    lock(shared).cancel.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_return_uses_installed_build_and_cleans_only_completed_downloads() {
        let release = ReleaseInfo {
            version_name: "1.4.3".into(),
            version_code: 8,
            tag_name: "v1.4.3+8".into(),
            apk_name: "update.apk".into(),
            apk_url: String::new(),
            apk_size: 1,
            sha256_url: String::new(),
            summary: String::new(),
            html_url: String::new(),
        };
        let dir = std::env::temp_dir().join(format!("treasurer-install-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("verified.apk");
        std::fs::write(&path, b"x").unwrap();
        assert!(matches!(
            after_install(release.clone(), path.clone(), 7),
            UpdateStatus::Ready { incomplete: true, .. }
        ));
        assert!(path.exists());
        assert!(matches!(
            after_install(release.clone(), path.clone(), 8),
            UpdateStatus::UpToDate { code: 8, .. }
        ));
        assert!(!path.exists());
        assert!(matches!(
            after_install(release, path, 9),
            UpdateStatus::Ahead { installed: 9, latest: 8, .. }
        ));
        std::fs::remove_dir(dir).unwrap();
    }
}
