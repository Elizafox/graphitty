//! Reassemble direct RGBA uploads and root-frame replacements before placement.
use super::FIRST_PUT;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::BTreeMap;

type Image = BTreeMap<(usize, usize), [u8; 4]>;

fn chunk(command: &str) -> (BTreeMap<&str, &str>, &str) {
    let (header, payload) = command
        .strip_prefix("\x1b_G")
        .unwrap()
        .split_once(';')
        .unwrap();
    let fields = header
        .split(',')
        .map(|pair| pair.split_once('=').unwrap())
        .collect();
    (fields, payload)
}

fn paint(bytes: &[u8], image: &mut Image) {
    let text = str::from_utf8(bytes).unwrap();
    let upload = text.strip_suffix(FIRST_PUT);
    let mut chunks = upload
        .unwrap_or(text)
        .strip_suffix("\x1b\\")
        .unwrap()
        .split("\x1b\\");
    while let Some(command) = chunks.next() {
        let (fields, payload) = chunk(command);
        let field = |key| *fields.get(key).unwrap();
        let number = |key| field(key).parse::<usize>().unwrap();
        assert_eq!(field("i"), "1");
        assert_eq!(field("f"), "32");
        let (x, y) = if upload.is_some() {
            assert_eq!(field("a"), "t");
            image.clear();
            (0, 0)
        } else {
            assert_eq!(field("a"), "f");
            assert_eq!(field("r"), "1");
            assert_eq!(field("X"), "1");
            (number("x"), number("y"))
        };
        let (width, height) = (number("s"), number("v"));
        assert!(payload.len() <= 4096);
        let mut raw = STANDARD.decode(payload).unwrap();
        let mut more = number("m");
        while more == 1 {
            let (next, part) = chunk(chunks.next().unwrap());
            assert_eq!(next.get("a").copied(), upload.is_none().then_some("f"));
            assert!(!next.contains_key("o"));
            assert!(part.len() <= 4096);
            raw.extend(STANDARD.decode(part).unwrap());
            more = next.get("m").unwrap().parse().unwrap();
        }
        assert_eq!(more, 0);
        #[cfg(feature = "kitty-compression")]
        if let Some(compression) = fields.get("o") {
            use std::io::Read;
            assert_eq!(*compression, "z");
            let mut pixels = Vec::new();
            let mut decoder = flate2::read::ZlibDecoder::new(raw.as_slice());
            decoder.read_to_end(&mut pixels).unwrap();
            assert_eq!(decoder.total_in(), raw.len() as u64);
            raw = pixels;
        }
        assert_eq!(raw.len(), width.strict_mul(height).strict_mul(4));
        for (dy, row) in raw.chunks_exact(width.strict_mul(4)).enumerate() {
            for (dx, &pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                let previous = image.insert((x.strict_add(dx), y.strict_add(dy)), pixel);
                assert_eq!(
                    previous.is_some(),
                    upload.is_none(),
                    "edit outside uploaded frame"
                );
            }
        }
    }
}

#[test]
fn partial_redraws_match_full_rgba_uploads() {
    super::sequence::check(|| super::setup(None), paint);
}

#[test]
fn replacement_at_every_byte_boundary() {
    super::sequence::replacement(|| super::setup(None), paint, 85);
}

#[cfg(feature = "kitty-compression")]
#[test]
fn compressed_edits_match_fresh_redraws() {
    for mode in [
        graphitty::Compression::Auto,
        graphitty::Compression::Fast,
        graphitty::Compression::Best,
    ] {
        super::sequence::check(|| super::compression::setup(mode), paint);
    }
}
