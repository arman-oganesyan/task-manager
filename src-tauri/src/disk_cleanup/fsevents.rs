//! Folders changed since a saved point, from macOS's persistent FSEvents
//! journal: it survives app restarts and reboots, so a saved scan only needs
//! the reported folders re-read.
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct Changes {
    /// Changed folders; `true` means anything below may have changed too.
    pub dirs: Vec<(PathBuf, bool)>,
    /// The journal cannot answer (reset, wrapped ids, timeout): scan anew.
    pub full: bool,
}

#[cfg(target_os = "macos")]
mod ffi {
    use std::ffi::{c_char, c_void};

    pub type Callback = extern "C" fn(
        stream: *const c_void,
        info: *mut c_void,
        count: usize,
        paths: *mut c_void,
        flags: *const u32,
        ids: *const u64,
    );

    #[repr(C)]
    pub struct Context {
        pub version: isize,
        pub info: *mut c_void,
        pub retain: *const c_void,
        pub release: *const c_void,
        pub copy_description: *const c_void,
    }

    #[repr(C)]
    pub struct UuidBytes {
        pub bytes: [u8; 16],
    }

    pub const MUST_SCAN_SUBDIRS: u32 = 0x01;
    pub const IDS_WRAPPED: u32 = 0x08;
    pub const HISTORY_DONE: u32 = 0x10;
    pub const ROOT_CHANGED: u32 = 0x20;
    pub const MOUNT: u32 = 0x40;
    pub const UNMOUNT: u32 = 0x80;

    #[link(name = "CoreServices", kind = "framework")]
    extern "C" {
        pub fn FSEventStreamCreate(
            allocator: *const c_void,
            callback: Callback,
            context: *mut Context,
            paths: *const c_void,
            since: u64,
            latency: f64,
            flags: u32,
        ) -> *mut c_void;
        pub fn FSEventStreamSetDispatchQueue(stream: *mut c_void, queue: *mut c_void);
        pub fn FSEventStreamStart(stream: *mut c_void) -> u8;
        pub fn FSEventStreamStop(stream: *mut c_void);
        pub fn FSEventStreamInvalidate(stream: *mut c_void);
        pub fn FSEventStreamRelease(stream: *mut c_void);
        pub fn FSEventsGetCurrentEventId() -> u64;
        pub fn FSEventsCopyUUIDForDevice(dev: i32) -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub fn CFUUIDGetUUIDBytes(uuid: *const c_void) -> UuidBytes;
        pub fn CFRelease(object: *const c_void);
    }
    extern "C" {
        pub fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
        pub fn dispatch_release(object: *mut c_void);
    }
}

/// The journal position to store with a scan taken from now on.
pub fn current_id() -> u64 {
    #[cfg(target_os = "macos")]
    unsafe {
        ffi::FSEventsGetCurrentEventId()
    }
    #[cfg(not(target_os = "macos"))]
    0
}

/// Identity of the volume's journal: a different one means ids from the old
/// journal mean nothing.
pub fn journal(path: &Path) -> Option<[u8; 16]> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = std::fs::metadata(path).ok()?.dev() as i32;
        unsafe {
            let uuid = ffi::FSEventsCopyUUIDForDevice(dev);
            if uuid.is_null() {
                return None;
            }
            let bytes = ffi::CFUUIDGetUUIDBytes(uuid).bytes;
            ffi::CFRelease(uuid);
            Some(bytes)
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        None
    }
}

#[cfg(target_os = "macos")]
enum Message {
    Dir(PathBuf, bool),
    Full,
    Done,
}

#[cfg(target_os = "macos")]
extern "C" fn on_events(
    _stream: *const std::ffi::c_void,
    info: *mut std::ffi::c_void,
    count: usize,
    paths: *mut std::ffi::c_void,
    flags: *const u32,
    _ids: *const u64,
) {
    use std::ffi::{c_char, CStr};
    let sender = unsafe { &*(info as *const std::sync::mpsc::Sender<Message>) };
    let paths = paths as *const *const c_char;
    for i in 0..count {
        let (path, flag) = unsafe { (CStr::from_ptr(*paths.add(i)), *flags.add(i)) };
        let message = if flag & ffi::HISTORY_DONE != 0 {
            Message::Done
        } else if flag & (ffi::IDS_WRAPPED | ffi::ROOT_CHANGED) != 0 {
            Message::Full
        } else if flag & (ffi::MOUNT | ffi::UNMOUNT) != 0 {
            continue;
        } else {
            let path = path.to_string_lossy();
            let path = path.trim_end_matches('/');
            Message::Dir(
                PathBuf::from(if path.is_empty() { "/" } else { path }),
                flag & ffi::MUST_SCAN_SUBDIRS != 0,
            )
        };
        let _ = sender.send(message);
    }
}

/// Folders under `root` changed after journal id `since`.
#[cfg(target_os = "macos")]
pub fn changes_since(root: &Path, since: u64, timeout: std::time::Duration) -> Changes {
    use core_foundation::{array::CFArray, base::TCFType, string::CFString};
    use std::{ffi::c_void, sync::mpsc, time::Instant};

    let (sender, receiver) = mpsc::channel::<Message>();
    let sender = Box::into_raw(Box::new(sender));
    let paths = CFArray::from_CFTypes(&[CFString::new(&root.to_string_lossy())]);
    let mut context = ffi::Context {
        version: 0,
        info: sender.cast(),
        retain: std::ptr::null(),
        release: std::ptr::null(),
        copy_description: std::ptr::null(),
    };
    let mut changes = Changes::default();
    unsafe {
        let stream = ffi::FSEventStreamCreate(
            std::ptr::null(),
            on_events,
            &mut context,
            paths.as_concrete_TypeRef() as *const c_void,
            since,
            0.0,
            0,
        );
        if stream.is_null() {
            drop(Box::from_raw(sender));
            changes.full = true;
            return changes;
        }
        let queue = ffi::dispatch_queue_create(c"task-manager.fsevents".as_ptr(), std::ptr::null());
        ffi::FSEventStreamSetDispatchQueue(stream, queue);
        if ffi::FSEventStreamStart(stream) == 0 {
            changes.full = true;
        } else {
            let deadline = Instant::now() + timeout;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match receiver.recv_timeout(left) {
                    Ok(Message::Dir(path, recursive)) => changes.dirs.push((path, recursive)),
                    Ok(Message::Full) => changes.full = true,
                    Ok(Message::Done) => break,
                    Err(_) => {
                        changes.full = true;
                        break;
                    }
                }
            }
            ffi::FSEventStreamStop(stream);
        }
        // After invalidation the callback can no longer run, so the sender
        // it borrows may be freed.
        ffi::FSEventStreamInvalidate(stream);
        ffi::FSEventStreamRelease(stream);
        ffi::dispatch_release(queue);
        drop(Box::from_raw(sender));
    }
    changes
}

#[cfg(not(target_os = "macos"))]
pub fn changes_since(_root: &Path, _since: u64, _timeout: std::time::Duration) -> Changes {
    Changes {
        dirs: Vec::new(),
        full: true,
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn reports_a_folder_changed_after_the_saved_id() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let dir = home.join(format!(".tm-fsevents-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let since = current_id();
        std::thread::sleep(std::time::Duration::from_millis(100));
        std::fs::write(dir.join("file"), b"x").unwrap();
        // The journal is flushed lazily; give it a moment.
        std::thread::sleep(std::time::Duration::from_secs(2));
        let changes = changes_since(&home, since, std::time::Duration::from_secs(20));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!changes.full);
        assert!(
            changes.dirs.iter().any(|(p, _)| p == &dir),
            "{:?}",
            changes.dirs
        );
        assert!(journal(&home).is_some());
    }
}
