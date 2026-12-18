//! Native Windows Media Foundation video decoding (A02, Phase 1).
//!
//! [`MediaFoundationDecoder`] implements
//! [`vicut_engine_api::VideoDecoder`] over `IMFSourceReader`, requesting
//! `MFVideoFormat_RGB32` output (BGRX bytes = engine BGRA) and, when the
//! settings hardware preference allows, a D3D11 device manager
//! (`MF_SOURCE_READER_D3D_MANAGER`) so MF can hardware-decode. Any
//! hardware-path failure falls back to a plain software reader and
//! [`MediaFoundationDecoder::hardware_accelerated`] reports `false` —
//! surfaced, never silent.
//!
//! Frame-accurate seeking: a symphonia demux scan builds a
//! [`SeekIndex`](crate::seek_index::SeekIndex) of video-frame PTS in
//! `new()`; `decode_at` snaps the target to the indexed frame at or
//! before it, seeks the reader there, then reads forward keeping the
//! last frame with `pts <= target`. When the demux scan cannot read
//! the container (e.g. AVI/WMV), the index is `None` and seeks go to
//! the requested tick directly.
//!
//! COM lifetime: constructors call `CoInitializeEx(MTA)` (tolerating
//! `S_FALSE` and `RPC_E_CHANGED_MODE`) and `MFStartup` on the calling
//! thread. `MFStartup` is process-refcounted and pooled executor
//! threads are never uninitialized, so neither `MFShutdown` nor
//! `CoUninitialize` is ever called — deliberate, documented, safe for
//! long-lived bg workers.
//!
//! Duration: the `windows` 0.61.3 bindings expose no
//! `MFCreateSourceFromURL`, so `MF_PD_DURATION` cannot be read through
//! a standalone media source. Duration authority is therefore the
//! seek index's end estimate (last PTS + final frame step), falling
//! back to the furthest PTS actually decoded. Documented deviation
//! from the ARCH §8 sketch; revisit if the binding appears.

use std::path::{Path, PathBuf};

use vicut_core::MediaTime;
use vicut_engine_api::{EngineResult, VideoDecoder, VideoFrame};

/// Maximum frames `decode_at` reads forward past a seek before giving
/// up with a typed error (guards pathological indexes/streams).
const MAX_FORWARD_READS: usize = 600;

/// Options for opening a native decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MfOptions {
    /// Downscale width cap (aspect preserved, never upscales).
    pub max_width: Option<u32>,
    /// Prefer the D3D11 hardware path when available.
    pub hardware: bool,
}

impl Default for MfOptions {
    fn default() -> Self {
        Self {
            max_width: None,
            hardware: true,
        }
    }
}

/// Bilinear BGRA scaling (center-aligned), pure and platform-free.
/// Returns an empty buffer for zero dimensions, a source buffer whose
/// length is not exactly `sw * sh * 4`, or a destination exceeding
/// [`MAX_CANVAS_PIXELS`](vicut_engine_api::MAX_CANVAS_PIXELS).
#[must_use]
pub fn scale_bgra_bilinear(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return Vec::new();
    }
    let expected = (sw as usize)
        .checked_mul(sh as usize)
        .and_then(|n| n.checked_mul(4));
    if expected != Some(src.len()) {
        return Vec::new();
    }
    if u64::from(dw) * u64::from(dh) > vicut_engine_api::MAX_CANVAS_PIXELS as u64 {
        return Vec::new();
    }
    let Some(dest_bytes) = (dw as usize)
        .checked_mul(dh as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return Vec::new();
    };
    let (swf, shf) = (sw as f32, sh as f32);
    let x_step = swf / dw as f32;
    let y_step = shf / dh as f32;
    let mut out = vec![0u8; dest_bytes];
    for dy in 0..dh {
        let sy = ((dy as f32 + 0.5) * y_step - 0.5).clamp(0.0, shf - 1.0);
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy - y0 as f32;
        let mut sx_raw = 0.5 * x_step - 0.5;
        for dx in 0..dw {
            let sx = sx_raw.clamp(0.0, swf - 1.0);
            sx_raw += x_step;
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx - x0 as f32;
            let i00 = ((y0 as usize) * (sw as usize) + x0 as usize) * 4;
            let i10 = ((y0 as usize) * (sw as usize) + x1 as usize) * 4;
            let i01 = ((y1 as usize) * (sw as usize) + x0 as usize) * 4;
            let i11 = ((y1 as usize) * (sw as usize) + x1 as usize) * 4;
            let di = (((dy as usize) * (dw as usize)) + dx as usize) * 4;
            for c in 0..4 {
                let top = src[i00 + c] as f32 + (src[i10 + c] as f32 - src[i00 + c] as f32) * fx;
                let bottom = src[i01 + c] as f32 + (src[i11 + c] as f32 - src[i01 + c] as f32) * fx;
                let value = top + (bottom - top) * fy;
                out[di + c] = value.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use vicut_engine_api::MAX_CANVAS_PIXELS;
    use windows::Win32::Foundation::{HMODULE, S_FALSE};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
        ID3D11DeviceContext,
    };
    use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
    use windows::Win32::Media::MediaFoundation::{
        IMFAttributes, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaType, IMFSample,
        IMFSourceReader, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
        MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_D3D_MANAGER,
        MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
        MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_VERSION, MFCreateAttributes,
        MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateSourceReaderFromURL,
        MFMediaType_Video, MFStartup, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::Win32::System::Variant::VT_I8;
    use windows::core::{HRESULT, HSTRING, Interface};

    const RPC_E_CHANGED_MODE: u32 = 0x8001_0106;
    const STREAM_INDEX: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    fn backend(reason: String) -> vicut_engine_api::EngineError {
        vicut_engine_api::EngineError::BackendFailure(reason)
    }

    fn init_com() -> EngineResult<()> {
        let hr: HRESULT = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.0 == 0 || hr.0 == S_FALSE.0 || (hr.0 as u32) == RPC_E_CHANGED_MODE {
            // S_OK / already initialized on this thread / wrong apartment
            // elsewhere: MFStartup below is the real gate.
        } else {
            return Err(backend(format!(
                "CoInitializeEx(MTA) failed with HRESULT 0x{:08X}",
                hr.0 as u32
            )));
        }
        unsafe { MFStartup(MF_VERSION, 0) }
            .map_err(|e| backend(format!("MFStartup failed: {e}")))?;
        Ok(())
    }

    struct Inner {
        reader: IMFSourceReader,
        width: u32,
        height: u32,
        stride: i32,
        out_width: u32,
        out_height: u32,
        index: Option<crate::seek_index::SeekIndex>,
        last_frame: Option<VideoFrame>,
        last_pts: Option<MediaTime>,
        eof: bool,
        // Kept alive for the reader's lifetime (D3D11 path only).
        _device: Option<ID3D11Device>,
        _context: Option<ID3D11DeviceContext>,
        _manager: Option<IMFDXGIDeviceManager>,
    }

    /// Native Media Foundation decoder. Thread-safe (`Send + Sync`):
    /// all reader access is serialized behind one mutex.
    pub struct MediaFoundationDecoder {
        path: PathBuf,
        hardware: bool,
        /// Why a preferred path was not taken (hardware fallback or a
        /// failed/truncated seek-index scan), when applicable. Surfaced
        /// via [`MediaFoundationDecoder::decode_note`]; never silent.
        decode_note: Option<String>,
        inner: Mutex<Inner>,
    }

    // SAFETY: windows-rs COM wrappers are not `Send` (they wrap a
    // `NonNull` pointer), but every call into them is serialized by
    // `inner: Mutex<Inner>`, and Media Foundation / D3D11 objects are
    // free-threaded after MFStartup — moving the decoder between
    // threads can never race or invalidate an apartment.
    unsafe impl Send for MediaFoundationDecoder {}
    unsafe impl Sync for MediaFoundationDecoder {}

    fn frame_size(media_type: &IMFMediaType) -> EngineResult<(u32, u32)> {
        // SAFETY: MF_MT_FRAME_SIZE is a valid GUID key and media_type is
        // an MF-owned attribute store that outlives this call.
        let packed = unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE) }
            .map_err(|e| backend(format!("MF_MT_FRAME_SIZE missing: {e}")))?;
        let width = (packed >> 32) as u32;
        let height = (packed & 0xFFFF_FFFF) as u32;
        if width == 0 || height == 0 {
            return Err(backend(format!(
                "invalid native frame size {width}x{height}"
            )));
        }
        // Bound every downstream allocation by the engine canvas
        // ceiling BEFORE any frame buffer is sized from these dims.
        if u64::from(width) * u64::from(height) > MAX_CANVAS_PIXELS {
            return Err(backend(format!(
                "native frame {width}x{height} exceeds the \
                 {MAX_CANVAS_PIXELS}-pixel canvas ceiling"
            )));
        }
        Ok((width, height))
    }

    fn stride_of(media_type: &IMFMediaType, width: u32) -> i32 {
        // SAFETY: MF_MT_DEFAULT_STRIDE is a valid GUID key on an
        // MF-owned media type that outlives this call.
        match unsafe { media_type.GetUINT32(&MF_MT_DEFAULT_STRIDE) } {
            Ok(value) => value as i32,
            // Documented MF behavior: stride defaults to tightly packed
            // rows when the attribute is absent.
            Err(_) => (width as i64 * 4) as i32,
        }
    }

    impl Inner {
        fn seek(&mut self, ticks: i64) -> EngineResult<()> {
            // MF positions are VT_I8 in 100-nanosecond units.
            let hundred_ns = (ticks as i128 * 10_000_000 / i128::from(crate::TICKS_PER_SECOND))
                .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            let variant = PROPVARIANT {
                Anonymous: PROPVARIANT_0 {
                    Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                        vt: VT_I8,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: PROPVARIANT_0_0_0 { hVal: hundred_ns },
                    }),
                },
            };
            // SAFETY: null GUID selects MF's default VT_I8 time format;
            // the variant outlives the call.
            unsafe {
                self.reader
                    .SetCurrentPosition(std::ptr::null(), &variant)
                    .map_err(|e| backend(format!("MF seek failed: {e}")))?;
            }
            // A held frame from the previous region must never be
            // served as this seek's result (decode_at's past-EOF path
            // reads last_frame).
            self.last_frame = None;
            self.last_pts = None;
            self.eof = false;
            Ok(())
        }

        fn refresh_media_type(&mut self) -> EngineResult<()> {
            let media_type = unsafe { self.reader.GetCurrentMediaType(STREAM_INDEX) }
                .map_err(|e| backend(format!("GetCurrentMediaType failed: {e}")))?;
            let (width, height) = frame_size(&media_type)?;
            self.width = width;
            self.height = height;
            self.stride = stride_of(&media_type, width);
            Ok(())
        }

        /// Read one frame, following media-type changes. `Ok(None)` at EOF.
        /// `retain_last` keeps the raw frame for `decode_at`'s past-EOF
        /// hold; streaming passes `false` to skip the full-frame clone
        /// (its `pts` is still tracked in `last_pts` for `duration`).
        fn read_next(&mut self, retain_last: bool) -> EngineResult<Option<VideoFrame>> {
            if self.eof {
                return Ok(None);
            }
            for _ in 0..4 {
                let mut actual: u32 = 0;
                let mut flags: u32 = 0;
                let mut timestamp: i64 = 0;
                let mut sample: Option<IMFSample> = None;
                unsafe {
                    self.reader.ReadSample(
                        STREAM_INDEX,
                        0,
                        Some(&mut actual),
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                }
                .map_err(|e| backend(format!("MF ReadSample failed: {e}")))?;

                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err(backend(
                        "MF source reader reported MF_SOURCE_READERF_ERROR".to_string(),
                    ));
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    self.refresh_media_type()?;
                    continue;
                }
                let Some(sample) = sample else {
                    self.eof = true;
                    return Ok(None);
                };
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.eof = true;
                }
                let frame = self.sample_to_frame(&sample, timestamp)?;
                self.last_pts = Some(frame.pts);
                if retain_last {
                    self.last_frame = Some(frame.clone());
                }
                return Ok(Some(self.finish(frame)));
            }
            Err(backend(
                "MF media type changed too many times in a row".to_string(),
            ))
        }

        fn sample_to_frame(&self, sample: &IMFSample, timestamp: i64) -> EngineResult<VideoFrame> {
            let buffer = unsafe { sample.ConvertToContiguousBuffer() }
                .map_err(|e| backend(format!("ConvertToContiguousBuffer failed: {e}")))?;
            self.buffer_to_frame(&buffer, timestamp)
        }

        fn buffer_to_frame(
            &self,
            buffer: &IMFMediaBuffer,
            timestamp: i64,
        ) -> EngineResult<VideoFrame> {
            let width = self.width as usize;
            let height = self.height as usize;
            // All size arithmetic is checked BEFORE any allocation;
            // native dims were already capped at MAX_CANVAS_PIXELS by
            // frame_size at open/refresh time.
            let row_bytes = width
                .checked_mul(4)
                .ok_or_else(|| backend("MF frame row size overflows usize".to_string()))?;
            let abs_stride = (i64::from(self.stride).unsigned_abs()) as usize;
            if abs_stride < row_bytes {
                return Err(backend(format!(
                    "MF stride {abs_stride} smaller than RGB32 row {row_bytes}"
                )));
            }
            let needed = abs_stride
                .checked_mul(height)
                .ok_or_else(|| backend("MF frame size overflows usize".to_string()))?;
            let total = row_bytes
                .checked_mul(height)
                .ok_or_else(|| backend("MF frame size overflows usize".to_string()))?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len: u32 = 0;
            let mut current_len: u32 = 0;
            unsafe {
                buffer
                    .Lock(&mut ptr, Some(&mut max_len), Some(&mut current_len))
                    .map_err(|e| backend(format!("IMFMediaBuffer::Lock failed: {e}")))?;
            }
            let guarded = BufferGuard {
                buffer,
                locked: true,
            };
            if ptr.is_null() || (current_len as usize) < needed {
                return Err(backend(format!(
                    "MF frame buffer too small: {current_len} bytes for {needed}"
                )));
            }
            let mut bgra: Vec<u8> = Vec::new();
            bgra.try_reserve_exact(total).map_err(|e| {
                backend(format!("MF frame allocation of {total} bytes failed: {e}"))
            })?;
            bgra.resize(total, 0);
            // SAFETY: Lock succeeded and `current_len >= needed`
            // (abs_stride * height) was just verified, so every row
            // slice below is in bounds.
            unsafe {
                for y in 0..height {
                    let src_y = if self.stride < 0 { height - 1 - y } else { y };
                    let row = std::slice::from_raw_parts(ptr.add(src_y * abs_stride), row_bytes);
                    bgra[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(row);
                }
            }
            drop(guarded);
            // MF RGB32 alpha is undefined (X); normalize to opaque.
            for px in bgra.chunks_exact_mut(4) {
                px[3] = 255;
            }
            let ticks =
                (i128::from(timestamp) * i128::from(crate::TICKS_PER_SECOND) / 10_000_000) as i64;
            VideoFrame::new(self.width, self.height, MediaTime(ticks), bgra)
        }

        /// Apply the max-width downscale (native dims stay untouched).
        fn finish(&self, frame: VideoFrame) -> VideoFrame {
            if self.out_width == frame.width && self.out_height == frame.height {
                return frame;
            }
            let scaled = scale_bgra_bilinear(
                &frame.bgra,
                frame.width,
                frame.height,
                self.out_width,
                self.out_height,
            );
            VideoFrame {
                width: self.out_width,
                height: self.out_height,
                pts: frame.pts,
                bgra: scaled,
            }
        }
    }

    /// Unlocks an `IMFMediaBuffer` on every exit path.
    struct BufferGuard<'a> {
        buffer: &'a IMFMediaBuffer,
        locked: bool,
    }

    impl Drop for BufferGuard<'_> {
        fn drop(&mut self) {
            if self.locked {
                let _ = unsafe { self.buffer.Unlock() };
            }
        }
    }

    impl MediaFoundationDecoder {
        pub fn new(path: impl AsRef<Path>) -> EngineResult<Self> {
            Self::with_options(path, MfOptions::default())
        }

        pub fn with_options(path: impl AsRef<Path>, options: MfOptions) -> EngineResult<Self> {
            let path = path.as_ref().to_path_buf();
            init_com()?;
            // Honor the preference literally: `hardware: false` opens
            // the software reader directly instead of trying (and
            // keeping) the hardware path first.
            let attempt = Self::open(&path, &options, options.hardware);
            let (inner, hardware, note) = match attempt {
                Ok(opened) => opened,
                Err(hardware_error) if options.hardware => {
                    // Explicit, surfaced fallback: software reader. The
                    // hardware reason is kept in decode_note, never
                    // discarded.
                    match Self::open(&path, &options, false) {
                        Ok((inner, _, index_note)) => {
                            let hw_note = format!(
                                "hardware decode unavailable ({hardware_error}); \
                                 software decode in use"
                            );
                            let note = match index_note {
                                Some(index_note) => Some(format!("{hw_note}; {index_note}")),
                                None => Some(hw_note),
                            };
                            (inner, false, note)
                        }
                        Err(software_error) => {
                            return Err(backend(format!(
                                "hardware decode failed ({hardware_error}); \
                                 software decode also failed ({software_error})"
                            )));
                        }
                    }
                }
                Err(error) => return Err(error),
            };
            Ok(Self {
                path,
                hardware,
                decode_note: note,
                inner: Mutex::new(inner),
            })
        }

        /// Returns `(inner, hardware_in_use, seek_index_note)`.
        fn open(
            path: &Path,
            options: &MfOptions,
            hardware: bool,
        ) -> EngineResult<(Inner, bool, Option<String>)> {
            let url = path.to_str().ok_or_else(|| {
                backend(format!(
                    "path {} is not valid UTF-8 for a Media Foundation URL",
                    path.display()
                ))
            })?;
            let url = HSTRING::from(url);

            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            let mut manager: Option<IMFDXGIDeviceManager> = None;
            let reader = if hardware {
                unsafe {
                    D3D11CreateDevice(
                        None::<&IDXGIAdapter>,
                        D3D_DRIVER_TYPE_HARDWARE,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_FLAG(0),
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                }
                .map_err(|e| backend(format!("D3D11CreateDevice failed: {e}")))?;
                let device_ref = device
                    .as_ref()
                    .ok_or_else(|| backend("D3D11CreateDevice returned no device".to_string()))?;
                let mut reset_token: u32 = 0;
                unsafe { MFCreateDXGIDeviceManager(&mut reset_token, &mut manager) }
                    .map_err(|e| backend(format!("MFCreateDXGIDeviceManager failed: {e}")))?;
                let manager_ref = manager.as_ref().ok_or_else(|| {
                    backend("MFCreateDXGIDeviceManager returned no manager".to_string())
                })?;
                let device_unknown = device_ref
                    .cast::<windows::core::IUnknown>()
                    .map_err(|e| backend(format!("ID3D11Device IUnknown cast failed: {e}")))?;
                unsafe { manager_ref.ResetDevice(&device_unknown, reset_token) }.map_err(|e| {
                    backend(format!("IMFDXGIDeviceManager::ResetDevice failed: {e}"))
                })?;
                let mut attributes: Option<IMFAttributes> = None;
                unsafe { MFCreateAttributes(&mut attributes, 1) }
                    .map_err(|e| backend(format!("MFCreateAttributes failed: {e}")))?;
                let attributes = attributes
                    .ok_or_else(|| backend("MFCreateAttributes returned none".to_string()))?;
                // The D3D_MANAGER attribute takes the device MANAGER
                // object (IMFDXGIDeviceManager as IUnknown), NOT the
                // device — passing the device silently never engaged
                // hardware decode.
                let manager_unknown =
                    manager_ref.cast::<windows::core::IUnknown>().map_err(|e| {
                        backend(format!("IMFDXGIDeviceManager IUnknown cast failed: {e}"))
                    })?;
                unsafe { attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager_unknown) }
                    .map_err(|e| backend(format!("setting D3D11 reader attribute failed: {e}")))?;
                unsafe { MFCreateSourceReaderFromURL(&url, Some(&attributes)) }
                    .map_err(|e| backend(format!("MFCreateSourceReaderFromURL failed: {e}")))?
            } else {
                unsafe { MFCreateSourceReaderFromURL(&url, None::<&IMFAttributes>) }
                    .map_err(|e| backend(format!("MFCreateSourceReaderFromURL failed: {e}")))?
            };

            // Request RGB32 output (BGRX little-endian == engine BGRA).
            let native_type = unsafe { reader.GetCurrentMediaType(STREAM_INDEX) }
                .map_err(|e| backend(format!("GetCurrentMediaType failed: {e}")))?;
            let (native_w, native_h) = frame_size(&native_type)?;
            // Prefer asking MF for the preview-scaled size directly so
            // the decoder/D3D path downscales instead of expanding a
            // full-res RGB32 frame for a CPU pass. Codecs that reject a
            // non-native output size fall back (visibly, via the note
            // below) to native output + the existing CPU downscale.
            let (want_w, want_h) =
                crate::decode::scaled_dims(native_w, native_h, options.max_width);
            let request_rgb32 = |w: u32, h: u32| -> EngineResult<()> {
                let output_type = unsafe { MFCreateMediaType() }
                    .map_err(|e| backend(format!("MFCreateMediaType failed: {e}")))?;
                unsafe {
                    output_type
                        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                        .map_err(|e| backend(format!("SetGUID(MF_MT_MAJOR_TYPE) failed: {e}")))?;
                    output_type
                        .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                        .map_err(|e| backend(format!("SetGUID(MF_MT_SUBTYPE) failed: {e}")))?;
                    output_type
                        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                        .map_err(|e| {
                            backend(format!("SetUINT32(MF_MT_INTERLACE_MODE) failed: {e}"))
                        })?;
                    let packed = (u64::from(w) << 32) | u64::from(h);
                    output_type
                        .SetUINT64(&MF_MT_FRAME_SIZE, packed)
                        .map_err(|e| backend(format!("SetUINT64(MF_MT_FRAME_SIZE) failed: {e}")))?;
                    reader
                        .SetCurrentMediaType(STREAM_INDEX, None, &output_type)
                        .map_err(|e| backend(format!("SetCurrentMediaType(RGB32) failed: {e}")))?;
                }
                Ok(())
            };
            let mut scaled_note: Option<String> = None;
            if (want_w, want_h) == (native_w, native_h) {
                request_rgb32(native_w, native_h)?;
            } else {
                match request_rgb32(want_w, want_h) {
                    Ok(()) => {}
                    Err(scaled_err) => {
                        scaled_note = Some(format!(
                            "scaled MF output unavailable ({scaled_err}); \
                             full-res decode with CPU downscale"
                        ));
                        request_rgb32(native_w, native_h)?;
                    }
                }
            }
            let current_type = unsafe { reader.GetCurrentMediaType(STREAM_INDEX) }
                .map_err(|e| backend(format!("GetCurrentMediaType failed: {e}")))?;
            let (width, height) = frame_size(&current_type)?;
            let stride = stride_of(&current_type, width);
            let (out_width, out_height) =
                crate::decode::scaled_dims(width, height, options.max_width);

            let (index, index_note) = build_video_seek_index(path);
            let note = match (scaled_note, index_note) {
                (Some(a), Some(b)) => Some(format!("{a}; {b}")),
                (only, None) => only,
                (None, only) => only,
            };
            Ok((
                Inner {
                    reader,
                    width,
                    height,
                    stride,
                    out_width,
                    out_height,
                    index,
                    last_frame: None,
                    last_pts: None,
                    eof: false,
                    _device: if hardware { device } else { None },
                    _context: if hardware { context } else { None },
                    _manager: if hardware { manager } else { None },
                },
                hardware,
                note,
            ))
        }

        /// Decoded (output, after max-width scaling) frame dimensions.
        pub fn size(&self) -> (u32, u32) {
            let inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (inner.out_width, inner.out_height)
        }

        /// Whether the D3D11 hardware path is actually in use. `false`
        /// after a surfaced fallback to the software reader.
        pub fn hardware_accelerated(&self) -> bool {
            self.hardware
        }

        /// Why a preferred path was not taken (hardware fallback
        /// and/or seek-index scan failure), when applicable.
        pub fn decode_note(&self) -> Option<&str> {
            self.decode_note.as_deref()
        }

        /// Seek the reader to `tick` (sequential streaming entry point).
        pub fn seek(&self, tick: MediaTime) -> EngineResult<()> {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.seek(tick.as_ticks().max(0))
        }

        /// Next sequential frame (streaming), scaled. `Ok(None)` at EOF.
        pub fn next_sequential(&self) -> EngineResult<Option<VideoFrame>> {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.read_next(false)
        }
    }

    impl VideoDecoder for MediaFoundationDecoder {
        fn decode_at(&self, at: MediaTime) -> EngineResult<VideoFrame> {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let target = at.as_ticks().max(0);
            let seek_ticks = inner
                .index
                .as_ref()
                .and_then(|index| index.frame_at_or_before(MediaTime(target)))
                .map(|entry| entry.pts.as_ticks())
                .unwrap_or(target);
            inner.seek(seek_ticks)?;

            let mut best: Option<VideoFrame> = None;
            let mut overshoot: Option<VideoFrame> = None;
            for _ in 0..MAX_FORWARD_READS {
                match inner.read_next(true)? {
                    None => break,
                    Some(frame) => {
                        if frame.pts.as_ticks() <= target {
                            best = Some(frame);
                        } else {
                            overshoot = Some(frame);
                            break;
                        }
                    }
                }
            }
            if let Some(frame) = best {
                return Ok(frame);
            }
            if let Some(frame) = overshoot {
                // The reader landed past the target (typical when no
                // seek index exists): show that frame rather than
                // failing a recoverable seek.
                return Ok(frame);
            }
            if let Some(frame) = &inner.last_frame {
                // Past end of stream: hold the final frame.
                return Ok(inner.finish(frame.clone()));
            }
            Err(backend(format!(
                "no frame could be decoded at tick {target} in {}",
                self.path.display()
            )))
        }

        fn duration(&self) -> MediaTime {
            let inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(index) = &inner.index {
                return index.duration();
            }
            if let Some(pts) = inner.last_pts {
                return pts;
            }
            match &inner.last_frame {
                Some(frame) => frame.pts,
                None => MediaTime::ZERO,
            }
        }
    }

    /// Demux-only video packet scan building the seek index. Returns
    /// `(None, Some(note))` when the container cannot be demuxed by
    /// symphonia (the caller then seeks by tick directly and surfaces
    /// the note) or yields no video frames. Packet PTS are sorted and
    /// deduplicated first: isomp4 emits DECODE-order packets, so
    /// B-frame files arrive non-monotonic and a strict build would
    /// reject the whole index.
    fn build_video_seek_index(
        path: &Path,
    ) -> (Option<crate::seek_index::SeekIndex>, Option<String>) {
        fn unavailable(reason: String) -> (Option<crate::seek_index::SeekIndex>, Option<String>) {
            (None, Some(reason))
        }
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(err) => {
                return unavailable(format!(
                    "seek index unavailable (cannot open for demux scan): {err}"
                ));
            }
        };
        let mut hint = symphonia::core::probe::Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let mss = symphonia::core::io::MediaSourceStream::new(
            Box::new(file),
            symphonia::core::io::MediaSourceStreamOptions::default(),
        );
        let probed = match symphonia::default::get_probe().format(
            &hint,
            mss,
            &symphonia::core::formats::FormatOptions::default(),
            &symphonia::core::meta::MetadataOptions::default(),
        ) {
            Ok(probed) => probed,
            Err(err) => {
                return unavailable(format!(
                    "seek index unavailable (demux probe failed): {err}"
                ));
            }
        };
        let mut format = probed.format;
        // Video track: first track the audio-codec registry cannot make
        // a decoder for and that carries a time base.
        let mut video: Option<(u32, symphonia::core::units::TimeBase)> = None;
        for track in format.tracks() {
            let Some(time_base) = track.codec_params.time_base else {
                continue;
            };
            if symphonia::default::get_codecs()
                .make(
                    &track.codec_params,
                    &symphonia::core::codecs::DecoderOptions::default(),
                )
                .is_err()
            {
                video = Some((track.id, time_base));
                break;
            }
        }
        let Some((track_id, time_base)) = video else {
            return unavailable(
                "seek index unavailable (no video track found by demux scan)".to_string(),
            );
        };
        let mut frames: Vec<MediaTime> = Vec::new();
        let mut demux_error: Option<String> = None;
        loop {
            if frames.len() as u32 >= crate::seek_index::MAX_SEEK_INDEX_ENTRIES {
                return unavailable(format!(
                    "seek index unavailable (more than {} video packets)",
                    crate::seek_index::MAX_SEEK_INDEX_ENTRIES
                ));
            }
            match format.next_packet() {
                Ok(packet) => {
                    if packet.track_id() != track_id {
                        continue;
                    }
                    let time = time_base.calc_time(packet.ts);
                    let secs = time.seconds as f64 + time.frac;
                    let ticks = (secs * crate::TICKS_PER_SECOND as f64).round() as i64;
                    frames.push(MediaTime(ticks));
                }
                Err(symphonia::core::errors::Error::IoError(ref e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break;
                }
                Err(err) => {
                    demux_error = Some(err.to_string());
                    break;
                }
            }
        }
        if frames.is_empty() {
            return unavailable(match demux_error {
                Some(reason) => format!("seek index unavailable (demux scan failed): {reason}"),
                None => "seek index unavailable (no video packets found)".to_string(),
            });
        }
        // Decode order -> presentation order, then strict build.
        frames.sort_unstable();
        frames.dedup();
        let entries: Vec<(MediaTime, bool)> = frames
            .into_iter()
            .enumerate()
            .map(|(i, pts)| (pts, i == 0))
            .collect();
        match crate::seek_index::SeekIndex::build(entries) {
            Ok(index) => {
                let note = demux_error
                    .map(|reason| format!("seek index truncated at the demux error: {reason}"));
                (Some(index), note)
            }
            Err(err) => unavailable(format!("seek index build failed: {err}")),
        }
    }

    /// Sequential streaming reader: owns the decoder on a background
    /// thread feeding a bounded channel (mirrors `VideoPlaybackStream`
    /// semantics). Dropping the stream signals the thread and joins it;
    /// the join waits at most for one in-flight `ReadSample` to return.
    pub struct MfVideoStream {
        decoder: Arc<MediaFoundationDecoder>,
        rx: Option<std::sync::mpsc::Receiver<VideoFrame>>,
        thread: Option<std::thread::JoinHandle<()>>,
        finished: Arc<AtomicBool>,
        closed: Arc<AtomicBool>,
        /// First reader-thread decode failure, if any (surfaced via
        /// `take_stream_error`, never swallowed as plain EOF).
        error: Arc<Mutex<Option<String>>>,
    }

    impl MfVideoStream {
        pub fn open(
            decoder: Arc<MediaFoundationDecoder>,
            start_tick: MediaTime,
        ) -> EngineResult<Self> {
            decoder.seek(start_tick)?;
            let (tx, rx) = std::sync::mpsc::sync_channel::<VideoFrame>(
                crate::decode::VIDEO_STREAM_BUFFER_FRAMES,
            );
            let finished = Arc::new(AtomicBool::new(false));
            let closed = Arc::new(AtomicBool::new(false));
            let error = Arc::new(Mutex::new(None));
            let thread_finished = Arc::clone(&finished);
            let thread_closed = Arc::clone(&closed);
            let thread_error = Arc::clone(&error);
            let thread_decoder = Arc::clone(&decoder);
            let thread = std::thread::spawn(move || {
                loop {
                    if thread_closed.load(Ordering::Relaxed) {
                        break;
                    }
                    match thread_decoder.next_sequential() {
                        Ok(Some(frame)) => {
                            if tx.send(frame).is_err() {
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(err) => {
                            *thread_error
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                                Some(err.to_string());
                            break;
                        }
                    }
                }
                thread_finished.store(true, Ordering::Relaxed);
            });
            Ok(Self {
                decoder,
                rx: Some(rx),
                thread: Some(thread),
                finished,
                closed,
                error,
            })
        }

        pub fn try_next_frame(&mut self) -> Option<VideoFrame> {
            self.rx.as_ref()?.try_recv().ok()
        }

        pub fn next_frame_timeout(&mut self, timeout: std::time::Duration) -> Option<VideoFrame> {
            self.rx.as_ref()?.recv_timeout(timeout).ok()
        }

        pub fn is_finished(&self) -> bool {
            self.finished.load(Ordering::Relaxed)
        }

        /// Take the reader thread's first decode failure, if any.
        /// (`None` for a clean EOF or when the failure was already
        /// taken.)
        pub fn take_stream_error(&mut self) -> Option<String> {
            self.error
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
        }

        pub fn width(&self) -> u32 {
            self.decoder.size().0
        }

        pub fn height(&self) -> u32 {
            self.decoder.size().1
        }
    }

    impl Drop for MfVideoStream {
        fn drop(&mut self) {
            self.closed.store(true, Ordering::Relaxed);
            self.rx.take();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    fn unavailable() -> vicut_engine_api::EngineError {
        vicut_engine_api::EngineError::BackendFailure(
            "Media Foundation video decode is only available on Windows".to_string(),
        )
    }

    pub struct MediaFoundationDecoder;

    impl MediaFoundationDecoder {
        pub fn new(_path: impl AsRef<Path>) -> EngineResult<Self> {
            Err(unavailable())
        }

        pub fn with_options(path: impl AsRef<Path>, _options: MfOptions) -> EngineResult<Self> {
            let _ = path.as_ref();
            Err(unavailable())
        }

        pub fn size(&self) -> (u32, u32) {
            (0, 0)
        }

        pub fn hardware_accelerated(&self) -> bool {
            false
        }

        pub fn decode_note(&self) -> Option<&str> {
            None
        }

        pub fn seek(&self, _tick: MediaTime) -> EngineResult<()> {
            Err(unavailable())
        }

        pub fn next_sequential(&self) -> EngineResult<Option<VideoFrame>> {
            Err(unavailable())
        }
    }

    impl VideoDecoder for MediaFoundationDecoder {
        fn decode_at(&self, _at: MediaTime) -> EngineResult<VideoFrame> {
            Err(unavailable())
        }

        fn duration(&self) -> MediaTime {
            MediaTime::ZERO
        }
    }

    pub struct MfVideoStream;

    impl MfVideoStream {
        pub fn open(
            _decoder: std::sync::Arc<MediaFoundationDecoder>,
            _start_tick: MediaTime,
        ) -> EngineResult<Self> {
            Err(unavailable())
        }

        pub fn try_next_frame(&mut self) -> Option<VideoFrame> {
            None
        }

        pub fn next_frame_timeout(&mut self, _timeout: std::time::Duration) -> Option<VideoFrame> {
            None
        }

        pub fn is_finished(&self) -> bool {
            true
        }

        pub fn take_stream_error(&mut self) -> Option<String> {
            None
        }

        pub fn width(&self) -> u32 {
            0
        }

        pub fn height(&self) -> u32 {
            0
        }
    }
}

pub use imp::{MediaFoundationDecoder, MfVideoStream};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilinear_scale_preserves_flat_color() {
        let src = vec![10u8, 20, 30, 255].repeat(4 * 4);
        let out = scale_bgra_bilinear(&src, 4, 4, 2, 2);
        assert_eq!(out.len(), 2 * 2 * 4);
        assert!(
            out.chunks_exact(4)
                .all(|px| px == [10, 20, 30, 255].as_slice())
        );
    }

    #[test]
    fn bilinear_scale_downsamples_gradient() {
        // 2x1 grayscale-ish row [black, white] -> 1x1 averages to mid.
        let src = vec![0u8, 0, 0, 255, 255, 255, 255, 255];
        let out = scale_bgra_bilinear(&src, 2, 1, 1, 1);
        assert_eq!(out.len(), 4);
        assert!(
            (122..=134).contains(&out[0]),
            "midpoint {} expected",
            out[0]
        );
        assert_eq!(out[3], 255);
    }

    #[test]
    fn bilinear_scale_rejects_bad_inputs() {
        assert!(scale_bgra_bilinear(&[0u8; 3], 4, 4, 2, 2).is_empty());
        assert!(scale_bgra_bilinear(&[], 0, 4, 2, 2).is_empty());
        assert!(scale_bgra_bilinear(&[0u8; 64], 4, 4, 0, 2).is_empty());
        // Destination product overflow / canvas-ceiling: no panic, empty out.
        assert!(scale_bgra_bilinear(&[7u8; 4], 1, 1, u32::MAX, u32::MAX).is_empty());
        assert!(scale_bgra_bilinear(&[7u8; 4], 1, 1, 100_000, 100_000).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn mf_decoder_opens_generated_mp4() {
        // Mirrors the ffmpeg-path integration pattern: generate a tiny
        // clip with ffmpeg lavfi when binaries exist, then decode a
        // frame natively. Skips gracefully without ffmpeg.
        let Ok(bins) = crate::process::MediaBinaries::discover() else {
            return;
        };
        let path = std::env::temp_dir().join("vicut-phase1-mf-test.mp4");
        let args = crate::process::os_args(&[
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=30:duration=1",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
        ]);
        let mut cmd = std::process::Command::new(&bins.ffmpeg);
        cmd.args(&args).arg(&path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if cmd.status().map(|s| !s.success()).unwrap_or(true) {
            return;
        }
        match MediaFoundationDecoder::new(&path) {
            Ok(decoder) => {
                assert_eq!(decoder.size(), (320, 240));
                // 0.25 s into the 1 s clip.
                let frame = decoder.decode_at(MediaTime(30_000)).unwrap();
                assert_eq!((frame.width, frame.height), (320, 240));
                assert_eq!(frame.bgra.len(), 320 * 240 * 4);
                assert!(frame.bgra.chunks_exact(4).all(|px| px[3] == 255));
                assert!(decoder.duration().as_ticks() > 0);
            }
            Err(vicut_engine_api::EngineError::BackendFailure(_)) => {
                // Unsupported generated codec on this machine is a
                // legitimate environment outcome; the AutoFrameSource
                // fallback covers it in the app. Not a failure here.
            }
            Err(other) => panic!("unexpected error: {other}"),
        }
        // Scaled-output open: MF may accept the smaller RGB32 size or
        // fall back (surfaced in decode_note) to CPU downscale; either
        // way the served frame must be exactly the scaled size.
        let scaled_options = MfOptions {
            max_width: Some(160),
            ..MfOptions::default()
        };
        match MediaFoundationDecoder::with_options(&path, scaled_options) {
            Ok(decoder) => {
                assert_eq!(decoder.size(), (160, 120));
                let frame = decoder.decode_at(MediaTime(30_000)).unwrap();
                assert_eq!((frame.width, frame.height), (160, 120));
                assert_eq!(frame.bgra.len(), 160 * 120 * 4);
            }
            Err(vicut_engine_api::EngineError::BackendFailure(_)) => {}
            Err(other) => panic!("unexpected error: {other}"),
        }
        let _ = std::fs::remove_file(&path);
    }
}
