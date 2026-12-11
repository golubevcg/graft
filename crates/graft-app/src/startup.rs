//! Starting up. A released Graft on Windows is a windowed program: no console window opens with
//! it, so what it prints goes to the terminal it was started from, if there is one, and what
//! the user has to know when there isn't goes into a message box. Crashes are written down in
//! `crash.log` in Graft's app data, for bug reports.

use std::io::Write;

/// Lets a windowed program print into the terminal it was started from. Returns whether what
/// it prints can be seen (a terminal, or output sent to a file or another program).
#[cfg(target_os = "windows")]
pub fn attach_terminal() -> bool {
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE,
    };
    // SAFETY: plain calls without pointers; a failure (no terminal there, or this is a console
    // program with one already) changes nothing.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
        !GetStdHandle(STD_ERROR_HANDLE).is_null()
    }
}

#[cfg(not(target_os = "windows"))]
pub fn attach_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stderr().is_terminal()
}

/// Says why Graft can't go on, where it will be seen: in the terminal, or in a message box.
pub fn say_failure(message: &str, terminal: bool) {
    eprintln!("[graft] {message}");
    if !terminal {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Graft can't start")
            .set_description(message)
            .show();
    }
}

/// Writes crashes to `crash.log` in Graft's app data too (the newest last).
pub fn log_crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let dir = graft_library::app_dir();
        let _ = std::fs::create_dir_all(&dir);
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("crash.log"));
        if let Ok(mut log) = log {
            let thread = std::thread::current();
            let _ = writeln!(
                log,
                "{} Graft {} ({}): {info}\n",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                env!("CARGO_PKG_VERSION"),
                thread.name().unwrap_or("a thread"),
            );
        }
        usual(info);
    }));
}
