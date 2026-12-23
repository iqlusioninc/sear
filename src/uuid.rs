//! UUIDs uniquely identify `sear` archives and function as an input to
//! HKDF to produce archive-specific cryptographic keys.

pub use uuid::Uuid;

/// Create a random UUID using the operating system's random number generator.
pub fn new_v4() -> Uuid {
    Uuid::new_v4()
}
