use graphitty::{
    Backend, BackendCapabilities, Capabilities, ColourDepth, Confinement, PlacementSupport,
    SelectedBackend,
};
use std::error::Error;

pub(super) fn text_backend(
    name: &str,
    usage: &'static str,
) -> Result<SelectedBackend, Box<dyn Error>> {
    let mode = match name {
        "spaces" => Backend::ColouredSpaces,
        "half-blocks" => Backend::HalfBlocks,
        "quadrants" => Backend::Quadrants,
        "sextants" => Backend::Sextants,
        "octants" => Backend::Octants,
        "braille" => Backend::Braille,
        _ => return Err(usage.into()),
    };
    // Choose a mode whose glyphs occupy one column in your terminal.
    let text = Some(BackendCapabilities {
        colour_depth: ColourDepth::TrueColour,
        placement: PlacementSupport::Cells,
        partial_updates: true,
        cleanup: false,
        confinement: Confinement::Strict,
    });
    let terminal = Capabilities {
        half_blocks: text,
        quadrants: text,
        sextants: text,
        octants: text,
        braille: text,
        coloured_spaces: text,
        ..Capabilities::default()
    };
    Ok(terminal.select(mode, &[])?)
}
