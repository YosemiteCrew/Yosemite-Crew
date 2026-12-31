use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub orientation: Orientation,
}

impl Layout {
    /// The left pane gives up the divider pixel. The right edge stays fixed.
    pub fn panes(self, split: bool) -> (Rect, Option<Rect>) {
        let (x, y) = match self.orientation {
            Orientation::Horizontal => (0, 40),
            Orientation::Vertical => (240, 0),
        };
        let full = Rect {
            x,
            y,
            width: self.width.saturating_sub(x),
            height: self.height.saturating_sub(y),
        };
        if !split {
            return (full, None);
        }
        let half = full.width / 2;
        (
            Rect {
                width: half.saturating_sub(1),
                ..full
            },
            Some(Rect {
                x: x + half,
                width: full.width - half,
                ..full
            }),
        )
    }
}
