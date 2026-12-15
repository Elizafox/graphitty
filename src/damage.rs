//! Exact source comparison before any backend-specific alignment.

use crate::{FrameView, LimitError, PixelRect, limits::check_snapshot};

const TILE: usize = 8;

pub(crate) enum Plan {
    Unchanged,
    Full,
    Regions(Vec<PixelRect>),
}

impl PixelRect {
    pub(crate) const fn right(self) -> usize {
        self.x.strict_add(self.width)
    }

    pub(crate) const fn bottom(self) -> usize {
        self.y.strict_add(self.height)
    }

    pub(crate) fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: self.right().max(other.right()).strict_sub(x),
            height: self.bottom().max(other.bottom()).strict_sub(y),
        }
    }
}

/// Join contiguous spans in place, first along rows and then down columns.
pub(crate) fn coalesce(regions: &mut Vec<PixelRect>, project: impl Fn(PixelRect) -> PixelRect) {
    regions.sort_unstable_by_key(|&rect| {
        let r = project(rect);
        (r.y, r.height, r.x)
    });
    regions.dedup_by(|next, prev| {
        let (a, b) = (project(*prev), project(*next));
        if a.y == b.y && a.height == b.height && a.right() >= b.x {
            *prev = prev.union(*next);
            true
        } else {
            false
        }
    });
    regions.sort_unstable_by_key(|&rect| {
        let r = project(rect);
        (r.x, r.width, r.y)
    });
    regions.dedup_by(|next, prev| {
        let (a, b) = (project(*prev), project(*next));
        if a.x == b.x && a.width == b.width && a.bottom() >= b.y {
            *prev = prev.union(*next);
            true
        } else {
            false
        }
    });
    regions.sort_unstable_by_key(|&rect| {
        let r = project(rect);
        (r.y, r.x)
    });
}

/// Return tight bounds inside each changed tile. Equal active byte spans
/// can be skipped unless an indexed colour may have changed underneath them.
fn tiles<'a>(old: FrameView<'a>, new: FrameView<'a>, mut changed: impl FnMut(PixelRect)) {
    let layout = new.layout();
    let bpp = layout.format.bytes_per_pixel();
    let palettes = old.palette().zip(new.palette());
    let same_palette = old.palette() == new.palette();
    let mut rows = old.rows().zip(new.rows());
    for y in (0..layout.height).step_by(TILE) {
        let band = std::array::from_fn::<_, TILE, _>(|_| rows.next());
        for x in (0..layout.width).step_by(TILE) {
            let start = x.strict_mul(bpp);
            let len = layout.width.strict_sub(x).min(TILE).strict_mul(bpp);
            let mut bounds: Option<PixelRect> = None;
            for (dy, &(before, after)) in band.iter().flatten().enumerate() {
                let left = before.split_at(start).1.split_at(len).0;
                let right = after.split_at(start).1.split_at(len).0;
                if same_palette && left == right {
                    continue;
                }

                for (dx, (a, b)) in left
                    .chunks_exact(bpp)
                    .zip(right.chunks_exact(bpp))
                    .enumerate()
                {
                    let equal = match palettes {
                        Some((prior, current)) => {
                            // Indexed pixels are one byte, validated by FrameView.
                            a.first().and_then(|i| prior.get(usize::from(*i)))
                                == b.first().and_then(|i| current.get(usize::from(*i)))
                        }
                        None => a == b,
                    };

                    if !equal {
                        let pixel = PixelRect {
                            x: x.strict_add(dx),
                            y: y.strict_add(dy),
                            width: 1,
                            height: 1,
                        };
                        bounds = Some(bounds.map_or(pixel, |area| area.union(pixel)));
                    }
                }
            }

            if let Some(area) = bounds {
                changed(area);
            }
        }
    }
}

pub(crate) fn compare(
    old: FrameView<'_>,
    new: FrameView<'_>,
    forced: &[PixelRect],
    max_regions: usize,
    available: usize,
) -> Result<Plan, LimitError> {
    // Reserve space for the packed snapshot before growing the plan. A
    // comparison with no changes needs neither allocation.
    let room = check_snapshot(new, 0, available);
    let limit = max_regions.min(room.unwrap_or(0).strict_div(size_of::<PixelRect>()));
    let mut regions: Vec<PixelRect> = Vec::new();
    let mut full = false;
    let mut add = |rect: PixelRect| {
        if full {
            return;
        }
        if let Some(last) = regions.last_mut()
            && last.y == rect.y
            && last.height == rect.height
            && last.right() == rect.x
        {
            *last = last.union(rect);
            return;
        }

        if regions.len() == limit {
            full = true;
            return;
        }

        if regions.len() == regions.capacity() {
            let extra = regions.len().max(1).min(limit.strict_sub(regions.len()));
            if regions.try_reserve_exact(extra).is_err() {
                full = true;
                return;
            }
        }

        regions.push(rect);
    };

    tiles(old, new, &mut add);

    for &rect in forced {
        add(rect);
    }

    if !full && regions.is_empty() {
        return Ok(Plan::Unchanged);
    }

    room?;

    if full {
        return Ok(Plan::Full);
    }

    coalesce(&mut regions, std::convert::identity);
    if let [area] = regions.as_slice()
        && area.width == new.layout().width
        && area.height == new.layout().height
        && old.palette() != new.palette()
    {
        return Ok(Plan::Full);
    }

    Ok(Plan::Regions(regions))
}
