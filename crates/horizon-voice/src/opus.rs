use libloading::Library;
use std::ffi::c_void;
use thiserror::Error;

const OPUS_APPLICATION_VOIP: i32 = 2048;
const MAX_PACKET: usize = 4_000;
const MAX_FRAME_SAMPLES: usize = 5_760;

#[derive(Debug, Error)]
pub enum OpusError {
    #[error("libopus is unavailable: {0}")]
    Unavailable(String),
    #[error("opus encoder/decoder creation failed ({0})")]
    Creation(i32),
    #[error("opus encode failed ({0})")]
    Encode(i32),
    #[error("opus decode failed ({0})")]
    Decode(i32),
    #[error("invalid PCM frame: expected {expected} samples, got {got}")]
    InvalidFrame { expected: usize, got: usize },
}

type EncoderCreate = unsafe extern "C" fn(i32, i32, i32, *mut i32) -> *mut c_void;
type EncoderEncode = unsafe extern "C" fn(*mut c_void, *const i16, i32, *mut u8, i32) -> i32;
type DecoderCreate = unsafe extern "C" fn(i32, i32, *mut i32) -> *mut c_void;
type DecoderDecode = unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut i16, i32, i32) -> i32;
type Destroy = unsafe extern "C" fn(*mut c_void);

/// Runtime-loaded Opus codec. Keeping libopus out of the link line means the
/// voice process still builds and starts (returning `Unavailable`) on hosts
/// without libopus installed.
pub struct OpusCodec {
    _library: Library,
    encoder: *mut c_void,
    decoder: *mut c_void,
    encode: EncoderEncode,
    decode: DecoderDecode,
    destroy_encoder: Destroy,
    destroy_decoder: Destroy,
    frame_size: usize,
}

impl OpusCodec {
    pub fn new(sample_rate: u32, frame_ms: u16) -> Result<Self, OpusError> {
        let library = load_library()?;
        // Safety: every symbol below is looked up with its exact documented
        // libopus C signature; the Library is kept alive for the lifetime of
        // the copied function pointers and contexts.
        let encoder_create: EncoderCreate = unsafe {
            *library
                .get(b"opus_encoder_create\0")
                .map_err(|error| OpusError::Unavailable(error.to_string()))?
        };
        let encoder_encode: EncoderEncode = unsafe {
            *library
                .get(b"opus_encode\0")
                .map_err(|error| OpusError::Unavailable(error.to_string()))?
        };
        let encoder_destroy: Destroy = unsafe {
            *library
                .get(b"opus_encoder_destroy\0")
                .map_err(|error| OpusError::Unavailable(error.to_string()))?
        };
        let decoder_create: DecoderCreate = unsafe {
            *library
                .get(b"opus_decoder_create\0")
                .map_err(|error| OpusError::Unavailable(error.to_string()))?
        };
        let decoder_decode: DecoderDecode = unsafe {
            *library
                .get(b"opus_decode\0")
                .map_err(|error| OpusError::Unavailable(error.to_string()))?
        };
        let decoder_destroy: Destroy = unsafe {
            *library
                .get(b"opus_decoder_destroy\0")
                .map_err(|error| OpusError::Unavailable(error.to_string()))?
        };

        let mut error = 0i32;
        // Safety: valid sample rate/channels/application constants and a valid
        // out-pointer for the error code.
        let encoder =
            unsafe { encoder_create(sample_rate as i32, 1, OPUS_APPLICATION_VOIP, &mut error) };
        if encoder.is_null() || error < 0 {
            return Err(OpusError::Creation(error));
        }
        error = 0;
        // Safety: same contract for the decoder.
        let decoder = unsafe { decoder_create(sample_rate as i32, 1, &mut error) };
        if decoder.is_null() || error < 0 {
            // Safety: encoder is non-null and owned by this function.
            unsafe { encoder_destroy(encoder) };
            return Err(OpusError::Creation(error));
        }
        let frame_size = (sample_rate as usize * usize::from(frame_ms)) / 1_000;
        Ok(Self {
            _library: library,
            encoder,
            decoder,
            encode: encoder_encode,
            decode: decoder_decode,
            destroy_encoder: encoder_destroy,
            destroy_decoder: decoder_destroy,
            frame_size,
        })
    }

    pub fn available() -> bool {
        load_library().is_ok()
    }

    pub fn frame_size(&self) -> usize {
        self.frame_size
    }

    pub fn encode(&mut self, pcm: &[i16]) -> Result<Vec<u8>, OpusError> {
        if pcm.len() != self.frame_size {
            return Err(OpusError::InvalidFrame {
                expected: self.frame_size,
                got: pcm.len(),
            });
        }
        let mut packet = vec![0u8; MAX_PACKET];
        // Safety: pcm contains exactly frame_size samples and packet has
        // MAX_PACKET writable bytes, matching the libopus contract.
        let encoded = unsafe {
            (self.encode)(
                self.encoder,
                pcm.as_ptr(),
                self.frame_size as i32,
                packet.as_mut_ptr(),
                MAX_PACKET as i32,
            )
        };
        if encoded < 0 {
            return Err(OpusError::Encode(encoded));
        }
        packet.truncate(encoded as usize);
        Ok(packet)
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<i16>, OpusError> {
        let mut pcm = vec![0i16; MAX_FRAME_SAMPLES];
        // Safety: packet is a valid slice length, pcm has MAX_FRAME_SAMPLES
        // writable samples; channels is 1.
        let decoded = unsafe {
            (self.decode)(
                self.decoder,
                packet.as_ptr(),
                packet.len() as i32,
                pcm.as_mut_ptr(),
                MAX_FRAME_SAMPLES as i32,
                0,
            )
        };
        if decoded < 0 {
            return Err(OpusError::Decode(decoded));
        }
        pcm.truncate(decoded as usize);
        Ok(pcm)
    }
}

impl Drop for OpusCodec {
    fn drop(&mut self) {
        // Safety: both contexts were created by libopus and are owned here;
        // they are destroyed exactly once.
        unsafe {
            (self.destroy_encoder)(self.encoder);
            (self.destroy_decoder)(self.decoder);
        }
    }
}

fn load_library() -> Result<Library, OpusError> {
    let mut candidates = Vec::new();
    if let Ok(path) = std::env::var("HORIZON_OPUS_LIB") {
        candidates.push(path);
    }
    candidates.extend(
        [
            "libopus.so.0",
            "libopus.so",
            "/usr/lib/x86_64-linux-gnu/libopus.so.0",
            "libopus.dylib",
            "opus.dll",
        ]
        .map(str::to_string),
    );
    let mut last = String::new();
    for path in candidates {
        // Safety: loading a library executes its initializers; the path is a
        // configured/known system library.
        match unsafe { Library::new(&path) } {
            Ok(library) => return Ok(library),
            Err(error) => last = format!("{path}: {error}"),
        }
    }
    Err(OpusError::Unavailable(last))
}
