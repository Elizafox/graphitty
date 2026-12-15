/// A nearest-neighbour axis. Inverse boundaries select precisely the samples
/// falling inside a source interval, with ties going to the higher pixel.
pub(crate) struct Axis {
    pub(crate) source: usize,
    pub(crate) samples: usize,
}

impl Axis {
    pub(crate) const fn pixel(&self, sample: usize) -> usize {
        if self.samples == self.source {
            return sample;
        }
        let source = self.source as u128;
        (source
            .strict_mul(sample as u128)
            .strict_add(source / 2)
            .strict_div(self.samples as u128)) as usize
    }

    pub(crate) const fn boundary(&self, pixel: usize) -> usize {
        let source = self.source as u128;
        ((self.samples as u128)
            .strict_mul(pixel as u128)
            .strict_add(source.strict_sub(1) / 2)
            .strict_div(source)) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::Axis;

    #[test]
    fn damage_intervals_select_exactly_the_samples_of_each_source_pixel() {
        for source in 1..=32 {
            for samples in 1..=32 {
                let axis = Axis { source, samples };
                for pixel in 0..source {
                    let affected = axis.boundary(pixel)..axis.boundary(pixel.strict_add(1));
                    let sampled = (0..samples).filter(|&i| axis.pixel(i) == pixel);
                    assert!(
                        affected.eq(sampled),
                        "source {source}, samples {samples}, pixel {pixel}"
                    );
                }
            }
        }
    }
}
