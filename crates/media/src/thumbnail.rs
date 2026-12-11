//! PNG thumbnails at a timestamp (browser bin + timeline strip).

use std::path::Path;

use crate::decode::scaled_dims;
use crate::error::MediaError;
use crate::probe::probe_media;
use crate::process::{MediaBinaries, os_args, push_path};
use crate::ticks_to_seconds;

const PNG_MAGIC: [u8; 4] = [0x89, b'P', b'N', b'G'];

/// Extract one PNG thumbnail at `tick`, downscaled to at most `max_width`
/// pixels wide (aspect ratio preserved, never upscaled). Returns the PNG
/// file bytes.
pub fn thumbnail_png(
    binaries: &MediaBinaries,
    path: &Path,
    tick: i64,
    max_width: u32,
) -> Result<Vec<u8>, MediaError> {
    let tick = tick.max(0);
    let fail = |reason: String| MediaError::Decode {
        path: path.to_path_buf(),
        tick,
        reason,
    };

    let info = probe_media(binaries, path)?;
    if !info.has_video {
        return Err(fail("media has no video stream".to_string()));
    }
    if info.width == 0 || info.height == 0 {
        return Err(fail("could not determine video dimensions".to_string()));
    }
    let (w, h) = scaled_dims(info.width, info.height, Some(max_width));

    let seconds = format!("{:.6}", ticks_to_seconds(tick));
    let filter = format!("scale={w}:{h}");
    let mut args = os_args(&["-v", "error", "-ss", &seconds, "-i"]);
    push_path(&mut args, path);
    args.extend(os_args(&[
        "-frames:v",
        "1",
        "-vf",
        &filter,
        "-f",
        "image2pipe",
        "-vcodec",
        "png",
        "pipe:1",
    ]));
    let bytes = binaries.ffmpeg_stdout(&args)?;
    if bytes.len() < PNG_MAGIC.len() || bytes[..4] != PNG_MAGIC {
        return Err(fail(format!(
            "ffmpeg produced {} bytes that are not a PNG (timestamp may be \
             past the end of the stream)",
            bytes.len()
        )));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TICKS_PER_SECOND;

    /// Integration: real thumbnail from a generated clip. Skipped when no
    /// ffmpeg is available on this machine.
    #[test]
    fn extracts_png_thumbnail_from_generated_clip() {
        let Some((binaries, path)) = crate::probe::tests::generated_fixture("thumb") else {
            return;
        };
        let png = thumbnail_png(&binaries, &path, TICKS_PER_SECOND / 2, 32).unwrap();
        assert!(png.len() > 8);
        assert_eq!(&png[..4], &PNG_MAGIC);
        let _ = std::fs::remove_file(&path);
    }
}
