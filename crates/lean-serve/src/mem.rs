//! Resident memory of a process.

/// Resident set size of `pid` in bytes, or `None` when it cannot be read.
#[cfg(target_os = "macos")]
pub fn rss(pid: u32) -> Option<u64> {
    let pid = i32::try_from(pid).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
    // SAFETY: the buffer is writable for `size` bytes; proc_pidinfo writes at most that.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    // SAFETY: a full-size answer filled the struct.
    Some(unsafe { info.assume_init() }.pti_resident_size)
}

/// Resident set size of `pid` in bytes, or `None` when it cannot be read.
#[cfg(target_os = "linux")]
pub fn rss(pid: u32) -> Option<u64> {
    let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf takes an integer and touches no memory of this process.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(pages * u64::try_from(page).ok()?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn own_rss_is_read() {
        let r = super::rss(std::process::id()).unwrap();
        assert!(r > 1024 * 1024, "{r}");
    }
}
