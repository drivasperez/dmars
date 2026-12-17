//! Differential-testing oracle: tooling for comparing dmars's
//! assembler output against the vendored pmars-0.9.4 assembler.
//!
//! Two layers:
//!
//! * [`listing_parser`] — always available. Parses pmars's `-A`
//!   textual listing into the [`crate::asm::listing::ListingOutput`]
//!   shape, so tests and users can diff saved pmars output without a
//!   C toolchain.
//!
//! * [`assemble`] and [`assemble_listing`] — gated behind the
//!   `oracle-pmars` cargo feature. Compile the vendored pmars
//!   sources into a static library and call them in-process, so
//!   differential fuzzing doesn't pay subprocess fork/exec per call.
//!
//! The high-level entry point for callers is [`assemble`]: give it a
//! Redcode source string, get back a `ListingOutput` already parsed
//! and ready to diff against `dmars::asm::assemble(source)`.

pub mod listing_parser;

pub use listing_parser::parse_listing;

#[cfg(feature = "oracle-pmars")]
mod ffi {
    use std::ffi::CString;
    use std::io::Write;
    use std::path::Path;
    use std::sync::Mutex;

    use crate::asm::listing::ListingOutput;

    // pmars keeps its entire assembler state in file-scope globals —
    // `warrior[]`, `errorcode`, `SWITCH_*`, static buffers in asm.c,
    // etc. It is fundamentally single-threaded. Serialise every call
    // through this mutex so concurrent callers (notably `cargo test`,
    // which runs integration tests in parallel by default) don't
    // corrupt each other's runs.
    static ORACLE_LOCK: Mutex<()> = Mutex::new(());

    // Return codes from the shim's error channel (negative) are
    // distinct from pmars's own `errorcode` (non-negative).
    const SHIM_ERR_DUP_STDOUT: i32 = -1;
    const SHIM_ERR_OPEN_OUT: i32 = -2;
    const SHIM_ERR_DUP2: i32 = -3;

    unsafe extern "C" {
        fn pm_oracle_assemble_listing(
            input_path: *const std::os::raw::c_char,
            output_path: *const std::os::raw::c_char,
        ) -> std::os::raw::c_int;
    }

    /// Failure mode from an oracle call. Distinguishes between
    /// shim-level I/O failure and pmars-level assembly errors.
    #[derive(Debug, thiserror::Error)]
    pub enum OracleError {
        #[error("shim I/O failure: could not dup stdout")]
        ShimDupStdout,
        #[error("shim I/O failure: could not open capture file")]
        ShimOpenOutput,
        #[error("shim I/O failure: dup2 over stdout failed")]
        ShimDup2,
        #[error("pmars rejected the input (errorcode {0})")]
        PmarsError(i32),
        #[error("path contained interior NUL byte")]
        PathHasNul,
        #[error("tempfile creation failed: {0}")]
        Io(#[from] std::io::Error),
    }

    /// Low-level path-based entry point. Assembles the warrior at
    /// `input_path` via pmars in `-A` listing mode, writing captured
    /// stdout to `output_path`. Returns `Ok(())` on pmars
    /// `errorcode == 0`. Pmars's own errors come back as
    /// [`OracleError::PmarsError`]; the capture file still contains
    /// whatever pmars printed before bailing, which is useful for
    /// diagnostics.
    pub fn assemble_listing(input_path: &Path, output_path: &Path) -> Result<(), OracleError> {
        let input_c = path_to_cstring(input_path)?;
        let output_c = path_to_cstring(output_path)?;

        let _guard = ORACLE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // SAFETY: both paths are valid NUL-terminated C strings for
        // the duration of the call; the shim does not retain either
        // pointer.
        let rc = unsafe { pm_oracle_assemble_listing(input_c.as_ptr(), output_c.as_ptr()) };

        match rc {
            0 => Ok(()),
            SHIM_ERR_DUP_STDOUT => Err(OracleError::ShimDupStdout),
            SHIM_ERR_OPEN_OUT => Err(OracleError::ShimOpenOutput),
            SHIM_ERR_DUP2 => Err(OracleError::ShimDup2),
            other => Err(OracleError::PmarsError(other)),
        }
    }

    /// High-level entry point: assemble `source` via pmars and return
    /// a parsed [`ListingOutput`] ready for diffing against dmars's.
    ///
    /// Internally this writes `source` to a tempfile, calls
    /// [`assemble_listing`], reads the captured output, and feeds it
    /// through [`super::parse_listing`]. pmars error exits surface as
    /// `Err(OracleError::PmarsError)` — the partially-captured
    /// listing is discarded in that case; use [`assemble_listing`]
    /// directly if you need the partial text for diagnostics.
    pub fn assemble(source: &str) -> Result<ListingOutput, OracleError> {
        let mut input = tempfile::NamedTempFile::new()?;
        input.write_all(source.as_bytes())?;
        input.flush()?;
        let input_path = input.path().to_path_buf();

        let output = tempfile::NamedTempFile::new()?;
        let output_path = output.path().to_path_buf();

        assemble_listing(&input_path, &output_path)?;

        let text = std::fs::read_to_string(&output_path)?;
        Ok(super::parse_listing(&text))
    }

    fn path_to_cstring(p: &Path) -> Result<CString, OracleError> {
        let s = p.to_str().ok_or(OracleError::PathHasNul)?;
        CString::new(s).map_err(|_| OracleError::PathHasNul)
    }
}

#[cfg(feature = "oracle-pmars")]
pub use ffi::{OracleError, assemble, assemble_listing};
