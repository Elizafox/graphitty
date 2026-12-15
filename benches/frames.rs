//! Release throughput and paced PTY measurements. See benches/README.md.
use graphitty::{
    Alignment, Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect, ColourDepth,
    Confinement, Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale, Surface,
    SurfaceId, SurfaceStream,
};
use std::error::Error;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

const WIDTH: usize = 160;
const HEIGHT: usize = 144;
const FRAMES: u32 = 300;
type Pixel = [u8; 3];
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scene {
    Static,
    Sprite,
    Scroll,
    Noise,
}

const SCENES: [Scene; 4] = [Scene::Static, Scene::Sprite, Scene::Scroll, Scene::Noise];

fn generate(scene: Scene, tick: u32, pixels: &mut [Pixel]) {
    let frame = (tick as usize).strict_mul(2);
    match scene {
        Scene::Static | Scene::Scroll => {
            let shift = if scene == Scene::Scroll { frame } else { 0 };
            for (y, row) in pixels.as_chunks_mut::<WIDTH>().0.iter_mut().enumerate() {
                for (x, pixel) in row.iter_mut().enumerate() {
                    *pixel = if ((x.strict_add(shift) / 8) ^ (y / 8)).is_multiple_of(2) {
                        [32, 48, 96]
                    } else {
                        [240, 176, 72]
                    };
                }
            }
        }
        Scene::Sprite => {
            pixels.fill([16, 24, 32]);
            let left = (frame % 288).abs_diff(144);
            for row in pixels
                .as_chunks_mut::<WIDTH>()
                .0
                .iter_mut()
                .skip(64)
                .take(16)
            {
                row.split_at_mut(left)
                    .1
                    .split_at_mut(16)
                    .0
                    .fill([255, 80, 48]);
            }
        }
        Scene::Noise => {
            let mut state = tick.strict_add(1);
            for pixel in pixels.iter_mut() {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let [r, g, b, _] = state.to_le_bytes();
                *pixel = [r, g, b];
            }
        }
    }
    // One white sync cell and nine Gray-code bits. Only one bit changes per
    // tick, even if an observer sees a transfer partway through repainting.
    let gray = tick ^ (tick >> 1);
    for row in pixels.as_chunks_mut::<WIDTH>().0.iter_mut().rev().take(4) {
        for (bit, pair) in row.as_chunks_mut::<2>().0.iter_mut().take(10).enumerate() {
            let lit = (gray << 1 | 1) & (1 << bit) != 0;
            pair.fill(if lit { [255; 3] } else { [0; 3] });
        }
    }
}

fn setup(backend: Backend, cell: CellMetrics) -> Result<(SurfaceStream, SurfaceId)> {
    let text = backend.samples_per_cell().is_some();
    let features = BackendCapabilities {
        colour_depth: if backend == Backend::Sixel {
            ColourDepth::Colours16
        } else {
            ColourDepth::TrueColour
        },
        placement: PlacementSupport::Cells,
        partial_updates: true,
        cleanup: false,
        confinement: Confinement::Strict,
    };
    let caps = Capabilities {
        cell_metrics: (!text).then_some(cell),
        half_blocks: Some(features),
        quadrants: Some(features),
        sextants: Some(features),
        octants: Some(features),
        braille: Some(features),
        coloured_spaces: Some(features),
        kitty: Some(features),
        sixel: Some(features),
    };
    let mut stream = SurfaceStream::with_backend(caps.select(backend, &[])?)?;
    let (columns, rows, scale) = if text {
        (80, 36, Scale::Stretch)
    } else {
        (
            WIDTH.div_ceil(cell.width),
            HEIGHT.div_ceil(cell.height),
            Scale::Native,
        )
    };
    let mut surface = Surface::new(
        CellRect {
            column: 0,
            row: 0,
            columns,
            rows,
        },
        scale,
    );
    surface.horizontal = Alignment::Start;
    surface.vertical = Alignment::Start;
    let id = stream.add_surface(surface)?;
    Ok((stream, id))
}

fn measure(
    backend: Backend,
    cell: CellMetrics,
    scene: Scene,
    paced: bool,
    output: &mut impl Write,
) -> Result<()> {
    let (mut stream, id) = setup(backend, cell)?;
    let layout = FrameLayout {
        width: WIDTH,
        height: HEIGHT,
        stride: WIDTH * 3,
        format: PixelFormat::Rgb888,
    };
    let mut pixels = vec![[0; 3]; WIDTH * HEIGHT];
    generate(scene, 0, &mut pixels);
    let initial = FrameView::new(layout, pixels.as_flattened(), None)?;
    stream
        .present(id, initial, Damage::Full)?
        .ok_or("missing initial presentation")?
        .encode()?;
    stream.write_to(output)?;
    output.flush()?;
    if paced {
        // The observer starts the clock only once it sees the baseline.
        io::stdin().read_exact(&mut [0])?;
    }
    let before = stream.statistics();
    let mut encoding = Duration::ZERO;
    let mut peak = 0;
    let damage = if scene == Scene::Noise {
        Damage::Full
    } else {
        Damage::Auto
    };
    let start = Instant::now();
    for tick in 1..=FRAMES {
        if scene != Scene::Static {
            generate(scene, tick, &mut pixels);
        }
        let frame = FrameView::new(layout, pixels.as_flattened(), None)?;
        let begin = Instant::now();
        if let Some(update) = stream.present(id, frame, damage)? {
            update.encode()?;
        }
        encoding = encoding.saturating_add(begin.elapsed());
        peak = peak.max(stream.pending_bytes().len());
        stream.write_to(output)?;
        output.flush()?;
        if paced {
            let due = Duration::from_secs_f64(f64::from(tick) / 60.0);
            if let Some(delay) = due.checked_sub(start.elapsed()) {
                std::thread::sleep(delay);
            }
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let stats = stream.statistics();
    let transmitted = u32::try_from(stats.transmitted.strict_sub(before.transmitted))?;
    let bytes = stats.bytes_written.strict_sub(before.bytes_written);
    let commands = stats.commands.strict_sub(before.commands);
    let dropped = stats.dropped.strict_sub(before.dropped);
    let micros = encoding.as_secs_f64() * 1e6 / f64::from(FRAMES);
    let fps = f64::from(transmitted) / elapsed;
    writeln!(
        io::stderr(),
        "{backend:?},{scene:?},{FRAMES},{micros:.2},{bytes},{commands},{peak},{dropped},{transmitted},{elapsed:.6},{fps:.2}"
    )?;
    Ok(())
}

fn main() -> Result<()> {
    let backends = [
        Backend::HalfBlocks,
        Backend::Quadrants,
        Backend::Sextants,
        Backend::Octants,
        Backend::Braille,
        Backend::ColouredSpaces,
        Backend::Kitty,
        Backend::Sixel,
    ];
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, protocol, width, height, workload] = args.as_slice() {
        if mode != "--terminal" {
            return Err("expected --terminal".into());
        }
        let backend = backends
            .into_iter()
            .find(|b| format!("{b:?}") == *protocol)
            .ok_or("unknown backend")?;
        let scene = SCENES
            .into_iter()
            .find(|s| format!("{s:?}") == *workload)
            .ok_or("unknown scene")?;
        let cell = CellMetrics {
            width: width.parse()?,
            height: height.parse()?,
        };
        return measure(backend, cell, scene, true, &mut io::stdout().lock());
    }
    if args == ["--bench"] {
        writeln!(
            io::stderr(),
            "backend,scene,frames,encode_us,bytes,commands,peak_bytes,drops,transmitted,seconds,tx_fps"
        )?;
        for backend in backends {
            for scene in SCENES {
                measure(
                    backend,
                    CellMetrics {
                        width: 6,
                        height: 13,
                    },
                    scene,
                    false,
                    &mut io::sink(),
                )?;
            }
        }
    }
    Ok(())
}
