//! Terminal output for the Windows build, which is a windowed program: started from the Start menu
//! it opens no console, but it is given none in a terminal either, and what `songs`, `listen` and
//! `export` print would be lost. Those runs join the console they were started from.

use win32console::console::{HandleType, WinConsole};

/// `ATTACH_PARENT_PROCESS`: the console of whichever process started this one.
const PARENT_PROCESS: u32 = u32::MAX;

/// Joins the parent's console, if it has one. Redirected output still goes where it was sent.
pub fn attach_to_parent() {
    let before = [HandleType::Output, HandleType::Error]
        .map(|stream| (stream, WinConsole::get_std_handle(stream)));
    if WinConsole::attach_console(PARENT_PROCESS).is_err() {
        return; // Started without one: there is nowhere to print to.
    }
    for (stream, handle) in before {
        let Ok(handle) = handle else { continue };
        // Joining may have replaced a file or a pipe. A handle with a console mode is a console.
        let redirected =
            !handle.is_null() && WinConsole::with_handle(handle.clone()).get_mode().is_err();
        if redirected {
            let _ = WinConsole::set_std_handle(stream, handle);
        }
    }
}
