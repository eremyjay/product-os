//! Pure procfs parsing, also tested on non-Linux development hosts.
use crate::types::{MonitoringError, ProbeFailureKind};

fn invalid() -> MonitoringError {
    MonitoringError::ProbeFailure(ProbeFailureKind::InvalidMeasurement)
}
fn malformed() -> MonitoringError {
    MonitoringError::ProbeFailure(ProbeFailureKind::MalformedData)
}

pub(super) fn meminfo_field(contents: &str, field: &str) -> Result<u64, MonitoringError> {
    for line in contents.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name != field {
                continue;
            }
            let mut parts = value.split_whitespace();
            let value = parts
                .next()
                .ok_or_else(malformed)?
                .parse::<u64>()
                .map_err(|_| malformed())?;
            if parts.next() != Some("kB") || parts.next().is_some() {
                return Err(malformed());
            }
            return value.checked_mul(1024).ok_or_else(invalid);
        }
    }
    Err(MonitoringError::ProbeFailure(ProbeFailureKind::Unavailable))
}

pub(super) fn memory_info(contents: &str) -> Result<super::RawMemoryInfo, MonitoringError> {
    let total = meminfo_field(contents, "MemTotal")?;
    let available = meminfo_field(contents, "MemAvailable")?;
    let free = meminfo_field(contents, "MemFree")?;
    let buffers = meminfo_field(contents, "Buffers")?;
    let cached = meminfo_field(contents, "Cached")?;
    let reclaimable = meminfo_field(contents, "SReclaimable")?;
    if total == 0 || available > total {
        return Err(invalid());
    }
    let unused = free
        .checked_add(buffers)
        .and_then(|v| v.checked_add(cached))
        .and_then(|v| v.checked_add(reclaimable))
        .ok_or_else(invalid)?;
    let used = total.checked_sub(unused).ok_or_else(invalid)?;
    let percent = ((total - available) as f64 / total as f64 * 100.0) as f32;
    Ok(super::RawMemoryInfo { used, percent })
}

#[cfg(feature = "std")]
pub(super) fn process_info(
    statm: &str,
    stat: &str,
    page_size: i64,
    ticks_per_second: i64,
    uptime_ns: u64,
) -> Result<super::RawProcessInfo, MonitoringError> {
    let page_size = u64::try_from(page_size)
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(invalid)?;
    let ticks = u64::try_from(ticks_per_second)
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(invalid)?;
    let fields: alloc::vec::Vec<&str> = statm.split_whitespace().collect();
    if fields.len() < 7 {
        return Err(malformed());
    }
    let bytes = |field: &str| -> Result<u64, MonitoringError> {
        field
            .parse::<u64>()
            .map_err(|_| malformed())?
            .checked_mul(page_size)
            .ok_or_else(invalid)
    };
    let vms = bytes(fields[0])?;
    let rss = bytes(fields[1])?;
    // comm may contain whitespace and closing parentheses. The final ')' ends it.
    let open = stat.find('(').ok_or_else(malformed)?;
    let close = stat
        .rfind(')')
        .filter(|close| *close > open)
        .ok_or_else(malformed)?;
    let tail = stat.get(close + 1..).ok_or_else(malformed)?;
    if !tail.starts_with(' ') {
        return Err(malformed());
    }
    let fields: alloc::vec::Vec<&str> = tail.split_whitespace().collect();
    if fields.len() < 20 {
        return Err(malformed());
    }
    let nanos = |field: &str| -> Result<u64, MonitoringError> {
        let value = field.parse::<u64>().map_err(|_| malformed())?;
        u64::try_from(u128::from(value) * 1_000_000_000 / u128::from(ticks)).map_err(|_| invalid())
    };
    let start_ns = nanos(fields[19])?;
    let elapsed_ns = uptime_ns
        .checked_sub(start_ns)
        .filter(|age| *age > 0)
        .ok_or_else(invalid)?;
    Ok(super::RawProcessInfo {
        rss,
        vms,
        total_user: nanos(fields[11])?,
        total_system: nanos(fields[12])?,
        elapsed_ns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "std")]
    fn parse_process_info(
        statm: &str,
        stat: &str,
        page_size: i64,
        ticks: i64,
    ) -> Result<super::super::RawProcessInfo, MonitoringError> {
        super::process_info(statm, stat, page_size, ticks, 20_000_000_000)
    }
    const MEMORY: &str = "MemTotal: 1000 kB\nMemAvailable: 400 kB\nMemFree: 100 kB\nBuffers: 50 kB\nCached: 200 kB\nSReclaimable: 50 kB\n";

    #[test]
    fn memory_requires_valid_units_fields_and_ranges() {
        let memory = memory_info(MEMORY).unwrap();
        assert_eq!(memory.used, 600 * 1024);
        assert_eq!(memory.percent, 60.0);
        for (input, expected) in [
            (
                MEMORY.replace("SReclaimable: 50 kB\n", ""),
                "probe_unavailable",
            ),
            (
                MEMORY.replace("50 kB", "PRIVATE_DATA"),
                "malformed_probe_data",
            ),
            (MEMORY.replace("1000 kB", "0 kB"), "invalid_measurement"),
            (MEMORY.replace("400 kB", "1001 kB"), "invalid_measurement"),
            (MEMORY.replace("100 kB", "999 kB"), "invalid_measurement"),
            (
                MEMORY.replace("1000 kB", "18446744073709551615 kB"),
                "invalid_measurement",
            ),
        ] {
            let error = memory_info(&input).err().unwrap();
            assert_eq!(error.diagnostic_detail().0, expected);
            assert!(!alloc::format!("{error:?}").contains("PRIVATE_DATA"));
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn process_rejects_missing_data_and_invalid_clock_without_zero_fallback() {
        let stat = "42 (name with ) inside) S 0 0 0 0 0 0 0 0 0 0 150 75 0 0 0 0 0 0 100";
        let good = parse_process_info("8 2 0 0 0 0 0", stat, 4096, 100).unwrap();
        assert_eq!(good.rss, 8192);
        assert_eq!(good.total_user, 1_500_000_000);
        assert_eq!(good.total_system, 750_000_000);
        assert_eq!(good.elapsed_ns, 19_000_000_000);
        assert_eq!(
            parse_process_info(
                "8 2 0 0 0 0 0",
                &stat.replace("75 0 0 0 0 0 0 100", "75 0 0 0 0 0 0 2000"),
                4096,
                100
            )
            .err()
            .unwrap()
            .diagnostic_detail()
            .0,
            "invalid_measurement"
        );
        for (statm, stat, page, ticks, expected) in [
            ("8 2", stat, 4096, 100, "malformed_probe_data"),
            (
                "8 2 0 0 0 0 0",
                "42 (name) S 0",
                4096,
                100,
                "malformed_probe_data",
            ),
            (
                "8 2 0 0 0 0 0",
                "PRIVATE_DATA",
                4096,
                100,
                "malformed_probe_data",
            ),
            ("8 2 0 0 0 0 0", stat, -1, 100, "invalid_measurement"),
            ("8 2 0 0 0 0 0", stat, 4096, 0, "invalid_measurement"),
            (
                "18446744073709551615 2 0 0 0 0 0",
                stat,
                4096,
                100,
                "invalid_measurement",
            ),
        ] {
            let error = parse_process_info(statm, stat, page, ticks).err().unwrap();
            assert_eq!(error.diagnostic_detail().0, expected);
        }
        assert_eq!(
            parse_process_info("8 2 0 0 0 0 0", &stat.replace("150", "bad"), 4096, 100)
                .err()
                .unwrap()
                .diagnostic_detail()
                .0,
            "malformed_probe_data"
        );
    }
}
