//! Compare the bytes delivered after a short write with uninterrupted output.
#[path = "../../tests/support/mod.rs"]
mod support;

use super::{CELL, FRAMES, LAYOUT, Pixel, Result, Scene, generate, select, setup};
use graphitty::{Backend, Backpressure, Damage, FrameView};
use std::io::{self, ErrorKind, Write};

fn sprite(pixels: &mut [Pixel], tick: u32) -> Result<FrameView<'_>> {
    generate(Scene::Sprite, tick, pixels);
    Ok(FrameView::new(LAYOUT, pixels.as_flattened(), None)?)
}

// The final update is a delta from frame 1, so render both on the same stream.
fn reference(backend: Backend) -> Result<(Vec<u8>, Vec<u8>)> {
    let (mut stream, id, mut pixels) =
        setup(select(backend, CELL)?, Scene::Sprite, &mut io::sink())?;
    let mut render = |tick| -> Result<Vec<u8>> {
        stream
            .present(id, sprite(&mut pixels, tick)?, Damage::Auto)?
            .ok_or("missing reference update")?
            .encode()?;
        let mut bytes = Vec::new();

        stream.write_to(&mut bytes)?;

        Ok(bytes)
    };

    Ok((render(1)?, render(FRAMES)?))
}

fn measure(backend: Backend, policy: Backpressure, first: &[u8], latest: &[u8]) -> Result<()> {
    let (mut stream, id, mut pixels) =
        setup(select(backend, CELL)?, Scene::Sprite, &mut io::sink())?;
    let before = stream.statistics();
    let mut writer = support::Writer {
        steps: [Ok(1), Err(ErrorKind::WouldBlock.into())].into(),
        ..support::Writer::default()
    };
    stream.submit(id, sprite(&mut pixels, 1)?, Damage::Auto, policy)?;
    stream
        .next_presentation()?
        .ok_or("missing first update")?
        .encode()?;
    // The stream's peak_queued_bytes includes the initial full draw.
    let mut peak = stream.statistics().queued_bytes;

    match stream.write_to(&mut writer) {
        Err(error) if error.kind() == ErrorKind::WouldBlock => {}
        Err(error) => return Err(error.into()),
        Ok(()) => return Err("writer did not stall".into()),
    }

    for tick in 2..=FRAMES {
        stream.submit(id, sprite(&mut pixels, tick)?, Damage::Auto, policy)?;
    }

    if writer.received.len() != 1 || stream.statistics().transmitted != before.transmitted {
        return Err("expected one byte and no complete frames during the stall".into());
    }

    stream.write_to(&mut writer)?;
    while let Some(update) = stream.next_presentation()? {
        update.encode()?;
        peak = peak.max(stream.statistics().queued_bytes);
        stream.write_to(&mut writer)?;
    }

    let last_frame = match writer.received.strip_prefix(first) {
        Some([]) => 1,
        Some(rest) if rest == latest => FRAMES,
        _ => return Err("resumed output differs from uninterrupted rendering".into()),
    };
    let stats = stream.statistics();
    let frames = stats.submitted.strict_sub(before.submitted);
    let bytes = stats.bytes_written.strict_sub(before.bytes_written);
    let drops = stats.dropped.strict_sub(before.dropped);
    let transmitted = stats.transmitted.strict_sub(before.transmitted);
    if usize::try_from(bytes)? != writer.received.len() || stats.queued_bytes != 0 {
        return Err("byte counters disagree with the drained writer".into());
    }

    writeln!(
        io::stderr(),
        "{backend:?},Sprite,{policy:?},{frames},{bytes},{drops},{peak},{transmitted},{last_frame}"
    )?;

    Ok(())
}

pub(super) fn run(backends: &[Backend]) -> Result<()> {
    writeln!(
        io::stderr(),
        "backend,scene,policy,frames,bytes,drops,peak_bytes,transmitted,last_frame"
    )?;

    for &backend in backends {
        let (first, latest) = reference(backend)?;
        for policy in [Backpressure::KeepLatest, Backpressure::DropNewest] {
            measure(backend, policy, &first, &latest)?;
        }
    }

    Ok(())
}
