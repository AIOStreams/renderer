/// For what a frame waits for.
pub const DISPLAY: i32 = -8;
pub const NORMAL: i32 = 0;
/// For what may come a frame or more late.
pub const PICTURES: i32 = 4;
/// For what nobody waits for.
pub const BACKGROUND: i32 = 10;

#[cfg(any(target_os = "android", target_os = "linux"))]
unsafe extern "C" {
    fn setpriority(which: i32, who: u32, priority: i32) -> i32;
}

/// Of the thread it is called on.
pub fn set_priority(priority: i32) {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    unsafe {
        const PROCESS: i32 = 0;
        setpriority(PROCESS, 0, priority);
    }
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    let _ = priority;
}
