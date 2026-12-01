//! Stream sequence guard for OSC shell signals, extended CSI modes (`?2027`, `?2031`, `?996`,
//! `CSI 8`, `?2501`), and Kitty Graphics APC (`ESC _ G ... ESC \`).

use crate::graphics::MAX_APC_PAYLOAD;
use crate::shell_integration::MAX_SIGNAL_LEN;

/// Longest OSC string (title, hyperlink, clipboard copy…) passed to the parser. vte buffers an
/// OSC until its terminator with no limit, so an unterminated one (`\e]52;c;` followed by
/// endless data) would grow the terminal's memory until it is killed.
pub const MAX_OSC_LEN: usize = 8 << 20;

/// Maximum bytes buffered for one extended CSI sequence (`?2027$p`, `?996n`, `8l`, etc.).
const MAX_CSI_LEN: usize = 32;

/// Extended VT modes / queries intercepted outside `alacritty_terminal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExtCsi {
    /// `CSI ?2027 h/l` — Unicode Grapheme Clustering.
    GraphemeClustering(bool),
    /// `CSI ?2027 $p` — DECRQM query for Mode 2027.
    QueryGraphemeClustering,
    /// `CSI ?2031 h/l` — Dynamic Dark/Light color-scheme reporting.
    ThemeReporting(bool),
    /// `CSI ?2031 $p` — DECRQM query for Mode 2031.
    QueryThemeReporting,
    /// `CSI ?996 n` — DSR query for current color scheme.
    QueryThemeNow,
    /// `CSI 8 l` (explicit=true) / `CSI 8 h` (explicit=false) — ECMA-48 BDSM BiDi mode.
    ExplicitBidi(bool),
    /// `CSI ?2501 h/l` — VTE BiDi paragraph autodetect mode.
    BidiAutodetect(bool),
}

/// Tracks OSC, extended CSI, and Kitty Graphics APC sequences in the PTY byte stream.
#[derive(Default)]
pub(super) struct OscGuard {
    pub(super) state: OscState,
    /// Start of the current OSC's payload, up to `MAX_SIGNAL_LEN` bytes, for shell signals.
    pub(super) payload: Vec<u8>,
    /// The OSC payload went past `MAX_SIGNAL_LEN`: it is not a signal.
    pub(super) payload_cut: bool,
    /// Short CSI buffer for `?2027`, `?2031`, `?996`, `8h/8l`, `?2501`.
    csi_buf: Vec<u8>,
    /// Kitty Graphics APC payload after `ESC _ G`.
    pub(super) apc_payload: Vec<u8>,
    pub(super) apc_overflow: bool,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum OscState {
    #[default]
    Other,
    Escape,
    Osc(usize),
    /// Past `MAX_OSC_LEN`: bytes are dropped until the terminator.
    Overflow,
    /// Inside `ESC [ ...` inspecting short mode/query sequences.
    Csi,
    /// Saw `ESC _` (APC opener); waiting for `'G'` (Kitty Graphics) or other APC.
    ApcStart,
    /// Inside `ESC _ G ...` accumulating Kitty Graphics payload until `ESC \`.
    KittyApc,
    /// Saw `ESC` inside `KittyApc`; waiting for `\` (ST).
    KittyApcEsc,
}

/// What to do with one byte.
#[derive(PartialEq)]
pub(super) enum OscStep {
    Keep,
    /// Keep this byte; it ends an OSC whose payload is in `OscGuard::payload`.
    End,
    /// Keep this byte; it ends a recognized extended CSI sequence.
    Csi(ExtCsi),
    /// Keep this byte; it ends a Kitty Graphics APC whose payload is in `OscGuard::apc_payload`.
    KittyApcEnd,
    Drop,
    /// The OSC just went over the limit: replace this byte with one that spoils the payload.
    Spoil,
}

impl OscGuard {
    pub(super) fn step(&mut self, byte: u8) -> OscStep {
        use OscState::*;
        let (next, step) = match (self.state, byte) {
            // BEL and ESC (ST is ESC \) end an OSC; CAN and SUB cancel it.
            (Osc(_), 0x07) => (Other, OscStep::End),
            (Osc(_), 0x1B) => (Escape, OscStep::End),
            (Osc(_) | Overflow, 0x18 | 0x1A) => (Other, OscStep::Keep),
            (Overflow, 0x07) => (Other, OscStep::Keep),
            (KittyApc, 0x1B) => (KittyApcEsc, OscStep::Keep),
            (KittyApc, 0x18 | 0x1A) => {
                self.apc_payload.clear();
                self.apc_overflow = false;
                (Other, OscStep::Keep)
            }
            (KittyApc, _) => {
                if !self.apc_overflow {
                    if self.apc_payload.len() < MAX_APC_PAYLOAD {
                        self.apc_payload.push(byte);
                    } else {
                        self.apc_payload.clear();
                        self.apc_overflow = true;
                    }
                }
                (KittyApc, OscStep::Keep)
            }
            (KittyApcEsc, b'\\') => (Other, OscStep::KittyApcEnd),
            (KittyApcEsc, 0x1B) => (KittyApcEsc, OscStep::Keep),
            (KittyApcEsc, _) => {
                self.apc_payload.clear();
                self.apc_overflow = false;
                (Other, OscStep::Keep)
            }
            (ApcStart, b'G') => {
                self.apc_payload.clear();
                self.apc_overflow = false;
                (KittyApc, OscStep::Keep)
            }
            (ApcStart, 0x1B) => (Escape, OscStep::Keep),
            (ApcStart, _) => (Other, OscStep::Keep),
            (Csi, 0x1B) => {
                self.csi_buf.clear();
                (Escape, OscStep::Keep)
            }
            (Csi, 0x18 | 0x1A) => {
                self.csi_buf.clear();
                (Other, OscStep::Keep)
            }
            (Csi, b) if (0x40..=0x7E).contains(&b) => {
                if self.csi_buf.len() < MAX_CSI_LEN {
                    self.csi_buf.push(b);
                    let parsed = parse_ext_csi(&self.csi_buf);
                    self.csi_buf.clear();
                    (Other, parsed.map_or(OscStep::Keep, OscStep::Csi))
                } else {
                    self.csi_buf.clear();
                    (Other, OscStep::Keep)
                }
            }
            (Csi, b) => {
                if self.csi_buf.len() < MAX_CSI_LEN {
                    self.csi_buf.push(b);
                }
                (Csi, OscStep::Keep)
            }
            (_, 0x1B) => (Escape, OscStep::Keep),
            (Escape, b']') => {
                self.payload.clear();
                self.payload_cut = false;
                (Osc(0), OscStep::Keep)
            }
            (Escape, b'[') => {
                self.csi_buf.clear();
                (Csi, OscStep::Keep)
            }
            (Escape, b'_') => (ApcStart, OscStep::Keep),
            (Escape, _) => (Other, OscStep::Keep),
            (Osc(n), _) if n >= MAX_OSC_LEN => (Overflow, OscStep::Spoil),
            (Osc(n), _) => {
                if self.payload.len() < MAX_SIGNAL_LEN {
                    self.payload.push(byte);
                } else {
                    self.payload_cut = true;
                }
                (Osc(n + 1), OscStep::Keep)
            }
            (Overflow, _) => (Overflow, OscStep::Drop),
            (Other, _) => (Other, OscStep::Keep),
        };
        self.state = next;
        step
    }
}

fn parse_ext_csi(buf: &[u8]) -> Option<ExtCsi> {
    match buf {
        b"?2027h" => Some(ExtCsi::GraphemeClustering(true)),
        b"?2027l" => Some(ExtCsi::GraphemeClustering(false)),
        b"?2027$p" => Some(ExtCsi::QueryGraphemeClustering),
        b"?2031h" => Some(ExtCsi::ThemeReporting(true)),
        b"?2031l" => Some(ExtCsi::ThemeReporting(false)),
        b"?2031$p" => Some(ExtCsi::QueryThemeReporting),
        b"?996n" => Some(ExtCsi::QueryThemeNow),
        b"8l" => Some(ExtCsi::ExplicitBidi(true)),
        b"8h" => Some(ExtCsi::ExplicitBidi(false)),
        b"?2501h" => Some(ExtCsi::BidiAutodetect(true)),
        b"?2501l" => Some(ExtCsi::BidiAutodetect(false)),
        _ => None,
    }
}
