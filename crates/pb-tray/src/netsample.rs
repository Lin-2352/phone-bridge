//! The memory line for the structured log: once a minute, read from this process alone.

use pb_log::{Logger, Stream};

/// Start the sampler: a `perf` line every 60 s on a background thread that ends with the process.
#[cfg(windows)]
pub fn start(lg: Logger) {
    let _ = std::thread::Builder::new()
        .name("pb-sample".into())
        .spawn(move || loop {
            if lg.enabled() {
                lg.set_tz_offset_secs(crate::applog_sys::tz_offset_secs());
                if lg.sample(Stream::Perf, "tray", 10) {
                    let mb = crate::applog_sys::working_set_bytes() as f64 / 1_048_576.0;
                    lg.event(
                        Stream::Perf,
                        "tray",
                        &[
                            ("ws_mb", mb.into()),
                            ("sessions", crate::applog::open_sessions().into()),
                        ],
                    );
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(60));
        });
}

#[cfg(test)]
mod tests {
    /// A sample reads this process only: nothing is started, so nothing is woken for lines nobody reads.
    #[test]
    fn no_program_is_started_for_a_sample() {
        let source = include_str!("netsample.rs");
        assert!(!source.contains(concat!("process::", "Command")));
    }
}
