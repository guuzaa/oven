//! Shared presentation vocabulary. Domain conversions live with their source types.
mod catalog;
mod report;
pub use catalog::{Code, Language, Recovery};
pub use report::{CREDENTIAL_REJECTED, Report};
