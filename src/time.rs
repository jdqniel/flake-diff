//! Dates and date deltas for `lastModified` timestamps.

const DAY: i64 = 86_400;

/// UTC date of a Unix timestamp, as `YYYY-MM-DD`.
pub fn date(timestamp: i64) -> String {
    // Howard Hinnant's `civil_from_days`. Years start in March, so the leap
    // day is the last day of the year.
    let days = timestamp.div_euclid(DAY) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Signed duration in its largest whole unit, such as `+14 days`.
pub fn delta(seconds: i64) -> String {
    let size = seconds.unsigned_abs();
    let (count, unit) = match size {
        0 => return "same time".into(),
        1..60 => (size, "second"),
        60..3_600 => (size / 60, "minute"),
        3_600..86_400 => (size / 3_600, "hour"),
        _ => (size / 86_400, "day"),
    };
    let sign = if seconds < 0 { '-' } else { '+' };
    let plural = if count == 1 { "" } else { "s" };
    format!("{sign}{count} {unit}{plural}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_match_known_timestamps() {
        for (timestamp, expected) in [
            (0, "1970-01-01"),
            (-1, "1969-12-31"),
            (951_782_400, "2000-02-29"),
            (1_709_251_199, "2024-02-29"),
            (1_709_251_200, "2024-03-01"),
            (1_767_225_599, "2025-12-31"),
            (1_767_225_600, "2026-01-01"),
        ] {
            assert_eq!(date(timestamp), expected);
        }
    }

    #[test]
    fn deltas_use_the_largest_whole_unit() {
        for (seconds, expected) in [
            (0, "same time"),
            (1, "+1 second"),
            (-120, "-2 minutes"),
            (3_600, "+1 hour"),
            (DAY - 1, "+23 hours"),
            (DAY, "+1 day"),
            (14 * DAY + 5, "+14 days"),
            (-3 * DAY, "-3 days"),
        ] {
            assert_eq!(delta(seconds), expected);
        }
    }

    #[test]
    fn extreme_timestamps_do_not_overflow() {
        delta(i64::MIN);
        date(i64::MAX);
        date(i64::MIN);
    }
}
