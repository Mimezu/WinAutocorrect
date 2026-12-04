//! The WoW link's code (docs/WOW-LINK.md): the `WinAutocorrectLink` addon paints 11 cells of
//! 2 × 2 pixels at the game's top-left corner, each one of 8 pure colours (bit 0 red, bit 1
//! green, bit 2 blue). Three header cells (magenta, cyan, yellow), then 24 payload bits, three
//! per cell: focus kind, cursor at the end, a `/command`, Autocorrect Forever loaded, the text's
//! length mod 64, the low 12 bits of FNV-1a 32 over the last token, even parity.
//! Here: the decoder over a BGRA grab, the hash, the verify decision, and an encoder for the
//! tests. Pure: no Windows, nothing logged. The capture is `sys/wowcap.rs`.

/// Cells in the strip.
pub const CELLS: usize = 11;
/// One cell's side, physical pixels.
pub const CELL_PX: usize = 2;
/// The grab the decoder wants: the strip's width and height in pixels.
pub const STRIP_W: usize = CELLS * CELL_PX;
pub const STRIP_H: usize = CELL_PX;
/// The header's colours: magenta (R+B), cyan (G+B), yellow (R+G).
pub const HEADER: [u8; 3] = [5, 6, 3];
/// A channel at or over this is lit.
pub const THRESHOLD: u8 = 128;

/// Which box has the keyboard (payload bits 0-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// No edit box.
    None,
    /// A chat box.
    Chat,
    /// A plain text box: mail body, notes, a letter.
    Text,
    /// A code or search box (macro editor, search fields, numeric boxes): never corrected.
    Code,
}

impl Focus {
    pub fn from_bits(b: u32) -> Focus {
        match b & 3 {
            0 => Focus::None,
            1 => Focus::Chat,
            2 => Focus::Text,
            _ => Focus::Code,
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            Focus::None => 0,
            Focus::Chat => 1,
            Focus::Text => 2,
            Focus::Code => 3,
        }
    }

    /// A box the app may correct in.
    pub fn correctable(self) -> bool {
        matches!(self, Focus::Chat | Focus::Text)
    }
}

/// What the addon says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub focus: Focus,
    pub cursor_at_end: bool,
    /// The chat line starts with `/`.
    pub command: bool,
    /// Autocorrect Forever is loaded and enabled.
    pub autocorrect_forever: bool,
    /// The box's text length in characters, mod 64.
    pub len_mod64: u8,
    /// Low 12 bits of FNV-1a 32 over the last token.
    pub token_hash12: u16,
}

impl Link {
    /// The 24-bit payload, parity included.
    pub fn payload(&self) -> u32 {
        let mut bits = self.focus.bits();
        if self.cursor_at_end {
            bits |= 1 << 2;
        }
        if self.command {
            bits |= 1 << 3;
        }
        if self.autocorrect_forever {
            bits |= 1 << 4;
        }
        bits |= (self.len_mod64 as u32 & 63) << 5;
        bits |= (self.token_hash12 as u32 & 0xFFF) << 11;
        if bits.count_ones() % 2 == 1 {
            bits |= 1 << 23;
        }
        bits
    }

    /// From the 24 payload bits; `Invalid::Parity` when the set bits are odd.
    pub fn from_payload(p: u32) -> Result<Link, Invalid> {
        let p = p & 0xFF_FFFF;
        if p.count_ones() % 2 == 1 {
            return Err(Invalid::Parity);
        }
        Ok(Link { focus: Focus::from_bits(p), cursor_at_end: p & (1 << 2) != 0, command: p & (1 << 3) != 0, autocorrect_forever: p & (1 << 4) != 0, len_mod64: ((p >> 5) & 63) as u8, token_hash12: ((p >> 11) & 0xFFF) as u16 })
    }

    /// The 11 cell colours (0-7 each): the header, then the payload three bits per cell.
    pub fn cells(&self) -> [u8; CELLS] {
        let p = self.payload();
        let mut c = [0u8; CELLS];
        c[..3].copy_from_slice(&HEADER);
        for k in 0..8 {
            c[3 + k] = ((p >> (3 * k)) & 7) as u8;
        }
        c
    }
}

/// Why a grab holds no code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// The buffer is smaller than the strip.
    TooSmall,
    /// The first three cells are not magenta, cyan, yellow (nothing drawn, black, another
    /// window, exclusive full screen).
    NoHeader,
    /// A cell's four pixels disagree: a torn frame, something drawn over the strip.
    MixedCell(u8),
    /// Odd parity over the 24 bits.
    Parity,
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Invalid::TooSmall => write!(f, "grab too small"),
            Invalid::NoHeader => write!(f, "no header"),
            Invalid::MixedCell(k) => write!(f, "cell {k} mixed"),
            Invalid::Parity => write!(f, "bad parity"),
        }
    }
}

/// One pixel's colour (BGRA bytes) as 0-7: each channel thresholded at 128.
#[inline]
pub fn pixel_colour(bgra: &[u8]) -> u8 {
    let lit = |v: u8| v >= THRESHOLD;
    (lit(bgra[2]) as u8) | ((lit(bgra[1]) as u8) << 1) | ((lit(bgra[0]) as u8) << 2)
}

/// The 11 cells of a top-down BGRA grab of at least `STRIP_W` × `STRIP_H` pixels (row stride
/// `w * 4`). A cell whose four pixels disagree is `MixedCell`.
pub fn cells(bgra: &[u8], w: usize, h: usize) -> Result<[u8; CELLS], Invalid> {
    if w < STRIP_W || h < STRIP_H || bgra.len() < w * h * 4 {
        return Err(Invalid::TooSmall);
    }
    let mut out = [0u8; CELLS];
    for (k, cell) in out.iter_mut().enumerate() {
        let mut colour: Option<u8> = None;
        for y in 0..CELL_PX {
            for x in 0..CELL_PX {
                let i = (y * w + k * CELL_PX + x) * 4;
                let c = pixel_colour(&bgra[i..i + 4]);
                match colour {
                    None => colour = Some(c),
                    Some(c0) if c0 != c => return Err(Invalid::MixedCell(k as u8)),
                    _ => {}
                }
            }
        }
        *cell = colour.unwrap_or(0);
    }
    Ok(out)
}

/// The link from the 11 cells: the header first, then the payload and its parity.
pub fn decode_cells(c: &[u8; CELLS]) -> Result<Link, Invalid> {
    if c[..3] != HEADER {
        return Err(Invalid::NoHeader);
    }
    let mut p = 0u32;
    for k in 0..8 {
        p |= ((c[3 + k] & 7) as u32) << (3 * k);
    }
    Link::from_payload(p)
}

/// The link from a BGRA grab (`cells` then `decode_cells`).
pub fn decode(bgra: &[u8], w: usize, h: usize) -> Result<Link, Invalid> {
    decode_cells(&cells(bgra, w, h)?)
}

/// A BGRA grab of `STRIP_W` × `STRIP_H` pixels showing these cells (for tests and the vectors).
pub fn paint(c: &[u8; CELLS]) -> Vec<u8> {
    let mut buf = vec![0u8; STRIP_W * STRIP_H * 4];
    for (k, &colour) in c.iter().enumerate() {
        for y in 0..CELL_PX {
            for x in 0..CELL_PX {
                let i = (y * STRIP_W + k * CELL_PX + x) * 4;
                buf[i] = if colour & 4 != 0 { 255 } else { 0 };
                buf[i + 1] = if colour & 2 != 0 { 255 } else { 0 };
                buf[i + 2] = if colour & 1 != 0 { 255 } else { 0 };
                buf[i + 3] = 255;
            }
        }
    }
    buf
}

/// FNV-1a 32 over bytes.
pub fn fnv1a32(bytes: &[u8]) -> u32 {
    let mut h: u32 = 2166136261;
    for &b in bytes {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

/// The last token of a text: the longest suffix with no space, tab or newline ("" after one).
pub fn last_token(text: &str) -> &str {
    text.rsplit([' ', '\t', '\n']).next().unwrap_or("")
}

/// Low 12 bits of FNV-1a 32 over the UTF-8 bytes of the text's last token.
pub fn token_hash12(text: &str) -> u16 {
    (fnv1a32(last_token(text).as_bytes()) & 0xFFF) as u16
}

/// The verify decision's outcome (counted in the stats).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// The code is there and describes the word being corrected: correct.
    Ok,
    /// No valid code was read: no correction.
    NoLink,
    /// A valid code that does not fit (no chat box, cursor elsewhere, a command, another
    /// token, another length): no correction.
    Mismatch,
}

/// Correct only if the code is valid, a chat or text box has the keyboard, the cursor is at the
/// end, the line is not a command, the token hash is ours, and the length (when we know the
/// field's) is ours too.
pub fn check(link: Result<Link, Invalid>, our_hash12: u16, our_len: Option<usize>) -> Check {
    let Ok(l) = link else { return Check::NoLink };
    let fits = l.focus.correctable() && l.cursor_at_end && !l.command && l.token_hash12 == (our_hash12 & 0xFFF) && our_len.is_none_or(|n| (n % 64) as u8 == l.len_mod64);
    if fits { Check::Ok } else { Check::Mismatch }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(focus: Focus, text: &str, at_end: bool, acf: bool) -> Link {
        Link { focus, cursor_at_end: at_end, command: focus == Focus::Chat && text.starts_with('/'), autocorrect_forever: acf, len_mod64: (text.chars().count() % 64) as u8, token_hash12: token_hash12(text) }
    }

    #[test]
    fn the_hash_is_fnv1a_over_the_last_token() {
        assert_eq!(fnv1a32(b""), 0x811C9DC5);
        assert_eq!(fnv1a32(b"a"), 0xE40C292C);
        assert_eq!(fnv1a32(b"foobar"), 0xBF9CF968);
        assert_eq!(token_hash12(""), 0xDC5);
        assert_eq!(token_hash12("hello teh"), token_hash12("teh"), "the last token only");
        assert_eq!(token_hash12("hello "), 0xDC5, "a trailing space: the empty token");
        assert_eq!(token_hash12("a\tb"), token_hash12("b"));
        assert_eq!(token_hash12("a\nb"), token_hash12("b"));
        assert_eq!(token_hash12("a,b"), (fnv1a32(b"a,b") & 0xFFF) as u16, "punctuation stays in the token");
        assert_eq!(token_hash12("c'est ça"), (fnv1a32("ça".as_bytes()) & 0xFFF) as u16, "UTF-8 bytes of the accented word");
        assert_ne!(token_hash12("ca"), token_hash12("ça"));
        assert_eq!(last_token("  "), "");
    }

    #[test]
    fn a_valid_strip_round_trips_through_cells_and_pixels_for_every_focus_kind() {
        for focus in [Focus::None, Focus::Chat, Focus::Text, Focus::Code] {
            for at_end in [false, true] {
                for acf in [false, true] {
                    let l = link(focus, "hello teh", at_end, acf);
                    let c = l.cells();
                    assert_eq!(c[..3], HEADER);
                    assert_eq!(decode_cells(&c), Ok(l));
                    let px = paint(&c);
                    assert_eq!(decode(&px, STRIP_W, STRIP_H), Ok(l));
                    assert_eq!(l.payload().count_ones() % 2, 0, "even parity");
                    assert!(l.payload() < 1 << 24);
                }
            }
        }
        // the Lua encoder's reference: chat, empty, cursor not at the end, no ACF = 0x6E2801
        let l = link(Focus::Chat, "", false, false);
        assert_eq!(l.payload(), 0x6E2801);
        assert_eq!(l.cells(), [5, 6, 3, 1, 0, 0, 4, 2, 4, 3, 3]);
        let cmd = link(Focus::Chat, "/dance", true, false);
        assert!(cmd.command);
        assert!(!link(Focus::Text, "/dance", true, false).command, "a slash in a plain box is no command");
        assert_eq!(link(Focus::Chat, &"a".repeat(70), true, false).len_mod64, 6);
    }

    #[test]
    fn a_wrong_header_bad_parity_or_a_mixed_cell_is_no_link() {
        let l = link(Focus::Chat, "teh", true, false);
        let mut c = l.cells();
        c[0] = 3;
        assert_eq!(decode_cells(&c), Err(Invalid::NoHeader));
        let black = vec![0u8; STRIP_W * STRIP_H * 4];
        assert_eq!(decode(&black, STRIP_W, STRIP_H), Err(Invalid::NoHeader), "exclusive full screen reads black");
        let mut c = l.cells();
        c[3] ^= 1;
        assert_eq!(decode_cells(&c), Err(Invalid::Parity));
        assert_eq!(Link::from_payload(1), Err(Invalid::Parity));
        let mut px = paint(&l.cells());
        assert_eq!(l.cells()[3], 5, "chat + cursor at end: magenta");
        px[(STRIP_W + 7) * 4 + 1] = 255; // green lit in one pixel of cell 3's second row
        assert_eq!(decode(&px, STRIP_W, STRIP_H), Err(Invalid::MixedCell(3)));
        assert_eq!(decode(&px[..40], STRIP_W, STRIP_H), Err(Invalid::TooSmall));
        assert_eq!(decode(&px, 10, 2), Err(Invalid::TooSmall));
        assert_eq!(Invalid::MixedCell(3).to_string(), "cell 3 mixed");
    }

    #[test]
    fn channels_threshold_at_128_and_a_wider_grab_is_read_from_its_top_left() {
        assert_eq!(pixel_colour(&[127, 127, 127, 255]), 0);
        assert_eq!(pixel_colour(&[128, 128, 128, 255]), 7);
        assert_eq!(pixel_colour(&[0, 0, 128, 0]), 1, "red is byte 2");
        assert_eq!(pixel_colour(&[0, 200, 0, 0]), 2, "green is byte 1");
        assert_eq!(pixel_colour(&[255, 0, 0, 0]), 4, "blue is byte 0");
        // dim but over the threshold, and bright but under it, decode the same as pure colours
        let l = link(Focus::Text, "mail body", true, true);
        let mut px = paint(&l.cells());
        for p in px.chunks_mut(4) {
            for v in p.iter_mut().take(3) {
                *v = if *v == 255 { 130 } else { 120 };
            }
        }
        assert_eq!(decode(&px, STRIP_W, STRIP_H), Ok(l));
        // a 30 × 4 grab: the strip sits in its top-left corner
        let (w, h) = (30, 4);
        let mut wide = vec![0u8; w * h * 4];
        let strip = paint(&l.cells());
        for y in 0..STRIP_H {
            wide[y * w * 4..y * w * 4 + STRIP_W * 4].copy_from_slice(&strip[y * STRIP_W * 4..(y + 1) * STRIP_W * 4]);
        }
        assert_eq!(decode(&wide, w, h), Ok(l));
    }

    #[test]
    fn the_verify_decision() {
        let ours = token_hash12("teh");
        let ok = link(Focus::Chat, "hello teh", true, false);
        assert_eq!(check(Ok(ok), ours, None), Check::Ok);
        assert_eq!(check(Ok(ok), ours, Some(9)), Check::Ok, "the length matches when known");
        assert_eq!(check(Ok(ok), ours, Some(9 + 64)), Check::Ok, "mod 64");
        assert_eq!(check(Ok(ok), ours, Some(8)), Check::Mismatch);
        assert_eq!(check(Ok(link(Focus::Text, "note teh", true, false)), ours, None), Check::Ok, "a plain text box counts");
        assert_eq!(check(Ok(link(Focus::None, "", false, false)), ours, None), Check::Mismatch, "no box");
        assert_eq!(check(Ok(link(Focus::Code, "teh", true, false)), ours, None), Check::Mismatch, "the macro editor");
        assert_eq!(check(Ok(link(Focus::Chat, "hello teh", false, false)), ours, None), Check::Mismatch, "cursor elsewhere");
        assert_eq!(check(Ok(link(Focus::Chat, "/w Bob teh", true, false)), ours, None), Check::Mismatch, "a command line");
        assert_eq!(check(Ok(link(Focus::Chat, "hello the", true, false)), ours, None), Check::Mismatch, "another token (stale code)");
        assert_eq!(check(Err(Invalid::NoHeader), ours, None), Check::NoLink);
        assert_eq!(check(Err(Invalid::Parity), ours, None), Check::NoLink);
        assert_eq!(check(Ok(link(Focus::Chat, "hello teh", true, true)), ours, None), Check::Ok, "Autocorrect Forever on changes nothing here");
    }

    /// Un-escape the vectors file's text field (`\t`, `\n`, `\\`).
    fn unescape(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\\' {
                match it.next() {
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some('\\') => out.push('\\'),
                    Some(o) => {
                        out.push('\\');
                        out.push(o);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    /// The addon's vectors (addons/WinAutocorrectLink/tests/vectors.txt: text, focus,
    /// cursor_at_end, payload hex, the 11 cells), both ways: our encoder gives the same payload
    /// and cells, and our decoder reads the cells (and their pixels) back to the same link.
    #[test]
    fn the_addons_vectors_decode_and_encode_the_same() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("addons").join("WinAutocorrectLink").join("tests").join("vectors.txt");
        let Ok(text) = std::fs::read_to_string(&path) else {
            eprintln!("skipped: {} is missing (the addon's tests/encoder.lua --write makes it)", path.display());
            return;
        };
        let mut n = 0;
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            assert_eq!(f.len(), 5, "line {}: five tab-separated fields", i + 1);
            let text = unescape(f[0]);
            let focus = Focus::from_bits(f[1].parse::<u32>().unwrap());
            let at_end = f[2] == "1";
            let payload = u32::from_str_radix(f[3], 16).unwrap();
            let cells: Vec<u8> = f[4].bytes().map(|b| b - b'0').collect();
            let cells: [u8; CELLS] = cells.try_into().expect("11 cells");
            // ours → theirs
            let ours = Link { focus, cursor_at_end: at_end, command: focus == Focus::Chat && text.starts_with('/'), autocorrect_forever: false, len_mod64: (text.chars().count() % 64) as u8, token_hash12: token_hash12(&text) };
            assert_eq!(ours.payload(), payload, "line {}: payload", i + 1);
            assert_eq!(ours.cells(), cells, "line {}: cells", i + 1);
            // theirs → ours
            assert_eq!(decode_cells(&cells), Ok(ours), "line {}: decode", i + 1);
            assert_eq!(decode(&paint(&cells), STRIP_W, STRIP_H), Ok(ours), "line {}: pixels", i + 1);
            n += 1;
        }
        assert!(n >= 20, "{n} vectors read");
    }
}
