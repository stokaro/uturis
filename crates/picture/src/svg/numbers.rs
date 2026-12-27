//! Looks at the numbers of a drawing. The library for SVG trusts them, and some of them make it end
//! the program or never come to an end.

/// The largest number that a drawing can have. A map in meters has fewer than this.
const LARGEST: f64 = 1e9;

/// Whether all numbers in this text are of a usual size. The text is the value of an attribute or a
/// style sheet. Words such as `#1e9999` and `a1e99` are no numbers there.
pub fn are_usual(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at].is_ascii_alphabetic() || matches!(bytes[at], b'#' | b'_') || bytes[at] > 127 {
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'#') {
                at += 1;
            }
            at += usize::from(at < bytes.len());
        } else {
            match number(text, at) {
                Some((value, _)) if value.abs() > LARGEST => return false,
                Some((_, end)) => at = end,
                None => at += 1,
            }
        }
    }
    true
}

/// What a path needs.
pub struct Path {
    /// The points of its lines and curves.
    pub points: f64,
    /// The curves that its arcs become.
    pub curves: f64,
}

/// Reads the data of a path. Nothing if a number is too large.
pub fn path(data: &str) -> Option<Path> {
    let mut path = Path {
        points: 0.0,
        curves: 0.0,
    };
    let bytes = data.as_bytes();
    // How far from the zero point the path can be. The way of all relative commands counts.
    let mut reach = 0.0_f64;
    let mut radii = Vec::new();
    let (mut at, mut command, mut index) = (0, b' ', 0);
    let mut radius = [0.0; 2];
    while at < bytes.len() {
        let byte = bytes[at];
        // An `e` alone is no command, and the number before it has taken its own.
        if byte.is_ascii_alphabetic() {
            command = byte.to_ascii_uppercase();
            index = 0;
            path.points += 1.0;
            at += 1;
            continue;
        }
        let is_flag = command == b'A' && matches!(index % 7, 3 | 4);
        if is_flag && matches!(byte, b'0' | b'1') {
            // Two flags and a number can stand together, such as `01.5`.
            (at, index) = (at + 1, index + 1);
            continue;
        }
        let Some((value, end)) = number(data, at) else {
            at += 1;
            continue;
        };
        if value.abs() > LARGEST {
            return None;
        }
        at = end;
        // Each number of these two is a point, and for the others at least two are one.
        path.points += if matches!(command, b'H' | b'V') {
            1.0
        } else {
            0.5
        };
        reach += value.abs();
        if command == b'A' {
            match index % 7 {
                0 | 1 => radius[index % 7] = value.abs(),
                6 => radii.push(radius),
                _ => {}
            }
        }
        index += 1;
    }
    for [x, y] in radii {
        path.curves += curves(x, y, reach);
    }
    // Each curve of an arc has a point too.
    path.points += path.curves;
    Some(path)
}

/// The curves for an ellipse or for an arc between two points that are up to `reach` away from each
/// other. The library takes a larger ellipse if this one is too small to reach both.
pub fn curves(x: f64, y: f64, reach: f64) -> f64 {
    // It draws a line then.
    if x == 0.0 || y == 0.0 {
        return 1.0;
    }
    /// How far a curve may be from the arc.
    const TOLERANCE: f64 = 0.1;
    let larger = (2.0 * reach / x.min(y)).max(1.0);
    let radius = x.max(y) * larger;
    (1.1163 * radius / TOLERANCE)
        .powf(1.0 / 6.0)
        .max(4.0)
        .ceil()
}

/// The number that begins at this place, and where it ends.
fn number(text: &str, start: usize) -> Option<(f64, usize)> {
    let bytes = text.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let first = start + usize::from(matches!(bytes[start], b'+' | b'-'));
    let mut end = digits(first);
    let mut count = end - first;
    if bytes.get(end) == Some(&b'.') {
        let after = digits(end + 1);
        count += after - end - 1;
        end = after;
    }
    if count == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let after = digits(end + 1 + sign);
        // `1em` is a length.
        if after > end + 1 + sign {
            end = after;
        }
    }
    let number = text[start..end].trim_start_matches('+');
    Some((number.parse().ok()?, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers_are_found_and_words_are_not_numbers() {
        for text in [
            "0 0 1000 1000",
            "#1e9999",
            "fill:#1e9999;stroke-width:2",
            "url(#a1e99)",
            "1em",
            "-1.2e-16",
            "999999999",
            "matrix(1,0,0,1,-5.6843419e-14,3)",
            "Größe1e99",
        ] {
            assert!(are_usual(text), "{text}");
        }
        for text in [
            "1e10",
            "-1e30",
            "0 0 1e400 1",
            "scale(10000000000)",
            "a:1e99px",
            "+2e9",
        ] {
            assert!(!are_usual(text), "{text}");
        }
    }

    #[test]
    fn arcs_are_counted_with_the_curves_that_they_become() {
        let count = |data: &str| path(data).unwrap().curves;
        assert_eq!(count("M0 0L9 9H4C1 2 3 4 5 6z"), 0.0);
        // The flags can stand without spaces.
        for data in [
            "M0 0A5 5 0 0 1 10 0",
            "M0,0a5,5,0,01,10,0",
            "M0 0A5 5 0 0110 0",
            "M0 0a5 5 0 1010-.1",
        ] {
            assert_eq!(count(data), 4.0, "{data}");
        }
        assert_eq!(count("M0 0A5 5 0 0 1 10 0 5 5 0 0 1 20 0"), 8.0);
        // The ellipse has to be a hundred million times larger to reach the end.
        let far = count("M0 0A.000001 1000 0 0 1 100 0");
        assert_eq!(far, 171.0);
        assert_eq!(count("M0 0A0 5 0 0 1 10 0"), 1.0);
        assert!(path("M0 0A1e30 1 0 0 1 10 0").is_none());
        assert_eq!(path("M0 0L10 10 20 20").unwrap().points, 5.0);
        // At least one for each line and each curve.
        assert_eq!(path("M0 0H1 2 3").unwrap().points, 6.0);
        assert!(path("M0 0A5 5 0 0 1 10 0").unwrap().points > 5.0);
    }
}
