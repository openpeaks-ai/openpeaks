//! Headless OpenPeaks coach core.
//!
//! Owns the structured-workout model, TrainingPeaks access and provider OAuth.
//! It imports no UI, WebKit or Tauri code; the macOS app is a thin shell over it.

pub mod error;
pub mod model;
pub mod secret;
pub mod telemetry;
pub mod trainingpeaks;
pub mod workout;

pub use error::CoreError;
