//! The Rust half of the niri-pocket phone app: everything except the UI.
//!
//! Kotlin sends [`core::Command`]s and polls for [`core::Event`]s, both as JSON.
//! Touches and the video surface have calls of their own because they are frequent
//! or cannot be JSON.

pub mod core;
pub mod gestures;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
mod decoder;
