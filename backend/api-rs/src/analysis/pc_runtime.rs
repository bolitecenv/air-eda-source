//! Resource accounting for the native application's solver processes.
//! EMC no longer needs a bundled runtime: the FDTD solver is part of this
//! program.
pub(super) fn group_rss(text: &str, group: u32) -> Result<u64, String> {
    let mut total = 0u64;
    for line in text.lines() {
        let mut columns = line.split_whitespace();
        let pid = columns.next().and_then(|s| s.parse::<u32>().ok());
        let rss = columns.next().and_then(|s| s.parse::<u64>().ok());
        if pid == Some(group) {
            total = total.saturating_add(rss.ok_or("Cannot read solver memory")?);
        }
    }
    Ok(total)
}
