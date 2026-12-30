//! Host-only bindings for an isolated Note emulator session.

use std::{fmt, sync::Arc};

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
pub enum TestDeviceError {
    Startup,
}

impl fmt::Display for TestDeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Could not start the Note emulator.")
    }
}

impl std::error::Error for TestDeviceError {}

#[derive(uniffi::Object)]
pub struct TestDevice {
    server: note_emulator::Server,
}

#[uniffi::export]
impl TestDevice {
    #[uniffi::constructor]
    pub fn new() -> Result<Arc<Self>, TestDeviceError> {
        let server = note_emulator::start().map_err(|_| TestDeviceError::Startup)?;
        Ok(Arc::new(Self { server }))
    }

    pub fn url(&self) -> String {
        self.server.url()
    }

    pub fn token(&self) -> String {
        self.server.token()
    }

    /// Applies a JSON control command. A rejected command returns a JSON error object.
    pub fn control(&self, json: String) -> String {
        self.server
            .control(json)
            .unwrap_or_else(|_| r#"{"error":"The emulator rejected the control command."}"#.into())
    }

    pub fn status(&self) -> String {
        self.server.status()
    }

    pub fn shutdown(&self) {
        self.server.stop();
    }
}
