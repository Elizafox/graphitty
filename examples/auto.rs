//! Replay probe replies to compare selection policies without a live terminal.
//! The application supplies the connection type, font coverage, and colour depth.
use graphitty::{
    Backend, BackendCapabilities, Capabilities, ColourDepth, Confinement, PlacementSupport, Probe,
    ProbeReport, Requirement, SelectionError, Support,
};
use std::error::Error;
use std::io::{self, Write};

#[derive(Clone, Copy)]
enum Connection {
    Direct,
    Multiplexer,
}

fn capabilities(
    report: ProbeReport,
    connection: Connection,
    colour_depth: ColourDepth,
    half_blocks: bool,
) -> Capabilities {
    // All our profiles support cursor positioning, ECH, and single-column
    // spaces. Only some fonts have both half-blocks.
    let text = BackendCapabilities {
        colour_depth,
        placement: PlacementSupport::Cells,
        partial_updates: true,
        cleanup: true,
        confinement: Confinement::Strict,
    };
    let mut terminal = Capabilities {
        cell_metrics: report.cell_metrics,
        half_blocks: half_blocks.then_some(text),
        coloured_spaces: Some(text),
        ..Capabilities::default()
    };

    // tmux can advertise SIXEL even when the outer terminal shows a
    // placeholder. We haven't verified graphics through a multiplexer.
    if matches!(connection, Connection::Direct) {
        // Our direct Kitty connections have verified placement IDs, C=1,
        // and visible cleanup. Frame edits vary across terminals.
        terminal.kitty = (report.kitty == Support::Supported).then_some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            partial_updates: false,
            ..text
        });
        // Our direct SIXEL connections draw at the cursor, but some
        // erase adjacent cells or share colour registers between images.
        terminal.sixel = (report.sixel == Support::Supported).then_some(BackendCapabilities {
            colour_depth: ColourDepth::Colours16,
            partial_updates: false,
            cleanup: false,
            confinement: Confinement::BestEffort,
            ..text
        });
    }
    terminal
}

// select_auto tries Kitty, SIXEL, and half-blocks. Add spaces for unknown fonts.
const ORDER: &[Backend] = &[
    Backend::Kitty,
    Backend::Sixel,
    Backend::HalfBlocks,
    Backend::ColouredSpaces,
];
const TUI: &[Requirement] = &[Requirement::StrictConfinement, Requirement::Cleanup];

fn main() -> Result<(), Box<dyn Error>> {
    use ColourDepth::{Colours16, TrueColour};
    use Connection::{Direct, Multiplexer};

    let both = b"\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t\x1b[?62;4c".as_slice();
    let sixel = b"\x1b[6;16;8t\x1b[?62;4c".as_slice();
    let profiles = [
        ("Both protocols", Direct, TrueColour, true, both),
        ("SIXEL with cell size", Direct, TrueColour, true, sixel),
        ("SIXEL alone", Direct, TrueColour, true, b"\x1b[?62;4c"),
        ("tmux", Multiplexer, TrueColour, true, sixel),
        ("Screen", Multiplexer, Colours16, true, b""),
        ("Unknown font", Direct, Colours16, false, b""),
    ];
    let mut output = io::stdout().lock();
    writeln!(
        output,
        "{:<24}{:<16}{:<18}Strict + cleanup",
        "Connection", "Text depth", "Auto"
    )?;
    for (label, connection, depth, blocks, replies) in profiles {
        let mut probe = Probe::new(31.try_into()?);
        let mut input = Vec::new();
        probe.feed(replies, &mut input);
        let terminal = capabilities(probe.finish(&mut input), connection, depth, blocks);
        let auto = match terminal.select_auto(&[]) {
            Ok(selected) => format!("{:?}", selected.backend()),
            Err(SelectionError::NoMatch(_)) => String::from("No match"),
            Err(error) => return Err(error.into()),
        };
        let tui = terminal.select_preferred(ORDER, TUI)?;
        writeln!(
            output,
            "{label:<24}{:<16}{auto:<18}{:?}",
            format!("{depth:?}"),
            tui.backend()
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use graphitty::CellMetrics;

    #[test]
    fn same_sixel_reply_can_require_different_choices() {
        let report = ProbeReport {
            sixel: Support::Supported,
            cell_metrics: Some(CellMetrics {
                width: 8,
                height: 16,
            }),
            ..ProbeReport::default()
        };
        let direct = capabilities(report, Connection::Direct, ColourDepth::TrueColour, true);
        assert_eq!(direct.select_auto(&[]).unwrap().backend(), Backend::Sixel);
        assert_eq!(
            direct.select_preferred(ORDER, TUI).unwrap().backend(),
            Backend::HalfBlocks
        );
        let tmux = capabilities(
            report,
            Connection::Multiplexer,
            ColourDepth::TrueColour,
            true,
        );
        assert_eq!(
            tmux.select_auto(&[]).unwrap().backend(),
            Backend::HalfBlocks
        );

        let mux = capabilities(
            report,
            Connection::Multiplexer,
            ColourDepth::Colours16,
            false,
        );
        assert!(matches!(
            mux.select_auto(&[]),
            Err(SelectionError::NoMatch(_))
        ));
        let selected = mux.select_preferred(ORDER, TUI).unwrap();
        assert_eq!(selected.backend(), Backend::ColouredSpaces);
        assert_eq!(selected.features().colour_depth, ColourDepth::Colours16);
    }
}
