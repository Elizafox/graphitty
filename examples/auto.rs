//! Run `cargo run --example auto` to replay probe replies without a live terminal.
//! The application knows which settings its terminals use. The probe tells it
//! which graphics protocols answered on this connection.

use graphitty::{
    BackendCapabilities, Capabilities, ColourDepth, Confinement, PlacementSupport, Probe,
    ProbeReport, Requirement, Support,
};
use std::error::Error;
use std::io::{self, Write};

fn capabilities(report: ProbeReport) -> Capabilities {
    // All our terminals have 256-colour text and single-column block glyphs.
    let text = BackendCapabilities {
        colour_depth: ColourDepth::Colours256,
        placement: PlacementSupport::Cells,
        partial_updates: true,
        cleanup: false,
        confinement: Confinement::Strict,
    };
    // We have checked placement IDs and C=1 on our Kitty terminals and
    // reserved their image IDs. We haven't checked frame editing.
    let kitty = BackendCapabilities {
        colour_depth: ColourDepth::TrueColour,
        partial_updates: false,
        ..text
    };
    // Our SIXEL terminals draw at the cursor with 16 registers. We haven't
    // checked whether changing a register recolours earlier images.
    let sixel = BackendCapabilities {
        colour_depth: ColourDepth::Colours16,
        partial_updates: false,
        confinement: Confinement::BestEffort,
        ..text
    };
    Capabilities {
        cell_metrics: report.cell_metrics,
        kitty: (report.kitty == Support::Supported).then_some(kitty),
        sixel: (report.sixel == Support::Supported).then_some(sixel),
        half_blocks: Some(text),
        ..Capabilities::default()
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let replies: &[(&str, &[u8])] = &[
        (
            "Both protocols",
            b"\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t\x1b[?62;4c",
        ),
        ("SIXEL with cell size", b"\x1b[6;16;8t\x1b[?62;4c"),
        ("SIXEL alone", b"\x1b[?62;4c"),
        ("No replies", b""),
    ];
    let mut output = io::stdout().lock();
    writeln!(output, "{:<24}{:<16}Strict confinement", "Replies", "Any")?;
    for &(label, bytes) in replies {
        let mut probe = Probe::new(31.try_into()?);
        let mut input = Vec::new();
        // On a live connection, write probe.queries() once, feed each read
        // until the deadline, and pass unrelated input to the event loop.
        probe.feed(bytes, &mut input);
        let terminal = capabilities(probe.finish(&mut input));
        let any = terminal.select_auto(&[])?;
        let strict = terminal.select_auto(&[Requirement::StrictConfinement])?;
        let name = format!("{:?}", any.backend());
        writeln!(output, "{label:<24}{name:<16}{:?}", strict.backend())?;
    }
    Ok(())
}
