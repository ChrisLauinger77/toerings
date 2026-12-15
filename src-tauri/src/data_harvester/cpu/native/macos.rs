use super::Times;
use crate::data_harvester::macos::{check, Host};
use std::{io, ptr};

struct ProcessorInfo {
    data: libc::processor_info_array_t,
    words: u32,
}

impl Drop for ProcessorInfo {
    fn drop(&mut self) {
        // Mach owns the allocation and returns its length in integer_t units.
        unsafe {
            mach2::vm::mach_vm_deallocate(
                mach2::traps::mach_task_self(),
                self.data as _,
                u64::from(self.words) * size_of::<libc::integer_t>() as u64,
            );
        }
    }
}

fn point(ticks: &[u32]) -> super::Point {
    let work = f64::from(ticks[libc::CPU_STATE_USER as usize])
        + f64::from(ticks[libc::CPU_STATE_SYSTEM as usize])
        + f64::from(ticks[libc::CPU_STATE_NICE as usize]);
    (work, work + f64::from(ticks[libc::CPU_STATE_IDLE as usize]))
}

pub(super) fn read_times(average: bool) -> io::Result<Times> {
    let host = Host::new();
    let mut count = 0;
    let mut data = ptr::null_mut();
    let mut words = 0;
    // On success the kernel provides one CPU_STATE_MAX array per processor.
    check(unsafe {
        libc::host_processor_info(
            host.0,
            libc::PROCESSOR_CPU_LOAD_INFO,
            &mut count,
            &mut data,
            &mut words,
        )
    })?;
    let info = ProcessorInfo { data, words };
    if data.is_null() || count == 0 || count.checked_mul(libc::CPU_STATE_MAX as u32) != Some(words)
    {
        return Err(io::Error::other("Invalid processor data"));
    }
    // Read as unsigned ticks, keeping the Mach allocation alive through collect.
    let ticks = unsafe { std::slice::from_raw_parts(info.data.cast::<u32>(), words as usize) };
    let cores = ticks
        .chunks_exact(libc::CPU_STATE_MAX as usize)
        .map(|cpu| Some(point(cpu)))
        .collect();
    let average = if average {
        let mut load = libc::host_cpu_load_info {
            cpu_ticks: [0; libc::CPU_STATE_MAX as usize],
        };
        let mut len = libc::HOST_CPU_LOAD_INFO_COUNT;
        check(unsafe {
            libc::host_statistics64(
                host.0,
                libc::HOST_CPU_LOAD_INFO,
                ptr::from_mut(&mut load).cast(),
                &mut len,
            )
        })?;
        if len != libc::HOST_CPU_LOAD_INFO_COUNT {
            return Err(io::Error::other("Incomplete host CPU counters"));
        }
        Some(point(&load.cpu_ticks))
    } else {
        None
    };
    Ok(Times { cores, average })
}

#[test]
fn nice_ticks_contribute_to_busy_and_total_time() {
    let mut ticks = [0; libc::CPU_STATE_MAX as usize];
    ticks[libc::CPU_STATE_NICE as usize] = 3;
    ticks[libc::CPU_STATE_IDLE as usize] = 7;
    assert_eq!(point(&ticks), (3.0, 10.0));
}
