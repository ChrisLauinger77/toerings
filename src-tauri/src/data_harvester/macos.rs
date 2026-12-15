//! Shared ownership and fixed-size queries for Darwin collectors.
use std::{io, mem::MaybeUninit, ptr};

pub(super) struct Host(pub libc::host_t);

impl Host {
    pub fn new() -> Self {
        // Each call acquires a send right, even when the port name is reused.
        Self(unsafe { mach2::mach_init::mach_host_self() })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            mach2::mach_port::mach_port_deallocate(mach2::traps::mach_task_self(), self.0);
        }
    }
}

pub(super) fn check(status: libc::kern_return_t) -> io::Result<()> {
    if status != libc::KERN_SUCCESS {
        return Err(io::Error::other(format!("Mach query failed ({status})")));
    }
    Ok(())
}

/// Safety: the MIB must return a fixed-size C value with the layout of T.
pub(super) unsafe fn query<T>(mut mib: impl AsMut<[i32]>) -> io::Result<T> {
    let mib = mib.as_mut();
    let mut value = MaybeUninit::<T>::zeroed();
    let mut len = size_of::<T>();
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            value.as_mut_ptr().cast(),
            &mut len,
            ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    if len != size_of::<T>() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Incomplete sysctl response",
        ));
    }
    Ok(unsafe { value.assume_init() })
}
