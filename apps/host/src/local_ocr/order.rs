//! Reading-order normalization for local OCR lines: multi-column grouping,
//! vertical right-to-left columns, full-width separators and overlap dedup.
use super::Line;

fn overlap(a: [u32; 4], b: [u32; 4]) -> (f32, f32) {
    let x = a[2].min(b[2]).saturating_sub(a[0].max(b[0]));
    let y = a[3].min(b[3]).saturating_sub(a[1].max(b[1]));
    let min_w = (a[2] - a[0]).min(b[2] - b[0]).max(1);
    let min_h = (a[3] - a[1]).min(b[3] - b[1]).max(1);
    (x as f32 / min_w as f32, y as f32 / min_h as f32)
}

fn duplicate(a: &Line, b: &Line) -> bool {
    let (Some(ab), Some(bb)) = (a.bounds, b.bounds) else {
        return false;
    };
    let (x, y) = overlap(ab, bb);
    if x < 0.5 || y < 0.5 {
        return false;
    }
    let ta = a.text.trim();
    let tb = b.text.trim();
    if ta == tb {
        return true;
    }
    x >= 0.8 && y >= 0.8 && (ta.contains(tb) || tb.contains(ta))
}

fn dedup(mut lines: Vec<Line>) -> Vec<Line> {
    lines.sort_by_key(|line| {
        let b = line.bounds.unwrap_or([0; 4]);
        (b[1], b[0], b[3], b[2])
    });
    let mut kept: Vec<Line> = Vec::with_capacity(lines.len());
    for line in lines {
        if let Some(position) = kept.iter().position(|other| duplicate(other, &line)) {
            if line.text.trim().len() > kept[position].text.trim().len() {
                kept[position] = line;
            }
        } else {
            kept.push(line);
        }
    }
    kept
}

fn vertical_layout(lines: &[&Line]) -> bool {
    if lines.len() < 3 {
        return false;
    }
    let tall = lines
        .iter()
        .filter(|line| {
            let b = line.bounds.unwrap_or([0; 4]);
            (b[3] - b[1]) as f32 >= (b[2] - b[0]).max(1) as f32 * 1.5
        })
        .count();
    tall * 2 >= lines.len()
}

fn order_vertical(mut lines: Vec<Line>) -> Vec<Line> {
    lines.sort_by(|a, b| {
        let ab = a.bounds.unwrap_or([0; 4]);
        let bb = b.bounds.unwrap_or([0; 4]);
        bb[0].cmp(&ab[0]).then_with(|| ab[1].cmp(&bb[1]))
    });
    let mut columns: Vec<(u32, u32, Vec<Line>)> = Vec::new();
    for line in lines {
        let b = line.bounds.unwrap_or([0; 4]);
        if let Some((left, right, column)) = columns
            .iter_mut()
            .find(|(left, right, _)| b[0] < *right && b[2] > *left)
        {
            *left = (*left).min(b[0]);
            *right = (*right).max(b[2]);
            column.push(line);
        } else {
            columns.push((b[0], b[2], vec![line]));
        }
    }
    let mut output = Vec::new();
    for (_, _, mut column) in columns {
        column.sort_by_key(|line| {
            let b = line.bounds.unwrap_or([0; 4]);
            (b[1], b[0])
        });
        output.extend(column);
    }
    output
}

fn order_region(mut lines: Vec<Line>) -> Vec<Line> {
    if lines.len() <= 1 {
        return lines;
    }
    let mut intervals: Vec<(u32, u32, usize)> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| line.bounds.map(|b| (b[0], b[2], index)))
        .collect();
    intervals.sort_by_key(|(left, _, _)| *left);
    let mut clusters: Vec<(u32, u32, Vec<usize>)> = Vec::new();
    for (left, right, index) in intervals {
        let mut merged = false;
        for (cluster_left, cluster_right, members) in clusters.iter_mut() {
            let shared = right
                .min(*cluster_right)
                .saturating_sub(left.max(*cluster_left));
            let min_width = (right - left).min(*cluster_right - *cluster_left).max(1);
            if shared.saturating_mul(4) >= min_width {
                *cluster_left = (*cluster_left).min(left);
                *cluster_right = (*cluster_right).max(right);
                members.push(index);
                merged = true;
                break;
            }
        }
        if !merged {
            clusters.push((left, right, vec![index]));
        }
    }
    if clusters.len() > 1 {
        let ranges: Vec<(u32, u32)> = clusters
            .iter()
            .map(|(_, _, members)| {
                let mut top = u32::MAX;
                let mut bottom = 0u32;
                for index in members {
                    let b = lines[*index].bounds.unwrap_or([0; 4]);
                    top = top.min(b[1]);
                    bottom = bottom.max(b[3]);
                }
                (top, bottom)
            })
            .collect();
        let mut side_by_side = false;
        for (i, (top_a, bottom_a)) in ranges.iter().enumerate() {
            for (top_b, bottom_b) in ranges.iter().skip(i + 1) {
                if *top_a == u32::MAX || *top_b == u32::MAX {
                    continue;
                }
                let shared = (*bottom_a).min(*bottom_b).saturating_sub((*top_a).max(*top_b));
                let min_height = (*bottom_a - *top_a).min(*bottom_b - *top_b).max(1);
                if shared.saturating_mul(3) >= min_height {
                    side_by_side = true;
                    break;
                }
            }
        }
        if side_by_side {
            clusters.sort_by_key(|(left, _, _)| *left);
            let mut slots: Vec<Option<Line>> = lines.into_iter().map(Some).collect();
            let mut ordered = Vec::with_capacity(slots.len());
            for (_, _, mut members) in clusters {
                members.sort_by_key(|index| {
                    let b = slots[*index]
                        .as_ref()
                        .and_then(|line| line.bounds)
                        .unwrap_or([0; 4]);
                    (b[1], b[0])
                });
                for index in members {
                    if let Some(line) = slots[index].take() {
                        ordered.push(line);
                    }
                }
            }
            for line in slots.into_iter().flatten() {
                ordered.push(line);
            }
            return ordered;
        }
    }
    lines.sort_by_key(|line| {
        let b = line.bounds.unwrap_or([0; 4]);
        (b[1], b[0])
    });
    lines
}

fn order_horizontal(lines: Vec<Line>) -> Vec<Line> {
    let page_left = lines
        .iter()
        .filter_map(|line| line.bounds.map(|b| b[0]))
        .min()
        .unwrap_or(0);
    let page_right = lines
        .iter()
        .filter_map(|line| line.bounds.map(|b| b[2]))
        .max()
        .unwrap_or(0);
    let page_width = page_right.saturating_sub(page_left).max(1);
    let mut spanning: Vec<Line> = Vec::new();
    let mut body: Vec<Line> = Vec::new();
    for line in lines {
        let wide = line
            .bounds
            .map(|b| u64::from(b[2] - b[0]) * 10 >= u64::from(page_width) * 6)
            .unwrap_or(false);
        if wide {
            spanning.push(line);
        } else {
            body.push(line);
        }
    }
    if spanning.is_empty() {
        return order_region(body);
    }
    spanning.sort_by_key(|line| {
        let b = line.bounds.unwrap_or([0; 4]);
        (b[1], b[0])
    });
    let centers: Vec<u32> = spanning
        .iter()
        .map(|line| {
            let b = line.bounds.unwrap_or([0; 4]);
            (b[1] + b[3]) / 2
        })
        .collect();
    let mut regions: Vec<Vec<Line>> = (0..=spanning.len()).map(|_| Vec::new()).collect();
    for line in body {
        let b = line.bounds.unwrap_or([0; 4]);
        let center = (b[1] + b[3]) / 2;
        let region = centers.partition_point(|span| *span < center);
        regions[region].push(line);
    }
    let mut output = Vec::new();
    for (index, region) in regions.into_iter().enumerate() {
        output.extend(order_region(region));
        if let Some(span) = spanning.get(index) {
            output.push((*span).clone());
        }
    }
    output
}

pub(super) fn finalize(lines: Vec<Line>) -> Vec<Line> {
    let mut bounded = Vec::new();
    let mut unbounded = Vec::new();
    for line in lines {
        if line.bounds.is_some() {
            bounded.push(line);
        } else {
            unbounded.push(line);
        }
    }
    if bounded.len() < 2 {
        let mut output = bounded;
        output.extend(unbounded);
        return output;
    }
    let mut deduped = dedup(bounded);
    let refs: Vec<&Line> = deduped.iter().collect();
    if vertical_layout(&refs) {
        deduped = order_vertical(std::mem::take(&mut deduped));
    } else {
        deduped = order_horizontal(std::mem::take(&mut deduped));
    }
    deduped.extend(unbounded);
    deduped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, bounds: [u32; 4]) -> Line {
        Line { text: text.to_owned(), bounds: Some(bounds) }
    }

    #[test]
    fn two_column_reading_order_handles_title_and_columns() {
        let lines = vec![
            line("right1", [200, 100, 300, 120]),
            line("left2", [0, 130, 100, 150]),
            line("right2", [200, 130, 300, 150]),
            line("left1", [0, 100, 100, 120]),
            line("title", [0, 20, 300, 40]),
        ];
        let ordered = finalize(lines);
        let texts: Vec<&str> = ordered.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["title", "left1", "left2", "right1", "right2"]);
    }

    #[test]
    fn vertical_and_duplicate_lines_are_ordered_and_deduped() {
        let vertical = vec![
            line("左列", [100, 200, 120, 260]),
            line("右列", [200, 100, 220, 160]),
            line("右列2", [200, 170, 220, 230]),
        ];
        let ordered = finalize(vertical);
        assert_eq!(
            ordered.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            vec!["右列", "右列2", "左列"]
        );
        let dup = vec![
            line("hello", [10, 10, 100, 30]),
            line("hello", [10, 10, 100, 30]),
            line("hello world", [10, 10, 100, 30]),
            line("next", [10, 40, 100, 60]),
        ];
        let ordered = finalize(dup);
        assert_eq!(ordered.len(), 2);
        assert_eq!(ordered[0].text, "hello world");
        assert_eq!(ordered[1].text, "next");
    }
}
