use serde::{Deserialize, Serialize};

/// Default Unix socket exposed by the privileged plugin helper.
pub const PLUGIN_HELPER_SOCKET: &str = "/run/mop-helper/plugin.sock";
/// Optional environment override used by development and tests.
pub const PLUGIN_HELPER_SOCKET_ENV: &str = "MOP_PLUGIN_HELPER_SOCKET";

/// Request sent by the unprivileged mop daemon to start one packaged plugin.
///
/// Only the plugin identity and the requested writable directories cross the
/// trust boundary. Unit names, users, executables, environment variables and
/// systemd properties are all derived by the helper from root-owned files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginStartRequest {
    pub plugin_id: String,
    pub version: String,
    #[serde(default)]
    pub read_write_paths: Vec<String>,
}

/// Response returned by the privileged plugin helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginStartResponse {
    pub ok: bool,
    #[serde(default)]
    pub unit_name: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub error: Option<String>,
}

impl PluginStartResponse {
    pub fn success(unit_name: String, pid: u32) -> Self {
        Self {
            ok: true,
            unit_name: Some(unit_name),
            pid: Some(pid),
            error: None,
        }
    }

    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            unit_name: None,
            pid: None,
            error: Some(message.into()),
        }
    }
}
