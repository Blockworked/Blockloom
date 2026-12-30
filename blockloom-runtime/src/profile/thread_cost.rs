//! Separate work on the simulation thread from I/O and scheduler delays.
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Cost {
    readback: bool,
    elapsed_ms: f64,
    cpu_ms: f64,
    minor_faults: libc::c_long,
    major_faults: libc::c_long,
    voluntary_switches: libc::c_long,
    involuntary_switches: libc::c_long,
}

fn usage() -> Option<libc::rusage> {
    let mut value = std::mem::MaybeUninit::uninit();
    // SAFETY: getrusage initializes the output on success.
    unsafe {
        (libc::getrusage(libc::RUSAGE_THREAD, value.as_mut_ptr()) == 0).then(|| value.assume_init())
    }
}

pub(super) fn sample() -> Option<(libc::rusage, u64)> {
    Some((usage()?, super::cpu_nanos(libc::CLOCK_THREAD_CPUTIME_ID)?))
}

pub(super) fn difference(
    before: Option<(libc::rusage, u64)>,
    readback: bool,
    elapsed_ms: f64,
) -> Option<Cost> {
    // The rusage CPU counters can round a sub-millisecond transfer to a whole tick.
    let cpu = super::cpu_nanos(libc::CLOCK_THREAD_CPUTIME_ID)?;
    let end = usage()?;
    let (start, begin) = before?;
    Some(Cost {
        readback,
        elapsed_ms,
        cpu_ms: cpu.checked_sub(begin)? as f64 / 1e6,
        minor_faults: end.ru_minflt - start.ru_minflt,
        major_faults: end.ru_majflt - start.ru_majflt,
        voluntary_switches: end.ru_nvcsw - start.ru_nvcsw,
        involuntary_switches: end.ru_nivcsw - start.ru_nivcsw,
    })
}
