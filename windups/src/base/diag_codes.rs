//! The stable error codes of `--diagnostics`, the one list (see diagnostics.rs). A code is never
//! renamed or reused: a debugging consumer keys on the string.

/// Why something failed, as a stable string code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// A config file the run needs is missing or unreadable.
    ConfigMissing,
    /// The catalog or database is on an older schema than this build and was not upgraded.
    DbSchemaOld,
    /// An external tool the run needs was not found.
    ToolMissing,
    /// Bad command line.
    Usage,
    /// A file or folder could not be read or written.
    Io,
    /// A network request failed.
    Net,
    /// The run ended with a non-zero exit code and no more specific error was recorded.
    Failed,
}

impl Code {
    /// Every code, for tests and docs.
    pub const ALL: [Code; 7] = [
        Code::ConfigMissing,
        Code::DbSchemaOld,
        Code::ToolMissing,
        Code::Usage,
        Code::Io,
        Code::Net,
        Code::Failed,
    ];

    /// The string written in records.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::ConfigMissing => "E_CONFIG_MISSING",
            Code::DbSchemaOld => "E_DB_SCHEMA_OLD",
            Code::ToolMissing => "E_TOOL_MISSING",
            Code::Usage => "E_USAGE",
            Code::Io => "E_IO",
            Code::Net => "E_NET",
            Code::Failed => "E_FAILED",
        }
    }
}
