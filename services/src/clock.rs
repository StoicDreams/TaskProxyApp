//! Times as this computer shows them: in its time zone. In this crate's tests times show in UTC, or the zone a test
//! sets for its thread (`set_zone`), so what a test reads is the same on every computer and in every zone. Read the
//! time here, never through `chrono::Local` elsewhere (2026-12-09: triggers, runbooks, page media and the copyright
//! year read the computer's zone, which tests can't set).

use chrono::{DateTime, FixedOffset, TimeZone, Utc};

#[cfg(test)]
thread_local! {
    /// The zone this thread's times show in, in a test.
    static ZONE: std::cell::Cell<FixedOffset> = const { std::cell::Cell::new(FixedOffset::east_opt(0).expect("UTC")) };
}

/// Shows this thread's times `offset` east of UTC, in a test.
#[cfg(test)]
pub fn set_zone(offset: FixedOffset) {
    ZONE.with(|zone| zone.set(offset));
}

/// `at` in this computer's time zone.
pub fn local<Tz: TimeZone>(at: &DateTime<Tz>) -> DateTime<FixedOffset> {
    #[cfg(test)]
    return at.with_timezone(&ZONE.with(|zone| zone.get()));
    #[cfg(not(test))]
    at.with_timezone(&chrono::Local).fixed_offset()
}

/// Now, in this computer's time zone.
pub fn now() -> DateTime<FixedOffset> {
    local(&Utc::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_show_in_utc_until_a_zone_is_set() {
        let at = DateTime::from_timestamp_millis(1_700_000_000_000).unwrap();
        assert_eq!(local(&at).to_rfc3339(), "2023-11-14T22:13:20+00:00");
        assert_eq!(now().offset().local_minus_utc(), 0);
        set_zone(FixedOffset::west_opt(5 * 3600).unwrap());
        assert_eq!(local(&at).format("%Y-%m-%d %H:%M").to_string(), "2023-11-14 17:13");
        assert_eq!(now().offset().local_minus_utc(), -5 * 3600);
        set_zone(FixedOffset::east_opt(0).unwrap());
    }
}
