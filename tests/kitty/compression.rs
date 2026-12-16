use super::{FIRST_PUT, drain, encode, frame, setup_with};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use flate2::read::ZlibDecoder;
use graphitty::{
    Backpressure, Compression, Damage, EncodeError, LimitError, Limits, PixelFormat, PixelRect,
    SurfaceId, SurfaceStream,
};
use std::io::Read;

pub(super) fn setup(mode: Compression) -> (SurfaceStream, SurfaceId) {
    setup_with(None, |selected| selected.with_kitty_compression(mode))
}

fn full(mode: Compression, pixels: &[u8]) -> Vec<u8> {
    let (mut stream, id) = setup(mode);
    encode(&mut stream, id, frame(PixelFormat::Rgb888, pixels)).unwrap();
    stream.pending_bytes().to_vec()
}

fn noise(len: usize) -> Vec<u8> {
    let mut state = 13_u32;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state.to_le_bytes()[0]
        })
        .collect()
}

#[test]
fn auto_skips_small_blocks_and_all_modes_keep_incompressible_uploads_raw() {
    let small = [42; 255];
    let raw = full(Compression::Disabled, &small);
    assert_eq!(full(Compression::Auto, &small), raw);
    assert!(full(Compression::Fast, &small).len() < raw.len());
    let pixels = noise(3 * 32768);
    let raw = full(Compression::Disabled, &pixels);
    for mode in [Compression::Auto, Compression::Fast, Compression::Best] {
        assert_eq!(full(mode, &pixels), raw);
    }
}

#[test]
fn output_limit_counts_the_actual_wire_bytes_and_working_limit_can_disable_compression() {
    let pixels = [15; 3 * 2048];
    let image = frame(PixelFormat::Rgb888, &pixels);
    let raw = full(Compression::Disabled, &pixels);
    let expected = full(Compression::Auto, &pixels);
    assert!(expected.len() < raw.len());
    let (mut stream, id) = setup(Compression::Auto);
    for max_output_bytes in [expected.len().strict_sub(1), expected.len()] {
        stream
            .set_limits(Limits {
                max_output_bytes,
                ..Limits::default()
            })
            .unwrap();
        let result = encode(&mut stream, id, image);
        if max_output_bytes == expected.len() {
            result.unwrap();
            assert_eq!(stream.pending_bytes(), expected);
            assert_eq!(stream.statistics().commands, 3);
        } else {
            assert_eq!(result, Err(EncodeError::Limit(LimitError::OutputBytes)));
            assert_eq!(stream.pending_bytes(), b"");
            assert_eq!(stream.statistics().commands, 0);
        }
    }
    let (mut stream, id) = setup(Compression::Best);
    let exact = stream
        .working_bytes()
        .strict_add(pixels.len())
        .strict_add(raw.len());
    for max_working_bytes in [exact.strict_sub(1), exact] {
        stream
            .set_limits(Limits {
                max_working_bytes,
                ..Limits::default()
            })
            .unwrap();
        let result = encode(&mut stream, id, image);
        if max_working_bytes == exact {
            result.unwrap();
            assert_eq!(stream.pending_bytes(), raw);
            assert_eq!(stream.working_bytes(), exact);
        } else {
            assert_eq!(result, Err(EncodeError::Limit(LimitError::WorkingBytes)));
            assert_eq!(stream.pending_bytes(), b"");
        }
    }
}

fn unpack(bytes: &[u8], first: &str, continuation: &str) -> Vec<u8> {
    let text = str::from_utf8(bytes)
        .unwrap()
        .strip_suffix("\x1b\\")
        .unwrap();
    let chunks: Vec<_> = text.split("\x1b\\").collect();
    assert!(chunks.len() > 1);
    let mut compressed = Vec::new();
    for (i, chunk) in chunks.iter().enumerate() {
        let (fields, data) = chunk.split_once(';').unwrap();
        let prefix = if i == 0 { first } else { continuation };
        let more = i.strict_add(1) < chunks.len();
        assert_eq!(fields, format!("{prefix}{}", u8::from(more)));
        assert!(data.len() <= 4096 && (!more || data.len() == 4096));
        compressed.extend(STANDARD.decode(data).unwrap());
    }
    let mut raw = Vec::new();
    ZlibDecoder::new(compressed.as_slice())
        .read_to_end(&mut raw)
        .unwrap();
    raw
}

#[test]
fn multi_chunk_upload_and_edit_survive_short_writes_and_waiting_frames() {
    let (mut stream, id) = setup(Compression::Fast);
    let mut pixels = noise(3 * 4096);
    pixels.resize(3 * 16384, 0);
    encode(&mut stream, id, frame(PixelFormat::Rgb888, &pixels)).unwrap();
    let upload = stream
        .pending_bytes()
        .strip_suffix(FIRST_PUT.as_bytes())
        .unwrap();
    assert_eq!(
        unpack(
            upload,
            "\x1b_Ga=t,f=24,s=16384,v=1,i=1,o=z,q=2,m=",
            "\x1b_Gq=2,m="
        ),
        pixels
    );
    drain(&mut stream);
    let patch = PixelRect {
        x: 1,
        y: 0,
        width: 8192,
        height: 1,
    };
    pixels.fill(0);
    let data = noise(3 * 4096);
    pixels
        .split_at_mut(3)
        .1
        .split_at_mut(data.len())
        .0
        .copy_from_slice(&data);
    let image = frame(PixelFormat::Rgb888, &pixels);
    stream
        .present(id, image, Damage::Rectangles(&[patch]))
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let mut wire = stream.pending_bytes().split_at(100).0.to_vec();
    stream.advance(wire.len()).unwrap();
    stream
        .submit(id, image, Damage::Full, Backpressure::KeepLatest)
        .unwrap();
    stream.write_to(&mut wire).unwrap();
    assert_eq!(
        unpack(
            &wire,
            "\x1b_Ga=f,i=1,r=1,X=1,x=1,y=0,f=24,s=8192,v=1,o=z,q=2,m=",
            "\x1b_Ga=f,q=2,m="
        ),
        pixels.split_at(3).1.split_at(3 * 8192).0
    );
    assert_eq!(stream.statistics().partial_updates, 1);
    stream
        .next_presentation()
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(stream.pending_bytes(), full(Compression::Fast, &pixels));
}

#[test]
fn mixed_edits_can_fall_back_to_a_single_compressed_upload() {
    let pixels = [17; 3 * 1024];
    let image = frame(PixelFormat::Rgb888, &pixels);
    let (mut stream, id) = setup(Compression::Auto);
    encode(&mut stream, id, image).unwrap();
    let expected = stream.pending_bytes().to_vec();
    drain(&mut stream);
    let patches = [(0, 1), (2, 200), (512, 200), (1023, 1)].map(|(x, width)| PixelRect {
        x,
        y: 0,
        width,
        height: 1,
    });
    for limit in [usize::MAX, expected.len()] {
        stream
            .set_limits(Limits {
                max_output_bytes: limit,
                ..Limits::default()
            })
            .unwrap();
        stream
            .present(id, image, Damage::Rectangles(&patches))
            .unwrap()
            .unwrap()
            .encode()
            .unwrap();
        if limit == usize::MAX {
            let commands = str::from_utf8(stream.pending_bytes()).unwrap();
            assert_eq!(commands.matches("a=f,").count(), 4);
            assert_eq!(commands.matches("o=z,").count(), 2);
        } else {
            assert_eq!(stream.pending_bytes(), expected);
        }
        drain(&mut stream);
    }
    assert_eq!(stream.statistics().partial_updates, 1);
    assert_eq!(stream.statistics().full_updates, 2);
    assert_eq!(stream.statistics().commands, 10);
}
