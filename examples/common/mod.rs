use graphitty::{
    Backend, BackendCapabilities, Capabilities, ColourDepth, Confinement, PlacementSupport,
    Requirement, SurfaceStream,
};
use std::error::Error;

pub(super) fn text_stream() -> Result<SurfaceStream, Box<dyn Error>> {
    // The host knows this terminal uses single-cell UTF-8 block glyphs,
    // absolute cursor positioning and true colour. No input or probe needed.
    let capabilities = Capabilities {
        half_blocks: Some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup: true,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let backend = capabilities.select(
        Backend::HalfBlocks,
        &[Requirement::MinimumColourDepth(ColourDepth::TrueColour)],
    )?;

    Ok(SurfaceStream::with_backend(backend)?)
}
