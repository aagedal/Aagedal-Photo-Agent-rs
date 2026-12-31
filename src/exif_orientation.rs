//! EXIF orientation codes (1–8) as the eight symmetries of a rectangle, so this app's quarter
//! turns and flips can be written as SwiftUI's `tiff:Orientation` and read back from it.
//!
//! SwiftUI rotates a photo by changing its orientation tag; for a photo with an `.xmp` sidecar
//! the sidecar's `tiff:Orientation` (falling back to `exif:Orientation`) wins over the file's own.
//! This app keeps the file's orientation and stores `apa:RotationQuarterTurns`/`FlipH`/`FlipV`
//! on top of it.

/// Integer 2×2 matrix acting on (x right, y down) offsets from the image centre.
type M = [[i8; 2]; 2];

const TABLE: [(u16, M); 8] = [
    (1, [[1, 0], [0, 1]]),
    (2, [[-1, 0], [0, 1]]),
    (3, [[-1, 0], [0, -1]]),
    (4, [[1, 0], [0, -1]]),
    (5, [[0, 1], [1, 0]]),
    (6, [[0, -1], [1, 0]]),
    (7, [[0, -1], [-1, 0]]),
    (8, [[0, 1], [-1, 0]]),
];

/// A quarter turn clockwise on screen.
const CW: M = [[0, -1], [1, 0]];
const FLIP_H: M = [[-1, 0], [0, 1]];
const FLIP_V: M = [[1, 0], [0, -1]];

fn mul(a: M, b: M) -> M {
    let mut out = [[0; 2]; 2];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = a[i][0] * b[0][j] + a[i][1] * b[1][j];
        }
    }
    out
}

fn matrix(o: u16) -> M {
    TABLE
        .iter()
        .find(|(code, _)| *code == o)
        .map(|(_, m)| *m)
        .unwrap_or(TABLE[0].1)
}

fn code(m: M) -> u16 {
    TABLE.iter().find(|(_, t)| *t == m).map(|(c, _)| *c).unwrap_or(1)
}

/// A valid orientation code, or `None`.
pub fn parse(value: &str) -> Option<u16> {
    value.trim().parse::<u16>().ok().filter(|o| (1..=8).contains(o))
}

/// The orientation the canvas ends up in: the file's orientation `base`, then `turns`
/// clockwise quarter turns, then the flips (this app's order).
pub fn compose(base: u16, turns: u8, flip_h: bool, flip_v: bool) -> u16 {
    let mut m = matrix(base);
    for _ in 0..turns % 4 {
        m = mul(CW, m);
    }
    if flip_h {
        m = mul(FLIP_H, m);
    }
    if flip_v {
        m = mul(FLIP_V, m);
    }
    code(m)
}

/// The quarter turns and horizontal flip that take orientation `base` to `target`.
pub fn delta(base: u16, target: u16) -> (u8, bool) {
    for flip_h in [false, true] {
        for turns in 0..4u8 {
            if compose(base, turns, flip_h, false) == target {
                return (turns, flip_h);
            }
        }
    }
    (0, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_orientations_compose_as_exif_defines_them() {
        assert_eq!(compose(1, 1, false, false), 6);
        assert_eq!(compose(1, 2, false, false), 3);
        assert_eq!(compose(1, 3, false, false), 8);
        assert_eq!(compose(1, 0, true, false), 2);
        assert_eq!(compose(1, 0, false, true), 4);
        // 5 = mirror horizontally, then 270° clockwise; 7 = mirror, then 90° clockwise.
        assert_eq!(compose(2, 3, false, false), 5);
        assert_eq!(compose(2, 1, false, false), 7);
        assert_eq!(compose(6, 1, false, false), 3);
        assert_eq!(compose(8, 1, false, false), 1);
    }

    #[test]
    fn delta_inverts_compose_for_every_pair() {
        for base in 1..=8u16 {
            for target in 1..=8u16 {
                let (turns, flip_h) = delta(base, target);
                assert_eq!(compose(base, turns, flip_h, false), target, "{base}->{target}");
            }
            for turns in 0..4u8 {
                for fh in [false, true] {
                    for fv in [false, true] {
                        let target = compose(base, turns, fh, fv);
                        let (t, h) = delta(base, target);
                        assert_eq!(compose(base, t, h, false), target);
                    }
                }
            }
        }
    }
}
