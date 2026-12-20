/// One in-flight catalog fetch, with any burst of invalidations folded into a
/// single follow-up fetch. Sequence checks reject responses from an old login.
#[derive(Default, Debug)]
pub(crate) struct ThemeCatalogRefresh {
    sequence: u64,
    in_flight: Option<u64>,
    queued: bool,
}

impl ThemeCatalogRefresh {
    pub(crate) fn begin(&mut self) -> Option<u64> {
        if self.in_flight.is_some() {
            self.queued = true;
            return None;
        }
        self.sequence = self.sequence.wrapping_add(1).max(1);
        self.in_flight = Some(self.sequence);
        Some(self.sequence)
    }

    /// Returns whether the response belongs to the current request and whether
    /// one coalesced follow-up request should start.
    pub(crate) fn complete(&mut self, sequence: u64) -> Option<bool> {
        if self.in_flight != Some(sequence) {
            return None;
        }
        self.in_flight = None;
        Some(std::mem::take(&mut self.queued))
    }

    pub(crate) fn abort(&mut self, sequence: u64) {
        if self.in_flight == Some(sequence) {
            self.in_flight = None;
            self.queued = false;
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.in_flight = None;
        self.queued = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidation_bursts_coalesce_and_old_account_responses_are_ignored() {
        let mut refresh = ThemeCatalogRefresh::default();
        let first = refresh.begin().unwrap();
        assert!(refresh.begin().is_none());
        assert!(refresh.begin().is_none());
        assert_eq!(refresh.complete(first), Some(true));

        let second = refresh.begin().unwrap();
        assert_ne!(first, second);
        assert_eq!(refresh.complete(first), None);
        refresh.invalidate();
        assert_eq!(refresh.complete(second), None);
        let after_login = refresh.begin().unwrap();
        assert_ne!(second, after_login);
        assert_eq!(refresh.complete(after_login), Some(false));
    }

    #[test]
    fn failed_fetch_can_be_retried_without_keeping_a_stale_pending_request() {
        let mut refresh = ThemeCatalogRefresh::default();
        let first = refresh.begin().unwrap();
        refresh.abort(first);
        let retry = refresh.begin().unwrap();
        assert_ne!(first, retry);
        assert_eq!(refresh.complete(retry), Some(false));
    }
}
