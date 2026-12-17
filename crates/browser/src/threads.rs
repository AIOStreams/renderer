/// For what a frame waits for.
pub const DISPLAY: i32 = -8;
/// For what nobody waits for.
pub const BACKGROUND: i32 = 10;

#[cfg(target_os = "android")]
unsafe extern "C" {
    fn setpriority(which: i32, who: u32, priority: i32) -> i32;
}

/// Of the thread it is called on.
pub fn set_priority(priority: i32) {
    #[cfg(target_os = "android")]
    unsafe {
        const PROCESS: i32 = 0;
        setpriority(PROCESS, 0, priority);
    }
    #[cfg(not(target_os = "android"))]
    let _ = priority;
}
