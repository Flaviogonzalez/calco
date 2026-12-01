use std::fmt;
use std::path::PathBuf;

/// Errors from setting up or running a tool, as opposed to [`crate::ir::Failure`], which describes
/// a document or surface that could not be read.
#[derive(Debug)]
pub enum Error {
    /// A required executable or model file was not found.
    NotFound(String),
    /// A file could not be read.
    Io {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// An input such as a policy file could not be parsed.
    Invalid {
        /// The file.
        path: PathBuf,
        /// What was wrong.
        message: String,
    },
    /// An external tool ran but failed or returned unexpected output.
    Tool(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound(what) => write!(f, "not found: {what}"),
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Invalid { path, message } => write!(f, "{}: {message}", path.display()),
            Error::Tool(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg_attr(not(feature = "tesseract"), allow(dead_code))]
impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io { path: path.into(), source }
    }

    pub(crate) fn tool(message: impl fmt::Display) -> Self {
        Error::Tool(message.to_string())
    }
}
