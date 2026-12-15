//! Backend selection and capability checks during placement.

use graphitty::{
    Backend, BackendCapabilities, Capabilities, CapabilityError, CellMetrics, CellRect,
    ColourDepth, Confinement, FrameLayout, PixelFormat, Placement, PlacementSupport, Requirement,
    Scale, SelectionError, Surface, SurfaceError, SurfaceStream,
};

const CELL: CellMetrics = CellMetrics {
    width: 8,
    height: 16,
};
const BASIC: BackendCapabilities = BackendCapabilities {
    colour_depth: ColourDepth::Colours256,
    placement: PlacementSupport::Cells,
    partial_updates: false,
    cleanup: false,
    confinement: Confinement::BestEffort,
};
const FULL: BackendCapabilities = BackendCapabilities {
    colour_depth: ColourDepth::TrueColour,
    placement: PlacementSupport::PixelOffsets,
    partial_updates: true,
    cleanup: true,
    confinement: Confinement::Strict,
};

#[test]
fn selection_uses_only_the_named_report_and_preserves_it() {
    let mut reports = Capabilities {
        cell_metrics: Some(CELL),
        half_blocks: Some(BASIC),
        kitty: Some(FULL),
        ..Capabilities::default()
    };
    assert_eq!(
        reports.select(Backend::Sixel, &[]),
        Err(CapabilityError::Unavailable(Backend::Sixel))
    );
    let requirements = [
        Requirement::MinimumColourDepth(ColourDepth::TrueColour),
        Requirement::CellMetrics,
        Requirement::PixelOffsets,
        Requirement::PartialUpdates,
        Requirement::Cleanup,
        Requirement::StrictConfinement,
    ];
    let selected = reports.select(Backend::Kitty, &requirements).unwrap();
    assert_eq!(selected.backend(), Backend::Kitty);
    assert_eq!(selected.cell_metrics(), Some(CELL));
    reports.kitty = Some(BASIC);
    assert_eq!(selected.features(), FULL);
    assert_eq!(
        reports.select(Backend::Kitty, &[]).unwrap().features(),
        BASIC
    );
    for requirement in requirements {
        if requirement != Requirement::CellMetrics {
            assert_eq!(
                reports.select(Backend::HalfBlocks, &[requirement]),
                Err(CapabilityError::Unsupported {
                    backend: Backend::HalfBlocks,
                    requirement
                })
            );
        }
    }
}

#[test]
fn no_fallback_or_implicit_partial_updates() {
    let reports = Capabilities {
        kitty: Some(BackendCapabilities {
            partial_updates: false,
            ..FULL
        }),
        half_blocks: Some(BackendCapabilities {
            partial_updates: true,
            ..BASIC
        }),
        ..Capabilities::default()
    };
    let required = [
        Requirement::PartialUpdates,
        Requirement::MinimumColourDepth(ColourDepth::Colours16),
    ];
    assert!(reports.select(Backend::HalfBlocks, &required).is_ok());
    assert_eq!(
        reports.select(Backend::Kitty, &required),
        Err(CapabilityError::Unsupported {
            backend: Backend::Kitty,
            requirement: Requirement::PartialUpdates
        })
    );
    for requirement in [Requirement::CellMetrics, Requirement::PixelOffsets] {
        assert_eq!(
            reports.select(Backend::Kitty, &[requirement]),
            Err(CapabilityError::Unsupported {
                backend: Backend::Kitty,
                requirement
            })
        );
    }
    let kitty = reports.select(Backend::Kitty, &[]).unwrap();
    assert!(kitty.supports(Requirement::Cleanup));
    assert!(!kitty.supports(Requirement::PixelOffsets));
    assert!(!kitty.supports(Requirement::CellMetrics));
    assert!(!kitty.supports(Requirement::PartialUpdates));
}

#[test]
fn automatic_selection_uses_the_first_eligible_backend() {
    let mut reports = Capabilities {
        cell_metrics: Some(CELL),
        kitty: Some(BackendCapabilities {
            cleanup: false,
            ..FULL
        }),
        sixel: Some(BackendCapabilities {
            cleanup: true,
            ..BASIC
        }),
        half_blocks: Some(BackendCapabilities {
            placement: PlacementSupport::Cells,
            ..FULL
        }),
        ..Capabilities::default()
    };
    let cases: &[(&[Requirement], Backend)] = &[
        (&[], Backend::Kitty),
        (&[Requirement::Cleanup], Backend::Sixel),
        (
            &[Requirement::Cleanup, Requirement::StrictConfinement],
            Backend::HalfBlocks,
        ),
    ];
    for &(requirements, expected) in cases {
        assert_eq!(
            reports.select_auto(requirements).unwrap(),
            reports.select(expected, requirements).unwrap()
        );
    }

    reports.kitty = None;
    assert_eq!(reports.select_auto(&[]).unwrap().backend(), Backend::Sixel);
    reports.cell_metrics = None;
    let selected = reports.select_auto(&[]).unwrap();
    assert_eq!(selected.backend(), Backend::HalfBlocks);
    assert_eq!(selected.cell_metrics(), None);
    // Explicit selection still checks only the requested features.
    assert!(reports.select(Backend::Sixel, &[]).is_ok());
}

#[test]
fn preferences_control_order_and_exclude_unlisted_backends() {
    let reports = Capabilities {
        kitty: Some(FULL),
        half_blocks: Some(BASIC),
        ..Capabilities::default()
    };
    let preferred = [Backend::HalfBlocks, Backend::Kitty];
    let selected = reports.select_preferred(&preferred, &[]).unwrap();
    assert_eq!(selected.backend(), Backend::HalfBlocks);
    let selected = reports
        .select_preferred(&preferred, &[Requirement::Cleanup])
        .unwrap();
    assert_eq!(selected.backend(), Backend::Kitty);
    assert_eq!(
        reports.select_preferred(&[Backend::Sixel], &[]),
        Err(SelectionError::NoMatch(vec![CapabilityError::Unavailable(
            Backend::Sixel
        )]))
    );
    assert_eq!(
        reports.select_preferred(&[], &[]),
        Err(SelectionError::EmptyPreferences)
    );
}

#[test]
fn automatic_selection_reports_each_rejection_in_order() {
    let reports = Capabilities {
        sixel: Some(BackendCapabilities {
            cleanup: true,
            ..BASIC
        }),
        half_blocks: Some(BASIC),
        ..Capabilities::default()
    };
    let required = [Requirement::Cleanup];
    let kitty = CapabilityError::Unavailable(Backend::Kitty);
    let sixel = CapabilityError::Unsupported {
        backend: Backend::Sixel,
        requirement: Requirement::CellMetrics,
    };
    let text = CapabilityError::Unsupported {
        backend: Backend::HalfBlocks,
        requirement: Requirement::Cleanup,
    };
    assert_eq!(
        reports.select_auto(&required),
        Err(SelectionError::NoMatch(vec![kitty, sixel, text]))
    );
    let order = [
        Backend::Sixel,
        Backend::Kitty,
        Backend::Sixel,
        Backend::HalfBlocks,
    ];
    assert_eq!(
        reports.select_preferred(&order, &required),
        Err(SelectionError::NoMatch(vec![sixel, kitty, text]))
    );
}

#[test]
fn automatic_selection_needs_a_report_even_for_half_blocks() {
    assert_eq!(
        Capabilities::default().select_auto(&[]),
        Err(SelectionError::NoMatch(vec![
            CapabilityError::Unavailable(Backend::Kitty),
            CapabilityError::Unavailable(Backend::Sixel),
            CapabilityError::Unavailable(Backend::HalfBlocks),
        ]))
    );
}

#[test]
fn automatic_selection_respects_encoder_limits_even_for_overstated_reports() {
    let reports = Capabilities {
        cell_metrics: Some(CELL),
        sixel: Some(FULL),
        half_blocks: Some(FULL),
        ..Capabilities::default()
    };
    let sixel = reports.select_auto(&[]).unwrap();
    assert_eq!(sixel.backend(), Backend::Sixel);
    assert_eq!(sixel.features().colour_depth, ColourDepth::Colours256);
    assert!(!sixel.supports(Requirement::PixelOffsets));
    let text = reports
        .select_auto(&[Requirement::MinimumColourDepth(ColourDepth::TrueColour)])
        .unwrap();
    assert_eq!(text.backend(), Backend::HalfBlocks);
    assert!(!text.supports(Requirement::PixelOffsets));
    assert!(reports.select_auto(&[Requirement::PixelOffsets]).is_err());
}

#[test]
fn minimum_colour_depth_is_inclusive() {
    for depth in [
        ColourDepth::Colours16,
        ColourDepth::Colours256,
        ColourDepth::TrueColour,
    ] {
        let reports = Capabilities {
            sixel: Some(BackendCapabilities {
                colour_depth: depth,
                ..BASIC
            }),
            ..Capabilities::default()
        };
        for (required, supported) in [
            (ColourDepth::Colours16, true),
            (ColourDepth::Colours256, depth != ColourDepth::Colours16),
            (ColourDepth::TrueColour, depth == ColourDepth::TrueColour),
        ] {
            assert_eq!(
                reports
                    .select(Backend::Sixel, &[Requirement::MinimumColourDepth(required)])
                    .is_ok(),
                supported
            );
        }
    }
}

#[test]
fn malformed_metrics_are_rejected_even_without_requirements() {
    for cell in [
        CellMetrics { width: 0, ..CELL },
        CellMetrics { height: 0, ..CELL },
    ] {
        let reports = Capabilities {
            cell_metrics: Some(cell),
            kitty: Some(FULL),
            ..Capabilities::default()
        };
        assert_eq!(
            reports.select(Backend::Kitty, &[]),
            Err(CapabilityError::InvalidMetrics)
        );
        assert_eq!(
            reports.select_auto(&[]),
            Err(SelectionError::InvalidMetrics)
        );
    }
}

#[test]
fn stream_checks_actual_origin_and_confinement_using_selected_report() {
    let reports = Capabilities {
        cell_metrics: Some(CELL),
        half_blocks: Some(BASIC),
        kitty: Some(FULL),
        ..Capabilities::default()
    };
    let cells = CellRect {
        column: 1,
        row: 2,
        columns: 2,
        rows: 2,
    };
    let mut surface = Surface::new(cells, Scale::Native);
    let frame = FrameLayout {
        width: 8,
        height: 16,
        stride: 16,
        format: PixelFormat::Gray8,
    };

    let selected = reports.select(Backend::HalfBlocks, &[]).unwrap();
    let mut output = SurfaceStream::with_backend(selected).unwrap();
    assert_eq!(output.backend(), Some(selected));
    assert_eq!(
        output.add_surface(surface),
        Err(SurfaceError::CannotConfine)
    );
    surface.confinement = Confinement::BestEffort;
    let id = output.add_surface(surface).unwrap();
    for source in [
        frame,
        FrameLayout { width: 16, ..frame },
        FrameLayout {
            height: 32,
            ..frame
        },
    ] {
        assert_eq!(
            output.placement(id, source),
            Err(SurfaceError::UnsupportedPlacement)
        );
    }
    assert_eq!(
        output.placement(
            id,
            FrameLayout {
                width: 16,
                height: 32,
                ..frame
            }
        ),
        Ok(Placement::Pixels {
            x: 8,
            y: 32,
            width: 16,
            height: 32
        })
    );

    // End alignment absorbs the inset, leaving the origin on a cell boundary.
    let mut inset = surface;
    inset.cells.column = 4;
    inset.offset.x = 2;
    inset.horizontal = graphitty::Alignment::End;
    inset.vertical = graphitty::Alignment::End;
    let id = output.add_surface(inset).unwrap();
    assert_eq!(
        output.placement(id, frame),
        Ok(Placement::Pixels {
            x: 40,
            y: 48,
            width: 8,
            height: 16
        })
    );

    let mut output =
        SurfaceStream::with_backend(reports.select(Backend::Kitty, &[]).unwrap()).unwrap();
    surface.confinement = Confinement::Strict;
    surface.offset.x = 2;
    let id = output.add_surface(surface).unwrap();
    assert_eq!(
        output.placement(id, frame),
        Ok(Placement::Pixels {
            x: 13,
            y: 40,
            width: 8,
            height: 16
        })
    );
}

#[test]
fn additional_text_backends_are_independent_and_opt_in() {
    let reports = Capabilities {
        cell_metrics: Some(CELL),
        quadrants: Some(FULL),
        sextants: Some(BASIC),
        octants: Some(FULL),
        braille: Some(BASIC),
        coloured_spaces: Some(FULL),
        ..Capabilities::default()
    };
    assert!(reports.select_auto(&[]).is_err());
    let half_only = Capabilities {
        half_blocks: Some(FULL),
        ..Capabilities::default()
    };
    for (mode, features, grid) in [
        (Backend::Quadrants, FULL, (2, 2)),
        (Backend::Sextants, BASIC, (2, 3)),
        (Backend::Octants, FULL, (2, 4)),
        (Backend::Braille, BASIC, (2, 4)),
        (Backend::ColouredSpaces, FULL, (1, 1)),
    ] {
        assert_eq!(mode.samples_per_cell(), Some(grid));
        assert_eq!(
            half_only.select(mode, &[]),
            Err(CapabilityError::Unavailable(mode))
        );
        assert_eq!(reports.select(mode, &[]).unwrap().features(), features);
        let chosen = reports.select_preferred(&[mode], &[]).unwrap();
        assert_eq!(chosen.backend(), mode);
        assert!(!chosen.supports(Requirement::PixelOffsets));
    }
    assert_eq!(
        reports
            .select_preferred(
                &[Backend::Braille, Backend::Octants],
                &[Requirement::Cleanup]
            )
            .unwrap()
            .backend(),
        Backend::Octants
    );
}
