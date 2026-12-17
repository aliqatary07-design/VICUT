//! Native Windows Media Foundation H.264 hardware-encoder discovery and
//! `IMFSinkWriter` MP4 muxer/encoder (Phase 6).

use std::path::Path;

use vicut_engine_api::{CanvasSize, EngineError, EngineResult, VideoFrame};

/// Vendor/backend classification for an available H.264 encoder MFT.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HardwareEncoderKind {
    Nvenc,
    Qsv,
    Amf,
    Software,
}

/// Honest capability descriptor for one discovered H.264 video encoder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncoderInfo {
    pub kind: HardwareEncoderKind,
    pub name: String,
    pub hardware: bool,
}

fn classify_encoder_name(name: &str) -> (HardwareEncoderKind, bool) {
    let lower = name.to_ascii_lowercase();
    if lower.contains("nvidia") || lower.contains("nvenc") {
        (HardwareEncoderKind::Nvenc, true)
    } else if lower.contains("intel") || lower.contains("quicksync") || lower.contains("qsv") {
        (HardwareEncoderKind::Qsv, true)
    } else if lower.contains("amd") || lower.contains("amf") || lower.contains("radeon") {
        (HardwareEncoderKind::Amf, true)
    } else {
        (HardwareEncoderKind::Software, false)
    }
}

/// Probe available H.264 video encoders on this machine via Media Foundation
/// `MFTEnumEx`. Returns an empty list on non-Windows hosts.
pub fn probe_h264_encoders() -> EngineResult<Vec<EncoderInfo>> {
    #[cfg(windows)]
    {
        win::probe_h264_encoders_win()
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

/// Native Media Foundation H.264/MP4 writer consuming BGRA [`VideoFrame`]s.
pub struct MfSinkWriterEncoder {
    #[cfg(windows)]
    inner: win::WinSinkWriter,
    #[cfg(not(windows))]
    _phantom: (),
}

impl MfSinkWriterEncoder {
    /// Create a new native MP4 writer at `output_path` for `canvas` at `fps`.
    pub fn create(
        output_path: &Path,
        canvas: CanvasSize,
        fps: u32,
        bitrate_bps: u32,
    ) -> EngineResult<Self> {
        canvas.validate()?;
        if fps == 0 {
            return Err(EngineError::InvalidArgument("fps must be > 0"));
        }
        if bitrate_bps == 0 {
            return Err(EngineError::InvalidArgument("bitrate_bps must be > 0"));
        }
        #[cfg(windows)]
        {
            let inner = win::WinSinkWriter::create(output_path, canvas, fps, bitrate_bps)?;
            Ok(Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = output_path;
            Err(EngineError::BackendFailure(
                "Media Foundation sink writer is only available on Windows".to_string(),
            ))
        }
    }

    /// Encode one BGRA [`VideoFrame`] at timeline `pts_100ns` with `dur_100ns`.
    pub fn write_frame(
        &mut self,
        frame: &VideoFrame,
        pts_100ns: i64,
        dur_100ns: i64,
    ) -> EngineResult<()> {
        #[cfg(windows)]
        {
            self.inner.write_frame(frame, pts_100ns, dur_100ns)
        }
        #[cfg(not(windows))]
        {
            let _ = (frame, pts_100ns, dur_100ns);
            Err(EngineError::BackendFailure(
                "Media Foundation sink writer is only available on Windows".to_string(),
            ))
        }
    }

    /// Finalize the MP4 container and flush all pending samples.
    pub fn finalize(self) -> EngineResult<()> {
        #[cfg(windows)]
        {
            self.inner.finalize()
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ptr;
    use windows::Win32::Foundation::S_FALSE;
    use windows::Win32::Media::MediaFoundation::{
        IMFActivate, IMFSample, IMFSinkWriter, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE,
        MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
        MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SINK_WRITER_DISABLE_THROTTLING, MF_VERSION,
        MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
        MFCreateSinkWriterFromURL, MFMediaType_Video, MFStartup, MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
        MFT_ENUM_FLAG_SYNCMFT, MFT_FRIENDLY_NAME_Attribute, MFT_REGISTER_TYPE_INFO, MFTEnumEx,
        MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
    use windows::core::{GUID, HRESULT, HSTRING, PWSTR};

    const RPC_E_CHANGED_MODE: u32 = 0x8001_0106;
    const E_MPEG4_PROFILE_H264_HIGH: u32 = 100;

    fn backend(msg: impl Into<String>) -> EngineError {
        EngineError::BackendFailure(msg.into())
    }

    fn init_mf() -> EngineResult<()> {
        let hr: HRESULT = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.0 != 0 && hr.0 != S_FALSE.0 && (hr.0 as u32) != RPC_E_CHANGED_MODE {
            return Err(backend(format!(
                "CoInitializeEx(MTA) failed with HRESULT 0x{:08X}",
                hr.0 as u32
            )));
        }
        unsafe { MFStartup(MF_VERSION, 0) }
            .map_err(|e| backend(format!("MFStartup failed: {e}")))?;
        Ok(())
    }

    fn pack_u64(hi: u32, lo: u32) -> u64 {
        ((hi as u64) << 32) | (lo as u64)
    }

    pub fn probe_h264_encoders_win() -> EngineResult<Vec<EncoderInfo>> {
        init_mf()?;
        let out_type = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let flags = MFT_ENUM_FLAG_HARDWARE
            | MFT_ENUM_FLAG_SYNCMFT
            | MFT_ENUM_FLAG_ASYNCMFT
            | MFT_ENUM_FLAG_SORTANDFILTER;

        let mut activates: *mut Option<IMFActivate> = ptr::null_mut();
        let mut count: u32 = 0;
        unsafe {
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                flags,
                None,
                Some(&out_type),
                &mut activates,
                &mut count,
            )
        }
        .map_err(|e| backend(format!("MFTEnumEx failed: {e}")))?;

        let mut results = Vec::new();
        if !activates.is_null() && count > 0 {
            let slice = unsafe { std::slice::from_raw_parts(activates, count as usize) };
            for act_opt in slice {
                if let Some(act) = act_opt {
                    let mut name_ptr = PWSTR::null();
                    let mut len: u32 = 0;
                    let hr = unsafe {
                        act.GetAllocatedString(
                            &MFT_FRIENDLY_NAME_Attribute,
                            &mut name_ptr,
                            &mut len,
                        )
                    };
                    if hr.is_ok() && !name_ptr.is_null() {
                        let name = unsafe { name_ptr.to_string() }
                            .unwrap_or_else(|_| "Unknown H.264 MFT".to_string());
                        unsafe { CoTaskMemFree(Some(name_ptr.0 as *const _)) };
                        let (kind, hardware) = classify_encoder_name(&name);
                        results.push(EncoderInfo {
                            kind,
                            name,
                            hardware,
                        });
                    }
                }
            }
            unsafe { CoTaskMemFree(Some(activates as *const _)) };
        }
        Ok(results)
    }

    pub struct WinSinkWriter {
        writer: IMFSinkWriter,
        stream_index: u32,
        canvas: CanvasSize,
    }

    impl WinSinkWriter {
        pub fn create(
            output_path: &Path,
            canvas: CanvasSize,
            fps: u32,
            bitrate_bps: u32,
        ) -> EngineResult<Self> {
            init_mf()?;
            let url = HSTRING::from(output_path.as_os_str());
            let mut attrs = None;
            unsafe { MFCreateAttributes(&mut attrs, 2) }
                .map_err(|e| backend(format!("MFCreateAttributes failed: {e}")))?;
            let attrs = attrs.ok_or_else(|| backend("MFCreateAttributes returned null"))?;
            let _ = unsafe { attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1) };
            let _ = unsafe { attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1) };

            let writer = unsafe { MFCreateSinkWriterFromURL(&url, None, &attrs) }
                .map_err(|e| backend(format!("MFCreateSinkWriterFromURL failed: {e}")))?;

            let out_type = unsafe { MFCreateMediaType() }
                .map_err(|e| backend(format!("MFCreateMediaType(out) failed: {e}")))?;
            unsafe {
                out_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|e| backend(format!("SetGUID(major out) failed: {e}")))?;
                out_type
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                    .map_err(|e| backend(format!("SetGUID(H264) failed: {e}")))?;
                out_type
                    .SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps)
                    .map_err(|e| backend(format!("SetUINT32(bitrate) failed: {e}")))?;
                out_type
                    .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                    .map_err(|e| backend(format!("SetUINT32(interlace) failed: {e}")))?;
                out_type
                    .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(canvas.width, canvas.height))
                    .map_err(|e| backend(format!("SetUINT64(frame_size) failed: {e}")))?;
                out_type
                    .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
                    .map_err(|e| backend(format!("SetUINT64(fps) failed: {e}")))?;
                // Optional profile hint; ignore if unsupported by MFT.
                let _ = out_type.SetUINT32(
                    &GUID::from_u128(0xad76a80b_2d5c_4e0b_b375_64e520137036),
                    E_MPEG4_PROFILE_H264_HIGH,
                );
            }
            let stream_index = unsafe { writer.AddStream(&out_type) }
                .map_err(|e| backend(format!("AddStream(H264) failed: {e}")))?;

            let in_type = unsafe { MFCreateMediaType() }
                .map_err(|e| backend(format!("MFCreateMediaType(in) failed: {e}")))?;
            unsafe {
                in_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|e| backend(format!("SetGUID(major in) failed: {e}")))?;
                in_type
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                    .map_err(|e| backend(format!("SetGUID(RGB32) failed: {e}")))?;
                in_type
                    .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                    .map_err(|e| backend(format!("SetUINT32(in interlace) failed: {e}")))?;
                in_type
                    .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(canvas.width, canvas.height))
                    .map_err(|e| backend(format!("SetUINT64(in size) failed: {e}")))?;
                in_type
                    .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
                    .map_err(|e| backend(format!("SetUINT64(in fps) failed: {e}")))?;
                writer
                    .SetInputMediaType(stream_index, &in_type, None)
                    .map_err(|e| backend(format!("SetInputMediaType failed: {e}")))?;
                writer
                    .BeginWriting()
                    .map_err(|e| backend(format!("BeginWriting failed: {e}")))?;
            }

            Ok(Self {
                writer,
                stream_index,
                canvas,
            })
        }

        pub fn write_frame(
            &mut self,
            frame: &VideoFrame,
            pts_100ns: i64,
            dur_100ns: i64,
        ) -> EngineResult<()> {
            if frame.width != self.canvas.width || frame.height != self.canvas.height {
                return Err(EngineError::InvalidArgument(
                    "video frame canvas does not match encoder canvas",
                ));
            }
            let byte_len = frame.bgra.len();
            let buf = unsafe { MFCreateMemoryBuffer(byte_len as u32) }
                .map_err(|e| backend(format!("MFCreateMemoryBuffer failed: {e}")))?;
            let mut ptr_buf: *mut u8 = ptr::null_mut();
            unsafe {
                buf.Lock(&mut ptr_buf, None, None)
                    .map_err(|e| backend(format!("IMFMediaBuffer::Lock failed: {e}")))?;
                ptr::copy_nonoverlapping(frame.bgra.as_ptr(), ptr_buf, byte_len);
                buf.Unlock()
                    .map_err(|e| backend(format!("IMFMediaBuffer::Unlock failed: {e}")))?;
                buf.SetCurrentLength(byte_len as u32)
                    .map_err(|e| backend(format!("SetCurrentLength failed: {e}")))?;
            }

            let sample: IMFSample = unsafe { MFCreateSample() }
                .map_err(|e| backend(format!("MFCreateSample failed: {e}")))?;
            unsafe {
                sample
                    .AddBuffer(&buf)
                    .map_err(|e| backend(format!("AddBuffer failed: {e}")))?;
                sample
                    .SetSampleTime(pts_100ns)
                    .map_err(|e| backend(format!("SetSampleTime failed: {e}")))?;
                sample
                    .SetSampleDuration(dur_100ns)
                    .map_err(|e| backend(format!("SetSampleDuration failed: {e}")))?;
                self.writer
                    .WriteSample(self.stream_index, &sample)
                    .map_err(|e| backend(format!("WriteSample failed: {e}")))?;
            }
            Ok(())
        }

        pub fn finalize(self) -> EngineResult<()> {
            unsafe { self.writer.Finalize() }
                .map_err(|e| backend(format!("IMFSinkWriter::Finalize failed: {e}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_hardware_and_software_encoders() {
        assert_eq!(
            classify_encoder_name("NVIDIA H.264 Encoder MFT"),
            (HardwareEncoderKind::Nvenc, true)
        );
        assert_eq!(
            classify_encoder_name("Intel® Quick Sync Video H.264 Encoder MFT"),
            (HardwareEncoderKind::Qsv, true)
        );
        assert_eq!(
            classify_encoder_name("AMD H.264 Hardware MFT Encoder"),
            (HardwareEncoderKind::Amf, true)
        );
        assert_eq!(
            classify_encoder_name("Microsoft H264 Video Encoder MFT"),
            (HardwareEncoderKind::Software, false)
        );
    }

    #[cfg(windows)]
    #[test]
    fn probes_at_least_one_h264_encoder_and_writes_mp4() {
        let encoders = probe_h264_encoders().expect("MFTEnumEx should succeed");
        assert!(!encoders.is_empty(), "expected at least software H.264 MFT");

        let dir = std::env::temp_dir().join("vicut_mf_enc_test");
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("native_test.mp4");
        let _ = std::fs::remove_file(&out);

        let canvas = CanvasSize::new(160, 120).unwrap();
        let mut enc =
            MfSinkWriterEncoder::create(&out, canvas, 30, 800_000).expect("SinkWriter should open");
        let bgra = vec![128_u8; canvas.byte_len().unwrap()];
        let frame = VideoFrame::new(160, 120, vicut_core::MediaTime::ZERO, bgra).unwrap();
        let dur_100ns = 10_000_000 / 30;
        for i in 0..10_i64 {
            enc.write_frame(&frame, i * dur_100ns, dur_100ns)
                .expect("write_frame should succeed");
        }
        enc.finalize().expect("finalize should succeed");
        let meta = std::fs::metadata(&out).expect("mp4 output should exist");
        assert!(meta.len() > 256, "mp4 too small: {}", meta.len());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
