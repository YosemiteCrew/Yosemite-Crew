//! Local day boundaries for aging outstanding balances.
#[cfg(test)]
mod tests;
mod us_hours;

use super::{Result, StatementError};
use jiff::{
    Timestamp,
    civil::DateTime,
    tz::{TimeZone, offset},
};

pub(super) enum Zone {
    Named(TimeZone),
    UsRule(i8),
}

impl Zone {
    pub(super) fn get(name: &str) -> Option<Self> {
        // These names describe historical rules, not aliases for nearby cities.
        // Some installations no longer include them or link them to city zones.
        let west = match name {
            "EST5EDT" => 5,
            "CST6CDT" => 6,
            "MST7MDT" => 7,
            "PST8PDT" => 8,
            _ => return TimeZone::get(name).ok().map(Self::Named),
        };
        Some(Self::UsRule(west))
    }

    fn wall_time(&self, at: Timestamp) -> DateTime {
        match self {
            Self::Named(zone) => zone.to_datetime(at),
            Self::UsRule(west) => {
                let hour = at.as_nanosecond().div_euclid(3_600_000_000_000) - i128::from(*west);
                let elapsed =
                    us_hours::CHANGES.partition_point(|&change| i128::from(change) <= hour);
                let daylight = (elapsed % 2) as i8;
                offset(daylight - *west).to_datetime(at)
            }
        }
    }

    pub(super) fn start(&self, at: Timestamp) -> Result<DateTime> {
        let day = self.wall_time(at).date();
        // Midnight can be skipped. Preserve the actual start of that civil
        // day, including the hour reached after a gap.
        match self {
            Self::Named(zone) => day
                .to_zoned_datetime(zone.clone())
                .map(|z| z.datetime())
                .map_err(|_| StatementError::DateRange),
            Self::UsRule(_) => Ok(day.at(0, 0, 0, 0)),
        }
    }
}
