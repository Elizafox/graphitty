//! Run with `cargo run --example nonblocking` in an empty 36×12 or larger terminal.
//! Draw two indexed images over one bounded transport. Only the receiver uses stdout.

mod common;

use graphitty::{
    Backpressure, CellRect, Damage, FrameLayout, Framebuffer, PixelFormat, Scale, Surface,
    SurfaceStream,
};
use std::error::Error;
use std::io::{self, Write};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};

fn scene() -> Result<SurfaceStream, Box<dyn Error>> {
    let mut stream = common::text_stream()?;
    let layout = FrameLayout {
        width: 8,
        height: 8,
        stride: 8,
        format: PixelFormat::Indexed8,
    };
    let heart = "........\
                 .##..##.\
                 ########\
                 ########\
                 .######.\
                 ..####..\
                 ...##...\
                 ........";
    for (column, colour, background) in [
        (1, [255, 80, 110, 255], [24, 20, 48]),
        (19, [40, 210, 235, 255], [8, 42, 48]),
    ] {
        let cells = CellRect {
            column,
            row: 1,
            columns: 16,
            rows: 8,
        };
        let mut surface = Surface::new(cells, Scale::Stretch);

        surface.background = background;

        let id = stream.add_surface(surface)?;
        let indices = heart.bytes().map(|b| u8::from(b == b'#')).collect();
        // Transparent dots show each surface's own background.
        let palette = vec![[0; 4], colour];
        let image = Framebuffer::new(layout, indices, Some(palette))?;

        // The framebuffer owns both vectors. Once submitted, it can be dropped
        // even if this surface is still waiting behind another transfer.
        stream.submit(id, image.view(), Damage::Auto, Backpressure::KeepLatest)?;
    }

    Ok(stream)
}

// Return to the event loop on backpressure, keeping the exact unsent suffix.
// A socket writer would advance by its write count and yield on WouldBlock.
fn on_writable(
    stream: &mut SurfaceStream,
    sender: &SyncSender<Vec<u8>>,
) -> Result<(), Box<dyn Error>> {
    loop {
        if stream.pending_bytes().is_empty() {
            let Some(update) = stream.next_presentation()? else {
                return Ok(());
            };
            update.encode()?;
            continue;
        }

        let bytes = stream.pending_bytes();
        let (chunk, _) = bytes.split_at(bytes.len().min(64));
        match sender.try_send(chunk.to_vec()) {
            Ok(()) => stream.advance(chunk.len())?,
            Err(TrySendError::Full(_)) => return Ok(()),
            Err(error @ TrySendError::Disconnected(_)) => return Err(error.into()),
        }
    }
}

fn relay(stream: &mut SurfaceStream, output: &mut impl Write) -> Result<(), Box<dyn Error>> {
    let (sender, receiver) = sync_channel(1);
    while stream.waiting_count() != 0 || !stream.pending_bytes().is_empty() {
        on_writable(stream, &sender)?;
        // Consuming the packet makes the channel writable again.
        for packet in receiver.try_iter() {
            output.write_all(&packet)?;
        }
    }

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut output = io::stdout().lock();
    relay(&mut scene()?, &mut output)?;
    output.write_all(b"\x1b[11;1H")?;
    output.flush()?;
    Ok(())
}

#[test]
fn bounded_channel_preserves_both_transfers() -> Result<(), Box<dyn Error>> {
    let mut blocking = scene()?;
    let mut expected = Vec::new();
    while let Some(update) = blocking.next_presentation()? {
        update.encode()?;
        blocking.write_to(&mut expected)?;
    }

    let mut stream = scene()?;
    let mut received = Vec::new();

    relay(&mut stream, &mut received)?;

    assert_eq!(stream.statistics().transmitted, 2);
    assert_eq!(received, expected);

    Ok(())
}
