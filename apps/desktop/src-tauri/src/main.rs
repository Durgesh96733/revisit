// Prevents an extra console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // DLL planting (spec 9.4 #31): take the current directory out of the DLL
    // search order before anything else loads, so a DLL dropped next to a
    // document the app was opened from can't be picked up.
    #[cfg(windows)]
    // SAFETY: documented use; an empty string removes the current directory.
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW([0u16].as_ptr());
    }
    revisit_desktop_lib::run();
}
