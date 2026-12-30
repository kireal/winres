//! The local dashboard stores instrument identities and relative sizes only.
//! Hidden tiles keep their position and size until restored.
mod cards;
mod editor;
mod toolbar;

use super::{Dashboard, Instrument, glyph::Glyph, style::*};
pub(super) use editor::{Editor, Finish};
use eframe::egui::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    fn label(self) -> &'static str {
        match self {
            Self::Small => "S",
            Self::Medium => "M",
            Self::Large => "L",
        }
    }

    fn weight(self) -> f32 {
        match self {
            Self::Small => 6.,
            Self::Medium => 9.,
            Self::Large => 14.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tile {
    kind: Instrument,
    size: Size,
    visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Tiles([Tile; Instrument::ALL.len()]);

impl Default for Tiles {
    fn default() -> Self {
        Self(Instrument::ALL.map(|kind| Tile {
            kind,
            size: match kind {
                Instrument::Cpu | Instrument::Power => Size::Large,
                _ => Size::Medium,
            },
            visible: true,
        }))
    }
}

impl Instrument {
    fn key(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
            Self::Memory => "memory",
            Self::Power => "power",
            Self::Network => "network",
            Self::Disk => "disk",
        }
    }
}

impl Tiles {
    pub fn encode(self) -> String {
        self.0
            .map(|tile| {
                let prefix = if tile.visible { "" } else { "-" };
                format!("{prefix}{}:{}", tile.kind.key(), tile.size.label())
            })
            .join(",")
    }

    pub fn parse(value: &str) -> Option<Self> {
        let mut result = Self::default();
        let mut entries = value.split(',');
        for i in 0..result.0.len() {
            let (key, size) = entries.next()?.split_once(':')?;
            let hidden = key.strip_prefix('-');
            let kind = Instrument::ALL
                .into_iter()
                .find(|k| k.key() == hidden.unwrap_or(key))?;
            if result.0[..i].iter().any(|tile| tile.kind == kind) {
                return None;
            }
            result.0[i] = Tile {
                kind,
                size: Size::ALL.into_iter().find(|s| s.label() == size)?,
                visible: hidden.is_none(),
            };
        }
        entries.next().is_none().then_some(result)
    }

    fn move_to(&mut self, from: usize, to: usize) {
        // Reorder only the visible slots. Restoring a hidden tile should
        // put it back where it was, even after a drag across its position.
        let mut slot = from;
        for distance in 1..=from.abs_diff(to) {
            let next = if from < to {
                from + distance
            } else {
                from - distance
            };
            if self.0[next].visible {
                self.0.swap(slot, next);
                slot = next;
            }
        }
    }

    /// Return unused rows to the list. A lone tile can resize vertically.
    pub fn height(&self, top: f32, bottom: f32, gap: f32) -> f32 {
        let mut shown = self.0.iter().filter(|t| t.visible);
        let Some(first) = shown.next() else {
            return 34.;
        };
        match shown.count() {
            0 => match first.size {
                Size::Small => bottom,
                Size::Medium => top,
                Size::Large => top + bottom * 0.5,
            },
            1 | 2 => top,
            _ => top + gap + bottom,
        }
    }

    // Balance incomplete rows, keeping reading order fixed across resizes.
    // The original 14:9:9 split gives CPU and Power exactly 43.75% each.
    fn cells(&self, area: Rect, top: f32, gap: f32) -> Vec<(usize, Rect)> {
        let shown: Vec<_> = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.visible.then_some(i))
            .collect();
        let mut cells = Vec::with_capacity(shown.len());
        let cols = if shown.len() > 3 {
            shown.len().div_ceil(2)
        } else {
            3
        };
        for (n, row) in shown.chunks(cols).enumerate() {
            let band = if shown.len() <= 3 {
                area
            } else if n == 0 {
                area.with_max_y(area.top() + top)
            } else {
                area.with_min_y(area.top() + top + gap)
            };
            let width = area.width() - (row.len() - 1) as f32 * gap;
            let mut x = area.left();
            for (&i, w) in row.iter().zip(self.row_widths(row, width)) {
                cells.push((i, rect(x, band.top(), w, band.height())));
                x += w + gap;
            }
        }
        cells
    }

    // Share width by weight. Reserve narrow tiles first, then redivide
    // the remaining space. Distinct minima keep all sizes selectable
    // even with two large neighbours at the minimum window size.
    fn row_widths(&self, row: &[usize], mut available: f32) -> [f32; 3] {
        let mut total: f32 = row.iter().map(|&i| self.0[i].size.weight()).sum();
        let mut widths = [0.; 3];
        for (size, min) in [(Size::Small, 230.), (Size::Medium, 250.)] {
            for (col, &i) in row.iter().enumerate() {
                if self.0[i].size == size && available * size.weight() < min * total {
                    widths[col] = min;
                    available -= min;
                    total -= size.weight();
                }
            }
        }
        for (col, &i) in row.iter().enumerate() {
            if widths[col] == 0. {
                let weight = self.0[i].size.weight();
                widths[col] = (available * weight / total).round();
                available -= widths[col];
                total -= weight;
            }
        }
        widths
    }

    pub fn panels(
        &self,
        area: Rect,
        top: f32,
        gap: f32,
    ) -> impl Iterator<Item = (Instrument, Rect)> {
        self.cells(area, top, gap)
            .into_iter()
            .map(|(i, r)| (self.0[i].kind, r))
    }
}

pub(super) enum Action {
    Open(Instrument),
    Edit(Editor),
}

#[cfg(test)]
mod tests;
