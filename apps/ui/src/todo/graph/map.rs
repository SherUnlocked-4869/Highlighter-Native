//! Iterative connected components and longest-path ranks on the validated
//! DAG. A shared prerequisite is one node even when reached by many paths.
use super::*;
use std::collections::{HashMap, VecDeque};

pub(super) const WIDTH: f32 = 176.;
pub(super) const HEIGHT: f32 = 68.;
pub(super) const STEP_X: f32 = 236.;
pub(super) const STEP_Y: f32 = 96.;

#[derive(Default)]
pub(super) struct Node {
    pub id: u64,
    pub parents: Vec<usize>,
    pub children: Vec<usize>,
    pub level: usize,
    pub row: usize,
    position: usize,
    component: usize,
}

impl Node {
    pub fn point(&self) -> [f32; 2] {
        [self.level as f32 * STEP_X, self.row as f32 * STEP_Y]
    }
}

#[derive(Default)]
pub(super) struct Map {
    pub nodes: Vec<Node>,
    pub total: usize,
    pub links: usize,
    pub groups: usize,
    columns: Vec<Vec<usize>>,
    max_row: usize,
}

impl Map {
    pub fn only_row(&self) -> bool {
        self.max_row == 0
    }
    pub fn midpoint(&self) -> [f32; 2] {
        let [x, y] = self.clamp([f32::MAX, f32::MAX]);
        [x / 2., y / 2.]
    }
    pub fn extent(&self) -> [f32; 2] {
        let [x, y] = self.midpoint();
        [x * 2. + WIDTH, y * 2. + HEIGHT]
    }
    /// Keep an unlinked focus so the user can assign its first prerequisite.
    /// Overview mode omits all the other unlinked tasks.
    pub fn build(board: &Board, seed: Option<u64>, all: bool) -> Option<(Self, usize)> {
        let mut map = Self::default();
        let mut ids = HashMap::new();
        for t in board.tasks.iter().filter(|t| t.trash.is_none()) {
            ids.insert(t.id, map.nodes.len());
            map.nodes.push(Node {
                id: t.id,
                ..Default::default()
            });
        }
        for t in &board.tasks {
            let Some(&to) = ids.get(&t.id) else {
                continue;
            };
            for id in &t.deps {
                if let Some(&from) = ids.get(id) {
                    map.nodes[to].parents.push(from);
                    map.nodes[from].children.push(to);
                }
            }
        }
        let focus = seed
            .and_then(|id| ids.get(&id).copied())
            .or_else(|| {
                map.nodes
                    .iter()
                    .position(|n| !n.children.is_empty() || !n.parents.is_empty())
            })
            .or_else(|| (!map.nodes.is_empty()).then_some(0))?;
        let mut pending = map
            .nodes
            .iter()
            .map(|v| v.parents.len())
            .collect::<Vec<_>>();
        let mut offset = 0;
        let mut queue = VecDeque::new();
        let mut layers: Vec<Vec<usize>> = Vec::new();
        for source in 0..map.nodes.len() {
            let s = &map.nodes[source];
            if s.component > 0
                || (source != focus && (!all || (s.parents.is_empty() && s.children.is_empty())))
            {
                continue;
            }
            map.groups += 1;
            map.nodes[source].component = map.groups;
            let mut work = vec![source];
            let mut size = 0;
            while let Some(i) = work.pop() {
                if pending[i] == 0 {
                    queue.push_back(i);
                }
                size += 1;
                map.links += map.nodes[i].parents.len();
                // Mark on enqueue so a diamond cannot enqueue a node twice.
                for forward in [false, true] {
                    let len = if forward {
                        map.nodes[i].children.len()
                    } else {
                        map.nodes[i].parents.len()
                    };
                    for j in 0..len {
                        let k = if forward {
                            map.nodes[i].children[j]
                        } else {
                            map.nodes[i].parents[j]
                        };
                        if map.nodes[k].component == 0 {
                            map.nodes[k].component = map.groups;
                            work.push(k);
                        }
                    }
                }
            }
            let mut placed = 0;
            while let Some(i) = queue.pop_front() {
                let level = map.nodes[i].level;
                if layers.len() <= level {
                    layers.resize_with(level + 1, Vec::new);
                }
                layers[level].push(i);
                placed += 1;
                for j in 0..map.nodes[i].children.len() {
                    let k = map.nodes[i].children[j];
                    map.nodes[k].level = map.nodes[k].level.max(level + 1);
                    pending[k] -= 1;
                    if pending[k] == 0 {
                        queue.push_back(k);
                    }
                }
            }
            if placed != size {
                return None;
            } // defensive against malformed input
            let height = layers.iter().map(Vec::len).max()?;
            if map.columns.len() < layers.len() {
                map.columns.resize_with(layers.len(), Vec::new);
            }
            for (column, layer) in layers.drain(..).enumerate() {
                let top = offset + (height - layer.len()) / 2;
                for (r, i) in layer.into_iter().enumerate() {
                    map.nodes[i].row = top + r;
                    map.nodes[i].position = map.columns[column].len();
                    map.columns[column].push(i);
                }
            }
            map.total += size;
            map.max_row = offset + height - 1;
            offset += height + 1;
            if !all {
                break;
            }
        }
        Some((map, focus))
    }

    pub fn clamp(&self, mut center: [f32; 2]) -> [f32; 2] {
        center[0] = center[0].clamp(0., self.columns.len().saturating_sub(1) as f32 * STEP_X);
        center[1] = center[1].clamp(0., self.max_row as f32 * STEP_Y);
        center
    }

    pub fn neighbour(&self, i: usize, key: &str) -> Option<usize> {
        let n = self.nodes.get(i)?;
        match key {
            "left" => n
                .parents
                .iter()
                .min_by_key(|&&k| self.nodes[k].row.abs_diff(n.row))
                .copied(),
            "right" => n
                .children
                .iter()
                .min_by_key(|&&k| self.nodes[k].row.abs_diff(n.row))
                .copied(),
            "up" => self.columns[n.level]
                .get(n.position.checked_sub(1)?)
                .copied(),
            "down" => self.columns[n.level].get(n.position + 1).copied(),
            _ => None,
        }
    }

    /// The padded viewport is the only part that builds GPUI elements.
    /// Both the number of layers and the fan-out can reach 50,000.
    pub fn visible(&self, center: [f32; 2], radius: [f32; 2]) -> Vec<usize> {
        let x = (center[0] - radius[0] - STEP_X) / STEP_X;
        let y = (center[1] - radius[1] - STEP_Y) / STEP_Y;
        let right = (center[0] + radius[0] + STEP_X) / STEP_X;
        let bottom = (center[1] + radius[1] + STEP_Y) / STEP_Y;
        let mut result = Vec::new();
        for col in self
            .columns
            .iter()
            .take(right as usize + 1)
            .skip(x as usize)
        {
            let start = col.partition_point(|&i| (self.nodes[i].row as f32) < y);
            result.extend(
                col[start..]
                    .iter()
                    .copied()
                    .take_while(|&i| self.nodes[i].row as f32 <= bottom),
            );
        }
        result
    }

    pub fn find(&self, board: &Board, rows: &Timeline, query: &str) -> Vec<usize> {
        let text = query.trim().to_lowercase();
        if text.is_empty() {
            return vec![];
        }
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                n.component != 0
                    && rows
                        .task(board, n.id)
                        .is_some_and(|t| t.title.to_lowercase().contains(&text))
            })
            .map(|(i, _)| i)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: u64, parents: &[u64]) -> Task {
        Task {
            id,
            title: id.to_string(),
            deps: parents.to_vec(),
            ..Task::default()
        }
    }

    #[test]
    fn branches_merge_once_and_transitive_links_always_point_forward() {
        let mut b = Board {
            tasks: vec![
                item(5, &[4, 1]),
                item(4, &[2, 3]),
                item(3, &[1]),
                item(2, &[1]),
                item(1, &[]),
                item(6, &[]),
                item(7, &[6]),
                item(8, &[]),
                item(9, &[1]),
            ],
            ..Default::default()
        };
        b.tasks[4].done = Some(100);
        b.tasks[8].trash = Some(100);
        let (map, root) = Map::build(&b, Some(4), false).unwrap();
        assert_eq!(map.nodes[root].id, 4);
        assert_eq!(map.total, 5);
        assert_eq!(map.links, 6);
        assert_eq!(map.groups, 1);
        let mut cells = HashSet::new();
        for n in map.nodes.iter().filter(|n| n.component != 0) {
            assert!(cells.insert((n.level, n.row)));
            for &pre in &n.parents {
                assert!(map.nodes[pre].level < n.level);
            }
        }
        assert_eq!(map.nodes[map.neighbour(root, "right").unwrap()].id, 5);
        let (all, _) = Map::build(&b, None, true).unwrap();
        assert_eq!(all.groups, 2);
        assert_eq!(all.total, 7);
        let (solo, _) = Map::build(&b, Some(8), false).unwrap();
        assert_eq!((solo.total, solo.links), (1, 0));
    }
    #[test]
    fn deep_and_wide_boards_have_a_bounded_draw_set() {
        let mut b = Board::default();
        b.tasks.push(item(1, &[]));
        for i in 2..=50_000 {
            b.tasks.push(item(i, &[i - 1]));
        }
        let (line, root) = Map::build(&b, Some(25_000), false).unwrap();
        assert_eq!(line.total, 50_000);
        assert_eq!(line.links, 49_999);
        let shown = line.visible(line.nodes[root].point(), [750., 420.]);
        assert!(shown.contains(&root) && shown.len() < 16);
        drop(line);
        for t in &mut b.tasks[1..] {
            t.deps[0] = 1;
        }
        let (fan, root) = Map::build(&b, Some(1), true).unwrap();
        assert_eq!(fan.total, 50_000);
        let shown = fan.visible(fan.nodes[root].point(), [750., 420.]);
        assert!(shown.contains(&root) && shown.len() < 20);
        assert!(Map::build(&Board::default(), None, true).is_none());
        b.tasks[0].deps.push(2);
        assert!(Map::build(&b, None, true).is_none());
    }
}
