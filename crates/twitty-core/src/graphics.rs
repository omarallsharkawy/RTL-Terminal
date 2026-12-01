//! Kitty Graphics Protocol (`APC: ESC _ G <params>;<base64> ESC \`) parser and bounded store.
//!
//! Pure safe Rust (`#![forbid(unsafe_code)]`) implementation supporting:
//! - Direct transmission (`t=d`), transmit-and-display (`a=T`), transmit (`a=t`), put (`a=p`),
//!   delete (`a=d`, targets `a/A/i/I/c/C`), and query (`a=q`).
//! - PNG (`f=100`), raw 32-bit RGBA (`f=32`), and raw 24-bit RGB (`f=24`) pixel formats.
//! - Multi-chunk transfers (`m=1` .. `m=0`), image IDs (`i=`), quiet responses (`q=1`/`q=2`),
//!   and scrollback-anchored viewport placements (`AbsLine`).
//! - Strict memory and dimension limits to prevent DoS from untrusted PTY output.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use crate::blocks::anchor::AbsLine;

/// Maximum raw APC payload bytes accepted for one Kitty graphics command (8 MiB).
pub const MAX_APC_PAYLOAD: usize = 8 << 20;
/// Maximum decoded image width or height in pixels.
pub const MAX_IMAGE_DIM: u32 = 4096;
/// Maximum decoded images cached per terminal pane.
pub const MAX_IMAGES_PER_PANE: usize = 64;
/// Maximum total decoded RGBA bytes cached per terminal pane (32 MiB).
pub const MAX_TOTAL_IMAGE_BYTES: usize = 32 << 20;
/// Maximum active placements tracked per pane.
pub const MAX_PLACEMENTS_PER_PANE: usize = 256;

/// Decoded RGBA8 image ready for GPU texture upload.
#[derive(Clone, Debug)]
pub struct TerminalImage {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// One placed instance of a [`TerminalImage`] anchored to an absolute scrollback line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagePlacement {
    pub image_id: u32,
    pub placement_id: u32,
    pub abs_line: AbsLine,
    pub col: usize,
    /// Requested width in terminal columns (`None` = natural pixel width).
    pub cols: Option<u32>,
    /// Requested height in terminal rows (`None` = natural pixel height).
    pub rows: Option<u32>,
    pub z_index: i32,
}

/// Viewport-resolved image placement ready for rendering in a pane.
#[derive(Clone, Debug)]
pub struct VisibleImage {
    pub image: TerminalImage,
    /// Viewport-relative row (can be negative when the top of the image scrolled above row 0).
    pub row: i64,
    pub col: usize,
    pub cols: Option<u32>,
    pub rows: Option<u32>,
    pub z_index: i32,
}

#[derive(Default)]
struct ChunkAccumulator {
    params: HashMap<String, String>,
    payload: Vec<u8>,
}

/// Per-pane Kitty Graphics Protocol state.
#[derive(Default)]
pub struct KittyGraphics {
    images: HashMap<u32, TerminalImage>,
    insertion_order: Vec<u32>,
    placements: Vec<ImagePlacement>,
    total_bytes: usize,
    next_auto_id: u32,
    pending_chunk: Option<ChunkAccumulator>,
}

impl KittyGraphics {
    /// Process one complete Kitty Graphics APC payload (the bytes after `ESC _ G` and before `ESC \`).
    ///
    /// Returns an optional PTY response (`ESC _ G ... ESC \`) when the sender expects an ACK.
    pub fn handle_apc(
        &mut self,
        apc: &[u8],
        cursor_abs_line: AbsLine,
        cursor_col: usize,
    ) -> Option<String> {
        let (header_bytes, data_bytes) = match apc.iter().position(|&b| b == b';') {
            Some(pos) => (&apc[..pos], &apc[pos + 1..]),
            None => (apc, &[][..]),
        };
        let header_str = std::str::from_utf8(header_bytes).ok()?;
        let mut params = parse_kv(header_str);

        let more_chunks = params.get("m").map(String::as_str) == Some("1");
        if more_chunks {
            let acc = self.pending_chunk.get_or_insert_with(|| ChunkAccumulator {
                params: params.clone(),
                payload: Vec::new(),
            });
            if acc.payload.len().saturating_add(data_bytes.len()) <= MAX_APC_PAYLOAD {
                acc.payload.extend_from_slice(data_bytes);
            } else {
                self.pending_chunk = None;
                return make_response(&params, "EINVAL:payload too large");
            }
            return None;
        }

        let payload_owned;
        let payload: &[u8] = if let Some(mut acc) = self.pending_chunk.take() {
            if acc.payload.len().saturating_add(data_bytes.len()) > MAX_APC_PAYLOAD {
                return make_response(&acc.params, "EINVAL:payload too large");
            }
            acc.payload.extend_from_slice(data_bytes);
            // Merge any final chunk params over the initial chunk params.
            for (k, v) in params {
                acc.params.entry(k).or_insert(v);
            }
            params = acc.params;
            payload_owned = acc.payload;
            &payload_owned
        } else {
            data_bytes
        };

        let action = params.get("a").map(String::as_str).unwrap_or("t");
        match action {
            "q" => self.handle_query(&params, payload),
            "t" => self.handle_transmit(&params, payload, None),
            "T" => self.handle_transmit(&params, payload, Some((cursor_abs_line, cursor_col))),
            "p" => self.handle_put(&params, cursor_abs_line, cursor_col),
            "d" => {
                self.handle_delete(&params, cursor_abs_line, cursor_col);
                None
            }
            _ => None,
        }
    }

    fn handle_query(&self, params: &HashMap<String, String>, payload: &[u8]) -> Option<String> {
        // Query checks whether we understand the protocol/format without storing anything.
        match decode_image_payload(params, payload) {
            Ok(_) => make_response(params, "OK"),
            Err(msg) => make_response(params, msg),
        }
    }

    fn handle_transmit(
        &mut self,
        params: &HashMap<String, String>,
        payload: &[u8],
        place_at: Option<(AbsLine, usize)>,
    ) -> Option<String> {
        let transmission = params.get("t").map(String::as_str).unwrap_or("d");
        if transmission != "d" {
            return make_response(params, "ENOTSUP:only direct transmission supported");
        }
        let (width, height, rgba) = match decode_image_payload(params, payload) {
            Ok(decoded) => decoded,
            Err(msg) => return make_response(params, msg),
        };
        let requested_id = parse_u32(params, "i").unwrap_or(0);
        let id = if requested_id > 0 {
            requested_id
        } else {
            self.next_auto_id = self.next_auto_id.wrapping_add(1).max(1);
            self.next_auto_id
        };
        let image = TerminalImage {
            id,
            width,
            height,
            rgba: Arc::from(rgba),
        };
        self.insert_image(image);
        if let Some((abs_line, col)) = place_at {
            let placement = ImagePlacement {
                image_id: id,
                placement_id: parse_u32(params, "p").unwrap_or(0),
                abs_line,
                col,
                cols: parse_u32(params, "c").filter(|&v| v > 0),
                rows: parse_u32(params, "r").filter(|&v| v > 0),
                z_index: params
                    .get("z")
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(0),
            };
            self.push_placement(placement);
        }
        let mut ack_params = params.clone();
        if requested_id > 0 {
            ack_params.insert("i".into(), id.to_string());
        }
        make_response(&ack_params, "OK")
    }

    fn handle_put(
        &mut self,
        params: &HashMap<String, String>,
        abs_line: AbsLine,
        col: usize,
    ) -> Option<String> {
        let Some(id) = parse_u32(params, "i").filter(|&v| v > 0) else {
            return make_response(params, "EINVAL:missing image id");
        };
        if !self.images.contains_key(&id) {
            return make_response(params, "ENOENT:image not found");
        }
        let placement = ImagePlacement {
            image_id: id,
            placement_id: parse_u32(params, "p").unwrap_or(0),
            abs_line,
            col,
            cols: parse_u32(params, "c").filter(|&v| v > 0),
            rows: parse_u32(params, "r").filter(|&v| v > 0),
            z_index: params
                .get("z")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(0),
        };
        self.push_placement(placement);
        make_response(params, "OK")
    }

    fn handle_delete(
        &mut self,
        params: &HashMap<String, String>,
        cursor_abs_line: AbsLine,
        cursor_col: usize,
    ) {
        let target = params.get("d").map(String::as_str).unwrap_or("a");
        match target {
            "a" | "A" => {
                self.placements.clear();
                if target == "A" {
                    self.images.clear();
                    self.insertion_order.clear();
                    self.total_bytes = 0;
                }
            }
            "i" | "I" => {
                if let Some(id) = parse_u32(params, "i") {
                    let pid = parse_u32(params, "p");
                    self.placements.retain(|p| {
                        !(p.image_id == id && pid.is_none_or(|wanted| p.placement_id == wanted))
                    });
                    if target == "I" && pid.is_none() {
                        self.remove_image(id);
                    }
                }
            }
            "c" | "C" => {
                self.placements
                    .retain(|p| !(p.abs_line == cursor_abs_line && p.col == cursor_col));
            }
            _ => {}
        }
    }

    fn insert_image(&mut self, image: TerminalImage) {
        let id = image.id;
        let len = image.rgba.len();
        if len > MAX_TOTAL_IMAGE_BYTES {
            return;
        }
        self.remove_image(id);
        while (self.images.len() >= MAX_IMAGES_PER_PANE
            || self.total_bytes.saturating_add(len) > MAX_TOTAL_IMAGE_BYTES)
            && !self.insertion_order.is_empty()
        {
            let oldest = self.insertion_order.remove(0);
            self.remove_image(oldest);
        }
        self.total_bytes = self.total_bytes.saturating_add(len);
        self.images.insert(id, image);
        self.insertion_order.push(id);
    }

    fn remove_image(&mut self, id: u32) {
        if let Some(old) = self.images.remove(&id) {
            self.total_bytes = self.total_bytes.saturating_sub(old.rgba.len());
            self.insertion_order.retain(|&x| x != id);
            self.placements.retain(|p| p.image_id != id);
        }
    }

    fn push_placement(&mut self, placement: ImagePlacement) {
        if placement.placement_id > 0 {
            self.placements.retain(|p| {
                !(p.image_id == placement.image_id && p.placement_id == placement.placement_id)
            });
        }
        if self.placements.len() >= MAX_PLACEMENTS_PER_PANE {
            self.placements.remove(0);
        }
        self.placements.push(placement);
    }

    /// Remove placements that have scrolled out past `oldest_abs_line`.
    pub fn prune_older_than(&mut self, oldest_abs_line: AbsLine) {
        self.placements
            .retain(|p| p.abs_line + 128 >= oldest_abs_line);
    }

    /// Clear all placements (e.g. on full terminal reset or alt-screen switch).
    pub fn clear_placements(&mut self) {
        self.placements.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.placements.is_empty()
    }

    /// All placements visible within viewport `[viewport_top, viewport_top + viewport_rows)`.
    pub fn visible_placements(
        &self,
        viewport_top: AbsLine,
        viewport_rows: usize,
    ) -> Vec<VisibleImage> {
        if self.placements.is_empty() {
            return Vec::new();
        }
        let bottom = viewport_top + viewport_rows as AbsLine;
        let mut out = Vec::new();
        for p in &self.placements {
            let max_rows = i64::from(p.rows.unwrap_or(64));
            if p.abs_line >= bottom || p.abs_line + max_rows <= viewport_top {
                continue;
            }
            if let Some(image) = self.images.get(&p.image_id) {
                out.push(VisibleImage {
                    image: image.clone(),
                    row: p.abs_line - viewport_top,
                    col: p.col,
                    cols: p.cols,
                    rows: p.rows,
                    z_index: p.z_index,
                });
            }
        }
        out.sort_by_key(|v| v.z_index);
        out
    }
}

fn parse_kv(header: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in header.split(',') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    map
}

fn parse_u32(params: &HashMap<String, String>, key: &str) -> Option<u32> {
    params.get(key).and_then(|s| s.parse::<u32>().ok())
}

fn make_response(params: &HashMap<String, String>, status: &str) -> Option<String> {
    let quiet = parse_u32(params, "q").unwrap_or(0);
    if quiet == 2 || (quiet == 1 && status == "OK") {
        return None;
    }
    let id = parse_u32(params, "i").unwrap_or(0);
    if id == 0 && params.get("a").map(String::as_str) != Some("q") {
        return None;
    }
    if let Some(pid) = parse_u32(params, "p").filter(|&v| v > 0) {
        Some(format!("\x1b_Gi={id},p={pid};{status}\x1b\\"))
    } else if id > 0 {
        Some(format!("\x1b_Gi={id};{status}\x1b\\"))
    } else {
        Some(format!("\x1b_G;{status}\x1b\\"))
    }
}

fn decode_image_payload(
    params: &HashMap<String, String>,
    b64: &[u8],
) -> Result<(u32, u32, Vec<u8>), &'static str> {
    let raw = decode_base64(b64).ok_or("EINVAL:invalid base64")?;
    let format = parse_u32(params, "f").unwrap_or(32);
    match format {
        100 => decode_png(&raw),
        32 => {
            let w = parse_u32(params, "s").ok_or("EINVAL:missing width")?;
            let h = parse_u32(params, "v").ok_or("EINVAL:missing height")?;
            if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
                return Err("EINVAL:dimensions out of bounds");
            }
            let expected = (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or("EINVAL:overflow")?;
            if raw.len() != expected {
                return Err("EINVAL:rgba byte length mismatch");
            }
            Ok((w, h, raw))
        }
        24 => {
            let w = parse_u32(params, "s").ok_or("EINVAL:missing width")?;
            let h = parse_u32(params, "v").ok_or("EINVAL:missing height")?;
            if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
                return Err("EINVAL:dimensions out of bounds");
            }
            let expected = (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(3))
                .ok_or("EINVAL:overflow")?;
            if raw.len() != expected {
                return Err("EINVAL:rgb byte length mismatch");
            }
            let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
            for &[r, g, b] in raw.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
            Ok((w, h, rgba))
        }
        _ => Err("ENOTSUP:unsupported pixel format"),
    }
}

fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), &'static str> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|_| "EINVAL:invalid png")?;
    let info = reader.info();
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
        return Err("EINVAL:png dimensions out of bounds");
    }
    let buf_size = reader
        .output_buffer_size()
        .ok_or("EINVAL:png size overflow")?;
    if buf_size > MAX_TOTAL_IMAGE_BYTES {
        return Err("EINVAL:png too large");
    }
    let mut buf = vec![0u8; buf_size];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|_| "EINVAL:png decode failed")?;
    let src = &buf[..frame.buffer_size()];
    let rgba = match frame.color_type {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
            for &[r, g, b] in src.as_chunks::<3>().0 {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
            for &[g, a] in src.as_chunks::<2>().0 {
                out.extend_from_slice(&[g, g, g, a]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
            for &g in src {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => return Err("EINVAL:unexpanded indexed png"),
    };
    Ok((w, h, rgba))
}

fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut val = 0u32;
    let mut bits = 0u32;
    for &b in input {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let digit = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        val = (val << 6) | digit;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((val >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_and_transmit_display_rgba_image() {
        let mut g = KittyGraphics::default();
        // 1x1 red RGBA pixel: [255, 0, 0, 255] -> base64 "/wAA/w=="
        let ack = g.handle_apc(b"a=q,i=7,f=32,s=1,v=1;/wAA/w==", 0, 0);
        assert_eq!(ack.as_deref(), Some("\x1b_Gi=7;OK\x1b\\"));
        assert!(g.is_empty());

        let ack2 = g.handle_apc(b"a=T,i=7,f=32,s=1,v=1,c=4,r=2;/wAA/w==", 5, 3);
        assert_eq!(ack2.as_deref(), Some("\x1b_Gi=7;OK\x1b\\"));
        let vis = g.visible_placements(0, 24);
        assert_eq!(vis.len(), 1);
        assert_eq!(vis[0].row, 5);
        assert_eq!(vis[0].col, 3);
        assert_eq!(vis[0].cols, Some(4));
        assert_eq!(vis[0].rows, Some(2));
        assert_eq!(&*vis[0].image.rgba, &[255, 0, 0, 255]);

        // Delete all placements.
        g.handle_apc(b"a=d,d=A", 5, 3);
        assert!(g.is_empty());
    }
}
