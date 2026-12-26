//! Per-user startup registration for this copy of LitePulse.
use std::{env, io, mem::size_of_val, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};
use windows_sys::{
    Win32::{Foundation::*, System::Registry::*},
    core::{PCWSTR, w},
};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("LitePulse");

fn command(exe: &Path) -> Vec<u16> {
    "\"".encode_utf16()
        .chain(exe.as_os_str().encode_wide())
        .chain("\" --startup\0".encode_utf16())
        .collect()
}

pub(super) fn enabled() -> io::Result<bool> {
    let expected = command(&env::current_exe()?);
    let mut actual = vec![0u16; expected.len()];
    let mut bytes = size_of_val(actual.as_slice()) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ | RRF_NOEXPAND,
            null_mut(),
            actual.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match result {
        ERROR_SUCCESS => Ok(actual == expected),
        // A longer command cannot match this executable and its arguments.
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_MORE_DATA | ERROR_UNSUPPORTED_TYPE => {
            Ok(false)
        }
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

pub(super) fn set_enabled(enabled: bool) -> io::Result<()> {
    let result = if enabled {
        let value = command(&env::current_exe()?);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ,
                value.as_ptr().cast(),
                size_of_val(value.as_slice()) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) }
    };
    match result {
        ERROR_SUCCESS => Ok(()),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND if !enabled => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

#[test]
fn startup_command_quotes_the_executable_only() {
    let value = command(Path::new(r"C:\桌面工具\Lite Pulse\LitePulse.exe"));
    assert_eq!(
        String::from_utf16(&value).unwrap(),
        "\"C:\\桌面工具\\Lite Pulse\\LitePulse.exe\" --startup\0"
    );
}
