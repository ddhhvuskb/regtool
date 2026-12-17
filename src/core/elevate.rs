//! Administrator detection and self-elevation (Windows only in effect).
//! Non-Windows builds report "not applicable" so the UI can hide the button.

/// True when the process runs elevated. On non-Windows returns true so
/// demo mode never nags about admin rights.
pub fn is_admin() -> bool {
    #[cfg(windows)]
    {
        unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Relaunch this executable elevated via ShellExecute "runas".
/// Returns Ok(true) when the elevated copy was started (caller should exit).
pub fn relaunch_as_admin() -> Result<bool, String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let wide = |s: &std::ffi::OsStr| -> Vec<u16> { s.encode_wide().chain([0]).collect() };
        let verb = wide(std::ffi::OsStr::new("runas"));
        let file = wide(exe.as_os_str());
        let result = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            )
        };
        // ShellExecute returns >32 on success.
        if result as usize > 32 {
            Ok(true)
        } else {
            Err(format!("ShellExecute failed ({})", result as usize))
        }
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}
