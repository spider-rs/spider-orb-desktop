//! A live picture, decoded once and ready to paint.

use std::sync::Arc;

use gpui::{Image, ImageFormat, RenderImage, SvgRenderer};
use orb_core::{Frame, FrameFormat, SessionId};

/// The newest decoded picture of one session.
pub struct Picture {
    pub session: SessionId,
    /// The frame's number. A frame is decoded when this differs from the core's.
    pub seq: u64,
    /// The remote page's size in CSS pixels when the picture was taken.
    pub width: u32,
    pub height: u32,
    pub image: Arc<RenderImage>,
}

/// Decode a frame's bytes. This is the slow part, so it runs off the main thread,
/// once for each frame number. `None` when the bytes are not a picture.
pub fn decode(session: SessionId, frame: &Frame, renderer: SvgRenderer) -> Option<Picture> {
    let format = match frame.format {
        FrameFormat::Jpeg => ImageFormat::Jpeg,
        FrameFormat::Png => ImageFormat::Png,
    };
    let image = Image::from_bytes(format, frame.bytes.to_vec())
        .to_image_data(renderer)
        .ok()?;
    Some(Picture {
        session,
        seq: frame.seq,
        width: frame.width,
        height: frame.height,
        image,
    })
}
