//! Run in a fresh terminal. Only --kitty and --sixel draw at absolute positions.
//! The Unix probe consumes input for a short interval. Use --samples to skip it.

use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement, Damage,
    FrameLayout, FrameView, PixelFormat, PlacementSupport, ProbeReport, Scale, Support, Surface,
    SurfaceStream,
};
use std::error::Error;
use std::io::{self, IsTerminal, Write};

const USAGE: &str = "cargo run --example diagnose [-- --samples | --kitty | --sixel]";

#[cfg(unix)]
fn query(out: &mut impl Write) -> Result<ProbeReport, Box<dyn Error>> {
    use graphitty::Probe;
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut input = io::stdin();
    if !input.is_terminal() {
        return Err("the probe needs a terminal on stdin. Use --samples to skip it".into());
    }

    let mut probe = Probe::new(31.try_into()?).with_background_query();
    // Keep the opaque settings string so flags unknown to the application
    // (including extra control bits set by xterm) survive the round trip.
    let saved = Command::new("stty")
        .arg("-g")
        .stdin(Stdio::inherit())
        .output()?;
    if !saved.status.success() {
        return Err("could not read terminal settings with stty".into());
    }
    let settings = std::str::from_utf8(&saved.stdout)?.trim();
    // Restore the terminal even if writing a query or reading a reply fails.
    let result = (|| -> io::Result<ProbeReport> {
        // Let read return after one tenth of a second without input.
        let status = Command::new("stty")
            .args([
                "-echo", "-icanon", "-isig", "-ixon", "min", "0", "time", "1",
            ])
            .status()?;
        if !status.success() {
            return Err(io::Error::other(
                "could not prepare the terminal for probing",
            ));
        }
        out.write_all(&probe.queries())?;
        out.flush()?;
        let start = Instant::now();
        let mut buf = [0; 512];
        let mut unrelated = Vec::new();
        while start.elapsed() < Duration::from_millis(300) {
            let n = input.read(&mut buf)?;
            probe.feed(buf.split_at(n).0, &mut unrelated);
            // This standalone example has no input handler. Never print
            // keystrokes or unrecognised terminal control sequences.
            unrelated.clear();
        }
        Ok(probe.finish(&mut unrelated))
    })();
    if !Command::new("stty").arg(settings).status()?.success() {
        return Err("could not restore terminal settings".into());
    }
    Ok(result?)
}

fn samples(out: &mut impl Write) -> io::Result<()> {
    write!(out, "16 colours   ")?;
    for colour in (40..=47).chain(100..=107) {
        write!(out, "\x1b[{colour}m ")?;
    }
    write!(out, "\x1b[0m\n256 colours  ")?;
    for colour in (232..=255).step_by(2) {
        write!(out, "\x1b[48;5;{colour}m  ")?;
    }
    write!(out, "\x1b[0m\nTrue colour  ")?;
    for red in (0..=255_u8).step_by(11) {
        write!(out, "\x1b[48;2;{red};64;{}m ", 255_u8.strict_sub(red))?;
    }
    writeln!(out, "\x1b[0m\n\nThe bars should line up.")?;
    for (name, glyphs) in [
        ("Spaces", "\x1b[44m    \x1b[42m    \x1b[0m"),
        ("Half-blocks", "▀▄▀▄▀▄▀▄"),
        ("Quadrants", "▘▝▗▖▚▞▛▟"),
        ("Sextants", "🬀🬁🬂🬃🬄🬅🬆🬇"),
        (
            "Octants",
            "\u{1cd00}\u{1cd01}\u{1cd02}\u{1cd03}\u{1cd04}\u{1cd05}\u{1cd06}\u{1cd07}",
        ),
        ("Braille", "⠁⠂⠄⡀⢀⠠⠐⠈"),
    ] {
        writeln!(out, "{name:<13}|{glyphs}|")?;
    }
    Ok(())
}

fn check_border(
    out: &mut impl Write,
    report: ProbeReport,
    backend: Backend,
) -> Result<(), Box<dyn Error>> {
    let features = BackendCapabilities {
        colour_depth: ColourDepth::TrueColour,
        placement: PlacementSupport::Cells,
        partial_updates: false,
        cleanup: false,
        confinement: Confinement::BestEffort,
    };
    let mut caps = Capabilities {
        cell_metrics: report.cell_metrics,
        ..Capabilities::default()
    };
    match backend {
        Backend::Kitty if report.kitty == Support::Supported => caps.kitty = Some(features),
        Backend::Sixel if report.sixel == Support::Supported => {
            let cell = report
                .cell_metrics
                .ok_or("SIXEL requires a reported cell size")?;
            if cell.width > 256 || cell.height > 256 {
                return Err("reported cell size too large for this check".into());
            }
            caps.sixel = Some(BackendCapabilities {
                colour_depth: ColourDepth::Colours16,
                ..features
            });
        }
        _ => return Err("the probe did not confirm the requested protocol".into()),
    }
    let selected = caps.select(backend, &[])?;
    let mut stream = if backend == Backend::Kitty {
        SurfaceStream::with_kitty_ids(selected, 42..=42)?
    } else {
        SurfaceStream::with_backend(selected)?
    };
    let cells = CellRect {
        column: 2,
        row: 2,
        columns: 8,
        rows: 2,
    };
    let mut surface = Surface::new(cells, Scale::Stretch);
    surface.confinement = Confinement::BestEffort;
    let id = stream.add_surface(surface)?;
    let layout = FrameLayout {
        width: 160,
        height: 80,
        stride: 480,
        format: PixelFormat::Rgb888,
    };
    let pixels = vec![[255, 0, 0]; 160 * 80];
    let frame = FrameView::new(layout, pixels.as_flattened(), None)?;
    if let Some(update) = stream.present(id, frame, Damage::Full)? {
        update.encode()?;
        out.write_all(
            b"\x1b[2;2H+--------+\x1b[3;2H|        |\x1b[4;2H|        |\x1b[5;2H+--------+",
        )?;
        stream.write_to(out)?;
        writeln!(out, "\x1b[7;1HLook for solid red inside an intact border.")?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mode = match args.as_slice() {
        [] => "",
        [arg] => arg.as_str(),
        _ => return Err(USAGE.into()),
    };
    let mut out = io::stdout().lock();
    let backend = match mode {
        "" | "--samples" => None,
        "--kitty" => Some(Backend::Kitty),
        "--sixel" => Some(Backend::Sixel),
        "-h" | "--help" => {
            writeln!(out, "{USAGE}")?;
            writeln!(
                out,
                "Use a fresh terminal. Live checks require Unix and stty."
            )?;
            writeln!(
                out,
                "--samples skips the probe. --kitty and --sixel draw in the top left."
            )?;
            return Ok(());
        }
        _ => return Err(USAGE.into()),
    };
    if !out.is_terminal() {
        return Err("run this example with stdout connected to a terminal".into());
    }
    #[cfg(unix)]
    let report = if mode == "--samples" {
        None
    } else {
        Some(query(&mut out)?)
    };
    #[cfg(not(unix))]
    let report: Option<ProbeReport> = {
        if backend.is_some() {
            return Err("live graphics checks require Unix and stty".into());
        }
        if mode != "--samples" {
            writeln!(out, "Live probe unavailable on this platform.")?;
        }
        None
    };
    if let Some(report) = report {
        if let Some(backend) = backend {
            check_border(&mut out, report, backend)?;
        }
        writeln!(out, "Kitty {:?}, SIXEL {:?}", report.kitty, report.sixel)?;
        if let Some(cell) = report.cell_metrics {
            writeln!(out, "Cell size {}×{} pixels", cell.width, cell.height)?;
        } else {
            writeln!(out, "Cell size unknown")?;
        }
        if let Some([r, g, b]) = report.background {
            writeln!(out, "Background #{r:02x}{g:02x}{b:02x}")?;
        } else {
            writeln!(out, "Background unknown")?;
        }
    }
    if backend.is_none() {
        samples(&mut out)?;
    }
    out.flush()?;
    Ok(())
}

#[test]
fn graphics_need_confirmation_before_writing_anything() {
    let mut out = Vec::new();
    let report = ProbeReport {
        sixel: Support::Supported,
        ..ProbeReport::default()
    };
    assert!(check_border(&mut out, report, Backend::Kitty).is_err());
    assert!(check_border(&mut out, report, Backend::Sixel).is_err());
    assert!(out.is_empty());
}
