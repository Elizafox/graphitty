use crate::CellMetrics;
use std::num::NonZeroU32;

const BACKGROUND_REPLY: &str = "\x1b]11;rgb:";

/// What a terminal reply says about one feature.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Support {
    /// Support for the given feature is unknown.
    #[default]
    Unknown,
    /// The terminal advertised or accepted the feature.
    Supported,
    /// The terminal excluded the feature or explicitly rejected it as unsupported.
    Unsupported,
}

/// Terminal settings and features reported during one [`Probe`].
///
/// Combine these replies with your terminal settings when building
/// [`Capabilities`](crate::Capabilities). The replies alone do not allow
/// distinguishing whether the terminal supports partial updates, cleanup,
/// strict confinement, a particular colour depth or single-cell block
/// characters.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProbeReport {
    /// Direct transmission of a one-pixel RGB image via Kitty.
    pub kitty: Support,
    /// SIXEL advertisement in primary device attributes. Some terminals
    /// implement more than they advertise.
    pub sixel: Support,
    /// Cell size reported by CSI 16 t, in pixels.
    pub cell_metrics: Option<CellMetrics>,
    /// Default text background in RGB, with each channel scaled to 0–255.
    ///
    /// This is `None` unless [`Probe::with_background_query`] was enabled
    /// and the terminal returned a valid colour. The reply describes the
    /// terminal default, which may differ from the colour of a particular cell.
    pub background: Option<[u8; 3]>,
}

/// Optional terminal queries and an incremental parser for their replies.
///
/// Choose an unused Kitty image ID and write [`queries`](Self::queries)
/// once between complete transfers. Pass incoming bytes to [`feed`](Self::feed).
/// Call [`finish`](Self::finish) when you have the replies or your deadline
/// expires. The caller controls terminal modes and the timeout.
///
/// Do not perform concurrent queries for the same replies. Outside bracketed
/// paste, typed bytes can be indistinguishable from a terminal reply. Treat the
/// results returned as hints.
///
/// # Example
///
/// A device attributes reply arrives in two reads, between the keystrokes
/// `a` and `b`. The reply advertises SIXEL. Without a Kitty reply the
/// probe leaves Kitty support unknown.
///
/// ```
/// use graphitty::{Probe, Support};
/// let mut probe = Probe::new(31.try_into()?);
///
/// // After sending probe.queries(), route each read through the probe.
/// let mut input = Vec::new();
/// probe.feed(b"a\x1b[?61;", &mut input);
/// probe.feed(b"4;6cb", &mut input);
/// let report = probe.finish(&mut input);
///
/// assert_eq!(input, b"ab");
/// assert_eq!(report.sixel, Support::Supported);
/// assert_eq!(report.kitty, Support::Unknown);
/// # Ok::<(), std::num::TryFromIntError>(())
/// ```
#[derive(Debug)]
#[must_use = "finish the probe to recover incomplete input"]
pub struct Probe {
    id: NonZeroU32,
    pending: Vec<u8>,
    paste: bool,
    escape: bool,
    kitty: Option<Support>,
    sixel: Option<Support>,
    cell_metrics: Option<CellMetrics>,
    query_background: bool,
    background: Option<[u8; 3]>,
}

impl Probe {
    /// Start with all features unknown. Keep `id` free for the Kitty query
    /// until the probe ends.
    pub const fn new(id: NonZeroU32) -> Self {
        Self {
            id,
            pending: Vec::new(),
            paste: false,
            escape: false,
            kitty: None,
            sixel: None,
            cell_metrics: None,
            query_background: false,
            background: None,
        }
    }

    /// Include an OSC 11 query for the terminal's default background.
    ///
    /// Call this before [`Self::queries`]. The probe accepts the first
    /// `rgb:` reply terminated by BEL or ST. Each channel can have one to
    /// four hexadecimal digits. Without this option, OSC 11 replies pass
    /// through to the application.
    ///
    /// Use [`ProbeReport::background`] for text and SIXEL when the
    /// user hasn't already chosen a [surface colour](crate::Surface::background).
    ///
    /// ```
    /// use graphitty::{CellRect, Probe, Scale, Surface};
    ///
    /// let mut probe = Probe::new(31.try_into()?).with_background_query();
    /// let mut input = Vec::new();
    /// // After writing probe.queries(), feed the terminal's replies.
    /// probe.feed(b"\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\", &mut input);
    /// let report = probe.finish(&mut input);
    ///
    /// let cells = CellRect { column: 0, row: 0, columns: 16, rows: 8 };
    /// let mut surface = Surface::new(cells, Scale::Stretch);
    /// if let Some(rgb) = report.background {
    ///     surface.background = rgb;
    /// }
    ///
    /// assert_eq!(surface.background, [30, 30, 46]);
    /// # Ok::<(), std::num::TryFromIntError>(())
    /// ```
    pub const fn with_background_query(mut self) -> Self {
        self.query_background = true;
        self
    }

    /// Build the Kitty RGB, cell size and primary device attributes queries.
    /// The optional background query goes before the device attributes request.
    #[must_use]
    pub fn queries(&self) -> Vec<u8> {
        let background = if self.query_background {
            "\x1b]11;?\x1b\\"
        } else {
            ""
        };
        format!(
            "\x1b_Gi={},s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[16t{background}\x1b[c",
            self.id
        )
        .into_bytes()
    }

    /// Observations so far. Replies may arrive in any order.
    #[must_use]
    pub fn report(&self) -> ProbeReport {
        ProbeReport {
            kitty: self.kitty.unwrap_or(Support::Unknown),
            sixel: self.sixel.unwrap_or(Support::Unknown),
            cell_metrics: self.cell_metrics,
            background: self.background,
        }
    }

    /// Consume replies and append other bytes to `input` in their original order.
    ///
    /// A reply can span several calls. The parser recognises seven-bit escape
    /// sequences up to 512 bytes long and forwards duplicate replies, invalid
    /// sequences and bracketed paste verbatim. [`Self::finish`] returns any
    /// bytes still buffered at the deadline.
    pub fn feed(&mut self, bytes: &[u8], input: &mut Vec<u8>) {
        for &byte in bytes {
            // Delay ESC by one byte to distinguish an APC or OSC terminator from
            // the start of another reply after an interrupted sequence.
            if self.escape {
                let in_string = self.pending.starts_with(b"\x1b_G")
                    || self.pending.starts_with(BACKGROUND_REPLY.as_bytes());
                if byte != b'\\' || !in_string {
                    input.append(&mut self.pending);
                }
                self.pending.push(0x1b);
            }
            self.escape = byte == 0x1b;
            if self.escape {
                continue;
            }
            if self.pending.is_empty() {
                input.push(byte);
                continue;
            }
            if self.pending.len() >= 512 {
                input.append(&mut self.pending);
                input.push(byte);
                continue;
            }
            self.pending.push(byte);
            match self.pending.as_slice() {
                b"\x1b[" => continue,
                b"\x1b[200~" => self.paste = true,
                b"\x1b[201~" => self.paste = false,
                osc @ [0x1b, b']', ..]
                    if !self.paste
                        && self.query_background
                        && self.background.is_none()
                        && background_prefix(osc, byte) =>
                {
                    continue;
                }
                [0x1b, b'[', b'?' | b'6' | b'2', ..]
                    if matches!(byte, b'0'..=b'9' | b'?' | b';') =>
                {
                    continue;
                }
                b"\x1b_" | [0x1b, b'_', b'G', ..]
                    if !self.paste
                        && !self.pending.ends_with(b"\x1b\\")
                        && matches!(byte, 0x20..=0x7e) =>
                {
                    continue;
                }
                _ => {
                    if !self.paste && self.accept() {
                        self.pending.clear();
                        continue;
                    }
                }
            }

            input.append(&mut self.pending);
        }
    }

    /// Stop waiting and return any incomplete sequence to the input stream.
    #[must_use]
    pub fn finish(mut self, input: &mut Vec<u8>) -> ProbeReport {
        input.append(&mut self.pending);
        if self.escape {
            input.push(0x1b);
        }
        self.report()
    }

    fn accept(&mut self) -> bool {
        let Ok(text) = str::from_utf8(&self.pending) else {
            return false;
        };
        if self.query_background
            && self.background.is_none()
            && let Some(fields) = text.strip_prefix(BACKGROUND_REPLY)
            && let Some(rgb) = fields
                .strip_suffix("\x1b\\")
                .or_else(|| fields.strip_suffix('\x07'))
        {
            self.background = parse_rgb(rgb);
            return self.background.is_some();
        }

        if self.cell_metrics.is_none()
            && let Some(fields) = text
                .strip_prefix("\x1b[6;")
                .and_then(|s| s.strip_suffix('t'))
        {
            self.cell_metrics = cell_size(fields);
            return self.cell_metrics.is_some();
        }

        if self.sixel.is_none()
            && let Some(fields) = text
                .strip_prefix("\x1b[?")
                .and_then(|s| s.strip_suffix('c'))
        {
            self.sixel = sixel_advertisement(fields);
            return self.sixel.is_some();
        }

        if self.kitty.is_none()
            && let Some(fields) = text
                .strip_prefix("\x1b_Gi=")
                .and_then(|s| s.strip_suffix("\x1b\\"))
        {
            self.kitty = kitty_status(fields, self.id);
            return self.kitty.is_some();
        }

        false
    }
}

// Release unrelated OSC input as soon as it stops matching the reply.
fn background_prefix(osc: &[u8], byte: u8) -> bool {
    let prefix = BACKGROUND_REPLY.as_bytes();
    prefix.starts_with(osc)
        || (osc.starts_with(prefix) && (byte == b'/' || byte.is_ascii_hexdigit()))
}

fn parse_rgb(rgb: &str) -> Option<[u8; 3]> {
    // X11 rgb: components can each have a different precision.
    fn channel(field: &str) -> Option<u8> {
        let max = match field.len() {
            1 => 0xf,
            2 => 0xff,
            3 => 0xfff,
            4 => 0xffff,
            _ => return None,
        };
        let value = u32::from_str_radix(field, 16).ok()?;
        let rounded = value.strict_mul(255).strict_add(max / 2).strict_div(max);
        u8::try_from(rounded).ok()
    }

    let (red, rest) = rgb.split_once('/')?;
    let (green, blue) = rest.split_once('/')?;
    Some([channel(red)?, channel(green)?, channel(blue)?])
}

fn kitty_status(fields: &str, id: NonZeroU32) -> Option<Support> {
    let (image, status) = fields.split_once(';')?;
    if !image.bytes().all(|b| b.is_ascii_digit()) || image.parse() != Ok(id) {
        return None;
    }
    if status == "OK" {
        return Some(Support::Supported);
    }
    let code = status.split(':').next()?;
    match code {
        "ENOTSUP" | "EOPNOTSUPP" => Some(Support::Unsupported),
        // A failed transfer (e.g. ENOMEM) is inconclusive.
        _ if code.starts_with('E')
            && code.len() > 1
            && code
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) =>
        {
            Some(Support::Unknown)
        }
        _ => None,
    }
}

fn decimal(field: &str) -> Option<usize> {
    if !field.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    field.parse().ok()
}

fn cell_size(fields: &str) -> Option<CellMetrics> {
    let (height, width) = fields.split_once(';')?;
    let size = CellMetrics {
        width: decimal(width)?,
        height: decimal(height)?,
    };
    size.is_valid().then_some(size)
}

fn sixel_advertisement(fields: &str) -> Option<Support> {
    // A VT102 identification (also used by PuTTY) carries no feature list.
    if fields == "6" {
        return Some(Support::Unknown);
    }

    // Kitty emits a trailing empty parameter after its last feature.
    let mut values = fields.strip_suffix(';').unwrap_or(fields).split(';');
    // VT100's second parameter is a bit mask, not a list of feature codes.
    if !matches!(decimal(values.next()?)?, 61..=65) {
        return None;
    }

    let mut support = Support::Unsupported;
    for field in values {
        if decimal(field)? == 4 {
            support = Support::Supported;
        }
    }

    Some(support)
}
