type Rgb = [u8; 3];

pub(crate) fn distance(left: Rgb, right: Rgb) -> u32 {
    left.into_iter()
        .zip(right)
        .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2))
        .sum()
}

// ANSI colours are theme-dependent. Use the conventional base and bright
// RGB values as a deterministic reference for choosing their indices.
pub(crate) fn index16(rgb: Rgb) -> (u8, Rgb) {
    const PALETTE: [Rgb; 16] = [
        [0, 0, 0],
        [128, 0, 0],
        [0, 128, 0],
        [128, 128, 0],
        [0, 0, 128],
        [128, 0, 128],
        [0, 128, 128],
        [192, 192, 192],
        [128, 128, 128],
        [255, 0, 0],
        [0, 255, 0],
        [255, 255, 0],
        [0, 0, 255],
        [255, 0, 255],
        [0, 255, 255],
        [255, 255, 255],
    ];
    (0_u8..)
        .zip(PALETTE)
        .min_by_key(|(_, colour)| distance(rgb, *colour))
        .unwrap_or_default()
}

// Find the nearest colour in the 6×6×6 RGB cube by rounding each
// channel independently, then compare it with the nearest shade of
// grey. Skip the first 16 colours, because they depend on the theme.
pub(crate) fn index256(rgb: Rgb) -> (u8, Rgb) {
    let levels = rgb.map(|value| match value {
        0..=47 => 0_u8,
        48..=114 => 1,
        115..=154 => 2,
        155..=194 => 3,
        195..=234 => 4,
        _ => 5,
    });
    let cube = levels.map(|level| {
        if level == 0 {
            0
        } else {
            55_u8.strict_add(level.strict_mul(40))
        }
    });
    let sum: u16 = rgb.into_iter().map(u16::from).sum();
    // Round (mean - 8) / 10 to the nearest gray level, in 0..=23.
    let gray = (sum.saturating_sub(9) / 30).min(23) as u8;
    let value = 8_u8.strict_add(gray.strict_mul(10));
    if distance(rgb, [value; 3]) < distance(rgb, cube) {
        (232_u8.strict_add(gray), [value; 3])
    } else {
        let [red, green, blue] = levels;
        let index = 16_u8
            .strict_add(red.strict_mul(36))
            .strict_add(green.strict_mul(6))
            .strict_add(blue);
        (index, cube)
    }
}
