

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
