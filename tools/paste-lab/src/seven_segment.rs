//! Conservative reader for a cropped, single line of solid seven-segment digits.
//! Reject the whole reading if a glyph fails the shape or spacing checks.

// Require uniform spacing and at least one full-width digit. A row of strokes
// alone cannot distinguish "111" from separators, a barcode, etc.
pub fn read(gray: &[u8], width: usize, height: usize) -> Option<String> {
    if width.checked_mul(height)? != gray.len() || width < 3 || height < 3 || gray.len() > 2 << 20 {
        return None;
    }
    let lo = *gray.iter().min()?;
    let hi = *gray.iter().max()?;
    if hi - lo < 48 {
        return None;
    }
    let middle = lo.midpoint(hi);
    let ink = |p: u8| (p > middle) != (gray[0] > middle);
    let row = |y: usize| &gray[y * width..(y + 1) * width];
    let occupied = |&y: &usize| row(y).iter().copied().any(ink);
    let top = (0..height).find(occupied)?;
    let bottom = (top..height).rfind(occupied)? + 1;
    let h = bottom - top;
    if top == 0 || bottom == height || h < 18 {
        return None;
    }

    let occupied = |x: usize| (top..bottom).any(|y| ink(row(y)[x]));
    if occupied(0) || occupied(width - 1) {
        return None;
    }
    let mut spans = Vec::new();
    let mut x = 1;
    while x < width - 1 {
        if !occupied(x) {
            x += 1;
            continue;
        }
        if spans.len() == 32 {
            return None;
        }
        let start = x;
        while x < width - 1 && occupied(x) {
            x += 1;
        }
        spans.push((start, x));
    }
    let w = spans.iter().map(|(a, b)| b - a).max()?;
    if spans.len() < 2 || !(4 * h..=8 * h).contains(&(10 * w)) {
        return None;
    }
    let origin = spans[0].1;
    let pitch = spans[1].1 - origin;
    if pitch <= w || pitch > 2 * w {
        return None;
    }
    let mut text = String::with_capacity(spans.len());
    for (i, (left, right)) in spans.into_iter().enumerate() {
        if right.abs_diff(origin + i * pitch) > 1 {
            return None;
        }
        let line = |y| &row(top + y)[left..right];
        if right - left == w {
            text.push(digit(h, line, ink)?);
        } else if stroke(right - left, w) && (0..h).all(|y| line(y).iter().copied().all(ink)) {
            text.push('1');
        } else {
            return None;
        }
    }
    Some(text)
}

fn stroke(n: usize, width: usize) -> bool {
    (width..=3 * width).contains(&(12 * n))
}

fn digit<'a>(
    h: usize,
    line: impl Fn(usize) -> &'a [u8],
    ink: impl Fn(u8) -> bool + Copy,
) -> Option<char> {
    // Each non-horizontal row must consist only of uniform edge strokes.
    let edges = |y| {
        let pixels = line(y);
        let a = pixels.iter().take_while(|&&p| ink(p)).count();
        let b = pixels.iter().rev().take_while(|&&p| ink(p)).count();
        if [a, b]
            .into_iter()
            .any(|n| n != 0 && !stroke(n, pixels.len()))
            || pixels[a..pixels.len() - b].iter().copied().any(ink)
        {
            return None;
        }
        Some((a != 0, b != 0))
    };
    let upper = h / 4;
    let lower = 3 * h / 4;
    let (ul, ur) = edges(upper)?;
    let (ll, lr) = edges(lower)?;
    let full = |y| line(y).iter().copied().all(ink);
    let top = (0..h).take_while(|&y| full(y)).count();
    let bottom = (0..h).rev().take_while(|&y| full(y)).count();
    let mid = h / 2;
    let from = mid - (0..mid).rev().take_while(|&y| full(y)).count();
    let to = mid + (mid..h).take_while(|&y| full(y)).count();
    if [top, bottom, to - from]
        .into_iter()
        .any(|n| n != 0 && !(h..=3 * h).contains(&(20 * n)))
        || (mid - from).abs_diff(to - mid) > 1
    {
        return None;
    }
    for (mut range, sample) in [(top..from, upper), (to..h - bottom, lower)] {
        if range.any(|y| {
            !line(y)
                .iter()
                .zip(line(sample))
                .all(|(&p, &q)| ink(p) == ink(q))
        }) {
            return None;
        }
    }
    // Top, upper right, lower right, bottom, lower left, upper left, center.
    let mask = [top > 0, ur, lr, bottom > 0, ll, ul, to > from]
        .into_iter()
        .fold(0u8, |bits, set| (bits << 1) | u8::from(set));
    Some(match mask {
        0b1111110 => '0',
        0b1101101 => '2',
        0b1111001 => '3',
        0b0110011 => '4',
        0b1011011 => '5',
        0b1011111 => '6',
        0b1110000 => '7',
        0b1111111 => '8',
        0b1111011 => '9',
        _ => return None,
    })
}
