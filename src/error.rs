//! Typed error handling for wettek.
//!
//! Every subsystem returns [`Error`] (or a plain `String` once it crosses a
//! thread boundary into a UI event). Nothing in the capture or writer threads
//! is allowed to panic: a failure must surface as an event so the other track
//! keeps recording and already-captured audio is finalized to disk.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("audio device error: {0}")]
    Device(String),

    #[error("WASAPI: {0}")]
    Wasapi(#[from] wasapi::WasapiError),

    #[error("opus encoder: {0}")]
    Opus(#[from] opus_pure::Error),

    #[error("resampler: {0}")]
    Resample(String),

    #[error("unsupported sample format: {0}")]
    SampleFormat(String),

    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),

    #[error("wav: {0}")]
    Wav(#[from] hound::Error),
}

impl From<rubato::ResampleError> for Error {
    fn from(e: rubato::ResampleError) -> Self {
        Error::Resample(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
