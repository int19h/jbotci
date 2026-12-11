use std::io;

#[allow(unused_imports)]
use bityzba::{ensures, requires};

/// Set limits on the current test child before it runs the probe.
#[requires(address_space > 0 && cpu_seconds > 0)]
#[ensures(true)]
pub(crate) fn limit_test_child(
    address_space: libc::rlim_t,
    cpu_seconds: libc::rlim_t,
) -> io::Result<()> {
    for (resource, maximum) in [
        (libc::RLIMIT_AS, address_space),
        (libc::RLIMIT_CPU, cpu_seconds),
    ] {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::getrlimit(resource, &mut limit) } != 0 {
            return Err(io::Error::last_os_error());
        }
        limit.rlim_cur = limit.rlim_cur.min(maximum);
        limit.rlim_max = limit.rlim_max.min(maximum);
        if unsafe { libc::setrlimit(resource, &limit) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
