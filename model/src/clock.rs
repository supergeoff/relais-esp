//! The time that the HTTPS request gives.

/// Reads the whole seconds of the `ts=` line of a Cloudflare trace.
pub fn trace_ts(body: &[u8]) -> Option<u64> {
    body.split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"ts="))
        .and_then(whole_seconds)
}

fn whole_seconds(value: &[u8]) -> Option<u64> {
    let integer = value.split(|&byte| byte == b'.').next()?;
    if integer.is_empty() {
        return None;
    }
    integer.iter().try_fold(0u64, |seconds, &byte| {
        let digit = byte.checked_sub(b'0').filter(|&digit| digit <= 9)?;
        seconds.checked_mul(10)?.checked_add(u64::from(digit))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_parses_ts() {
        assert_eq!(
            trace_ts(b"fl=1\nts=1766170000.123\nip=x\n"),
            Some(1766170000)
        );
    }

    #[test]
    fn trace_without_ts() {
        assert_eq!(trace_ts(b"fl=1\nip=x\n"), None);
        assert_eq!(trace_ts(b"ts=\n"), None);
        assert_eq!(trace_ts(b"xts=5\n"), None);
    }
}
