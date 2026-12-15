use novadesk_media::codec::{CodecError, VideoFramePacket};
use novadesk_media::{convert_bgra_to_rgba, BoundedFrameQueue};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedRgbaFrame {
    pub width: u32,
    pub height: u32,
    pub pts_ms: u64,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub struct AndroidVideoDecoder {
    queue: BoundedFrameQueue,
    decoded_frames: u64,
    paused: bool,
    last_resolution: Option<(u32, u32)>,
}

impl Default for AndroidVideoDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl AndroidVideoDecoder {
    pub fn new() -> Self {
        Self {
            queue: BoundedFrameQueue::new(2),
            decoded_frames: 0,
            paused: false,
            last_resolution: None,
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn decoded_frames(&self) -> u64 {
        self.decoded_frames
    }

    pub fn buffered_bytes(&self) -> usize {
        self.queue.buffered_bytes()
    }

    pub fn last_resolution(&self) -> Option<(u32, u32)> {
        self.last_resolution
    }

    pub fn push_encoded_packet(
        &mut self,
        packet: &[u8],
    ) -> Result<Option<DecodedRgbaFrame>, CodecError> {
        if self.paused {
            return Ok(None);
        }
        let raw = VideoFramePacket::decode(packet)?;
        self.queue.push(raw);
        let Some(frame) = self.queue.pop() else {
            return Ok(None);
        };
        let mut rgba = vec![0u8; frame.data.len()];
        convert_bgra_to_rgba(&frame.data, &mut rgba);
        self.decoded_frames += 1;
        self.last_resolution = Some((frame.width, frame.height));
        Ok(Some(DecodedRgbaFrame {
            width: frame.width,
            height: frame.height,
            pts_ms: frame.pts_ms,
            rgba,
        }))
    }

    pub fn pause(&mut self) {
        self.paused = true;
        self.queue.clear();
    }

    pub fn stop(&mut self) {
        self.paused = true;
        self.queue.clear();
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }
}
