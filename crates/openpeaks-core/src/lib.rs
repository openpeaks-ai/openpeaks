//! Headless OpenPeaks coach core.
//!
//! Owns the structured-workout model, TrainingPeaks access and provider OAuth.
//! It imports no UI, WebKit or Tauri code; the macOS app is a thin shell over it.

pub mod analytics;
pub mod artifact;
pub mod assistant;
pub mod dataset;
pub mod error;
pub mod events;
pub mod model;
pub mod schedule;
pub mod secret;
pub mod store;
pub mod telemetry;
pub mod trainingpeaks;
pub mod workout;

pub use error::CoreError;
