use crate::models::AddTorrentParams;
use std::ffi::OsString;
use std::path::PathBuf;

pub fn append(params: &mut AddTorrentParams, arg: OsString) {
    let text = arg.to_string_lossy();
    if text
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("magnet:"))
    {
        if !params.urls.lines().any(|existing| existing == text) {
            if !params.urls.is_empty() && !params.urls.ends_with('\n') {
                params.urls.push('\n');
            }
            params.urls.push_str(&text);
        }
    } else {
        let path = PathBuf::from(arg);
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"))
            && path.is_file()
            && !params.files.contains(&path)
        {
            params.files.push(path);
        }
    }
}

#[cfg(target_os = "macos")]
pub mod mac {
    use std::ffi::{CStr, OsStr, OsString, c_char};
    use std::os::unix::ffi::OsStrExt;
    use std::sync::{Mutex, OnceLock};
    static QUEUE: Mutex<Vec<OsString>> = Mutex::new(Vec::new());
    static WAKER: OnceLock<cpui::Waker> = OnceLock::new();

    unsafe extern "C" {
        fn qbt_install_open_events();
    }
    pub fn install() {
        // Called from main before entering the AppKit event loop.
        unsafe { qbt_install_open_events() }
    }

    #[unsafe(no_mangle)]
    extern "C" fn qbt_receive_open(value: *const c_char) {
        if value.is_null() {
            return;
        }
        // The native callback supplies a NUL-terminated string valid for this call.
        let bytes = unsafe { CStr::from_ptr(value) }.to_bytes();
        QUEUE
            .lock()
            .unwrap()
            .push(OsStr::from_bytes(bytes).to_owned());
        if let Some(waker) = WAKER.get() {
            waker.wake();
        }
    }

    pub fn take(ui: &cpui::Ui<'_>) -> Vec<OsString> {
        WAKER.get_or_init(|| ui.waker());
        std::mem::take(&mut *QUEUE.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_multiple_links_and_deduplicates_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("A B.TORRENT");
        std::fs::write(&file, []).unwrap();
        let mut params = AddTorrentParams::default();
        for input in ["magnet:?a", "magnet:?b", "magnet:?a"] {
            append(&mut params, input.into());
        }
        for _ in 0..2 {
            append(&mut params, file.clone().into());
        }
        assert_eq!(params.urls, "magnet:?a\nmagnet:?b");
        assert_eq!(params.files, [file]);
    }
}
