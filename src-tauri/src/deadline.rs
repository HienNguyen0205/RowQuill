use std::time::Duration;

pub(crate) fn remaining(limit: Duration, elapsed: Duration) -> Option<Duration> {
    limit.checked_sub(elapsed).filter(|left| !left.is_zero())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s01_remaining() {
        let limit = Duration::from_secs(10);
        assert_eq!(
            remaining(limit, Duration::from_secs(9)),
            Some(Duration::from_secs(1))
        );
        assert_eq!(remaining(limit, limit), None);
        assert_eq!(remaining(limit, Duration::from_secs(11)), None);
    }
}
