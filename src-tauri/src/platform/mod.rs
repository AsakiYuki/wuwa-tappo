//! OS-specific integrations (autostart and Linux desktop backends).

pub(crate) mod autostart;
pub(crate) mod exec;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
