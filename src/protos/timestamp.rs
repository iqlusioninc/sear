//! TAI64N timestamps

use std::time::SystemTime;

include!(concat!(env!("OUT_DIR"), "/sear.timestamp.rs"));

impl Tai64n {
    /// Create a `Tai64n` proto representing the current time
    pub fn now() -> Self {
        Self::from(SystemTime::now())
    }
}

impl From<SystemTime> for Tai64n {
    fn from(time: SystemTime) -> Self {
        tai64::Tai64N::from_system_time(&time).into()
    }
}

impl From<tai64::Tai64N> for Tai64n {
    fn from(t: tai64::Tai64N) -> Self {
        Self {
            value: t.to_bytes().to_vec(),
        }
    }
}
