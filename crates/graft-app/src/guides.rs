//! The viewer's composition guides (docs/PRODUCT.md, "Viewer tools"): lines over the photo,
//! as path commands in the image's own pixels (the UI scales them onto the photo).

use std::fmt::Write;

/// The guides, in the order the button and O cycle through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guides {
    Off,
    Thirds,
    Grid,
    Golden,
    Diagonal,
}

impl Guides {
    pub const ALL: [Guides; 5] = [
        Guides::Off,
        Guides::Thirds,
        Guides::Grid,
        Guides::Golden,
        Guides::Diagonal,
    ];

    /// From the UI's (and `settings.json`'s) index; anything else is off.
    pub fn from_index(i: i32) -> Guides {
        usize::try_from(i)
            .ok()
            .and_then(|i| Guides::ALL.get(i).copied())
            .unwrap_or(Guides::Off)
    }

    pub fn index(self) -> i32 {
        Guides::ALL.iter().position(|g| *g == self).unwrap_or(0) as i32
    }

    /// The lines over a `w` × `h` image.
    pub fn lines(self, w: f32, h: f32) -> Vec<[f32; 4]> {
        let across = |fractions: &[f32]| {
            let mut out = Vec::new();
            for f in fractions {
                out.push([w * f, 0.0, w * f, h]);
                out.push([0.0, h * f, w, h * f]);
            }
            out
        };
        match self {
            Guides::Off => Vec::new(),
            Guides::Thirds => across(&[1.0 / 3.0, 2.0 / 3.0]),
            Guides::Golden => across(&[0.382, 0.618]),
            // Squares a sixth of the short side, symmetric about the centre.
            Guides::Grid => {
                let cell = w.min(h) / 6.0;
                let mut out = Vec::new();
                for (len, other, vertical) in [(w, h, true), (h, w, false)] {
                    let centre = len / 2.0;
                    let n = (centre / cell).floor() as i32;
                    for i in -n..=n {
                        let at = centre + i as f32 * cell;
                        if at <= 0.0 || at >= len {
                            continue;
                        }
                        out.push(if vertical {
                            [at, 0.0, at, other]
                        } else {
                            [0.0, at, other, at]
                        });
                    }
                }
                out
            }
            // From each corner at 45°, as far as the short side.
            Guides::Diagonal => {
                let s = w.min(h);
                vec![
                    [0.0, 0.0, s, s],
                    [w, 0.0, w - s, s],
                    [0.0, h, s, h - s],
                    [w, h, w - s, h - s],
                ]
            }
        }
    }

    /// The lines as path commands.
    pub fn path(self, w: f32, h: f32) -> String {
        let mut out = String::new();
        for [x0, y0, x1, y1] in self.lines(w, h) {
            let _ = write!(out, "M {x0:.2} {y0:.2} L {x1:.2} {y1:.2} ");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cycle_and_its_index() {
        for (i, g) in Guides::ALL.iter().enumerate() {
            assert_eq!(Guides::from_index(i as i32), *g);
            assert_eq!(g.index(), i as i32);
        }
        assert_eq!(Guides::from_index(9), Guides::Off);
        assert_eq!(Guides::from_index(-1), Guides::Off);
    }

    fn has(lines: &[[f32; 4]], line: [f32; 4]) -> bool {
        lines
            .iter()
            .any(|l| l.iter().zip(&line).all(|(a, b)| (a - b).abs() < 1e-3))
    }

    #[test]
    fn lines_sit_where_they_should() {
        assert!(Guides::Off.path(300.0, 200.0).is_empty());
        let thirds = Guides::Thirds.lines(300.0, 200.0);
        assert_eq!(thirds.len(), 4);
        assert!(has(&thirds, [100.0, 0.0, 100.0, 200.0]));
        assert!(has(&thirds, [0.0, 400.0 / 3.0, 300.0, 400.0 / 3.0]));
        let golden = Guides::Golden.lines(1000.0, 1000.0);
        assert!(has(&golden, [382.0, 0.0, 382.0, 1000.0]));
        // The grid: square cells, symmetric, never on the edges.
        let grid = Guides::Grid.lines(300.0, 120.0);
        let xs: Vec<f32> = grid.iter().filter(|l| l[0] == l[2]).map(|l| l[0]).collect();
        let ys: Vec<f32> = grid.iter().filter(|l| l[1] == l[3]).map(|l| l[1]).collect();
        assert_eq!(xs.len(), 15);
        assert_eq!(ys, [20.0, 40.0, 60.0, 80.0, 100.0]);
        assert!(xs.iter().all(|x| *x > 0.0 && *x < 300.0));
        assert!(xs.windows(2).all(|p| (p[1] - p[0] - 20.0).abs() < 1e-3));
        // Diagonals at 45° from the corners.
        for [x0, y0, x1, y1] in Guides::Diagonal.lines(300.0, 200.0) {
            assert_eq!((x1 - x0).abs(), (y1 - y0).abs());
            assert_eq!((x1 - x0).abs(), 200.0);
        }
        assert!(
            Guides::Thirds
                .path(300.0, 200.0)
                .starts_with("M 100.00 0.00 L")
        );
    }
}
