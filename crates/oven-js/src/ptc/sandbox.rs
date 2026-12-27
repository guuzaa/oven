//! Enter confinement before reading any model input. No native JS modules.
#[cfg(target_os = "macos")]
pub(super) fn restrict() -> Result<(), String> {
    use std::ffi::{CStr, c_char};
    unsafe extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> i32;
        fn sandbox_free_error(error: *mut c_char);
    }
    let policy = c"(version 1)(deny default)(allow sysctl-read)";
    let mut error = std::ptr::null_mut();
    // SAFETY: sandbox_init consumes a NUL-terminated profile and returns an
    // optional owned error string. This runs once before the worker starts.
    unsafe {
        if sandbox_init(policy.as_ptr(), 0, &mut error) == 0 {
            return Ok(());
        }
        if error.is_null() {
            return Err("PTC sandbox unavailable".into());
        }
        let reason = CStr::from_ptr(error).to_string_lossy().into_owned();
        sandbox_free_error(error);
        Err(format!("PTC sandbox unavailable: {reason}"))
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
pub(super) fn restrict() -> Result<(), String> {
    use libc::{sock_filter, sock_fprog};
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc00000b7;
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000003e;
    const LOAD: u16 = 0x20;
    const EQUAL: u16 = 0x15;
    const RETURN: u16 = 0x06;
    let ins = |code, jt, jf, k| sock_filter { code, jt, jf, k };
    let mut filter = vec![
        ins(LOAD, 0, 0, 4), // seccomp_data.arch
        ins(EQUAL, 1, 0, ARCH),
        ins(RETURN, 0, 0, libc::SECCOMP_RET_KILL_PROCESS),
        ins(LOAD, 0, 0, 0), // seccomp_data.nr
    ];
    for call in [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_mprotect,
        libc::SYS_futex,
        libc::SYS_clock_gettime,
        libc::SYS_getrandom,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_rt_sigreturn,
        libc::SYS_rt_sigprocmask,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ] {
        filter.push(ins(EQUAL, 0, 1, call as u32));
        filter.push(ins(RETURN, 0, 0, libc::SECCOMP_RET_ALLOW));
    }
    filter.push(ins(
        RETURN,
        0,
        0,
        libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
    ));
    let program = sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: the kernel copies the filter synchronously. Only stdin/stdout
    // and the null stderr are needed by this single-threaded child.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) != 0
        {
            return Err(format!(
                "PTC sandbox unavailable: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

#[cfg(not(any(
    target_os = "macos",
    all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )
)))]
pub(super) fn restrict() -> Result<(), String> {
    Err("PTC sandbox unavailable on this platform".into())
}
