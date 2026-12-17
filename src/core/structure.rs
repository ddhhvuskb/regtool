//! Registry structure map: bounded sampling of a subtree (or the
//! five hives) into a node tree, a radial layout, and self-contained
//! SVG/HTML export. Layout and rendering are pure functions.
//!
//! Sampling is breadth-first with a hard node cap — breadth first
//! so a truncated map still shows the shape near the root instead
//! of one deep branch. Truncation is recorded, never silent.
use super::backend::RegistryBackend;
use super::model::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug)]
pub struct StructureOptions {
    pub max_nodes: usize,
    pub max_depth: usize,
}

impl Default for StructureOptions {
    fn default() -> Self {
        Self {
            max_nodes: 600,
            max_depth: 12,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapNode {
    /// Full registry path; empty for the synthetic overview root.
    pub path: String,
    pub name: String,
    pub parent: Option<usize>,
    pub depth: usize,
    /// Which of the five hives this node belongs to (0–4), for colour.
    pub root_index: usize,
    pub subkey_count: usize,
    pub value_count: usize,
    pub last_write: Option<i64>,
}

impl MapNode {
    /// Visual weight: busier keys draw bigger, log-scaled so a key
    /// with 10,000 subkeys does not swallow the canvas.
    pub fn weight(&self) -> f32 {
        1.0 + ((self.subkey_count + self.value_count) as f32).ln_1p()
    }
}

#[derive(Clone, Debug, Default)]
pub struct StructureMap {
    pub nodes: Vec<MapNode>,
    pub truncated: bool,
    pub cancelled: bool,
    /// Human label of what was mapped (root path or "all hives").
    pub title: String,
}

fn root_index_of(path: &str) -> usize {
    ROOTS
        .iter()
        .position(|r| path == *r || path.starts_with(&format!("{r}\\")))
        .unwrap_or(0)
}

/// Sample `roots` breadth-first. With several roots a synthetic
/// centre node is added so the layout has one origin. Progress
/// reports nodes sampled so far.
pub fn build_structure(
    backend: &dyn RegistryBackend,
    roots: &[RegPath],
    title: &str,
    options: &StructureOptions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize),
) -> StructureMap {
    let mut map = StructureMap {
        title: title.to_string(),
        ..Default::default()
    };
    let mut queue: Vec<(RegPath, Option<usize>, usize)> = Vec::new();
    if roots.len() > 1 {
        map.nodes.push(MapNode {
            path: String::new(),
            name: title.to_string(),
            parent: None,
            depth: 0,
            root_index: 0,
            subkey_count: roots.len(),
            value_count: 0,
            last_write: None,
        });
        for root in roots {
            queue.push((root.clone(), Some(0), 1));
        }
    } else if let Some(root) = roots.first() {
        queue.push((root.clone(), None, 0));
    }
    let mut head = 0usize;
    while head < queue.len() {
        if cancel.load(Ordering::Relaxed) {
            map.cancelled = true;
            map.truncated = true;
            break;
        }
        if map.nodes.len() >= options.max_nodes {
            map.truncated = true;
            break;
        }
        let (path, parent, depth) = queue[head].clone();
        head += 1;
        let subs = backend.list_subkeys(&path).unwrap_or_default();
        let values = backend.list_values(&path).unwrap_or_default();
        let index = map.nodes.len();
        map.nodes.push(MapNode {
            name: path.name().to_string(),
            root_index: root_index_of(&path.0),
            path: path.0.clone(),
            parent,
            depth,
            subkey_count: subs.len(),
            value_count: values.len(),
            last_write: backend.key_last_write(&path),
        });
        progress(map.nodes.len());
        if depth >= options.max_depth {
            if !subs.is_empty() {
                map.truncated = true;
            }
            continue;
        }
        let mut subs = subs;
        subs.sort_by_key(|s| s.to_lowercase());
        for sub in subs {
            // Frontier bound: sampled + queued never exceeds the cap
            // by more than the current node's children check below.
            if map.nodes.len() + (queue.len() - head) >= options.max_nodes {
                map.truncated = true;
                break;
            }
            queue.push((path.join(&sub), Some(index), depth + 1));
        }
    }
    map
}

/// Radial layout: centre at origin, radius grows with depth, each
/// subtree owns an angular wedge proportional to its leaf count.
/// Coordinates are in "depth units"; the UI scales/translates.
/// Returns one (x, y) per node, same order as `map.nodes`.
pub fn layout_radial(map: &StructureMap) -> Vec<(f32, f32)> {
    let n = map.nodes.len();
    let mut positions = vec![(0.0f32, 0.0f32); n];
    if n == 0 {
        return positions;
    }
    let children = children_of(map);
    // Leaf counts bottom-up (nodes are BFS-ordered, so reverse works:
    // every child has a higher index than its parent).
    let mut leaves = vec![1usize; n];
    for i in (0..n).rev() {
        if !children[i].is_empty() {
            leaves[i] = children[i].iter().map(|&c| leaves[c]).sum();
        }
    }
    fn place(
        node: usize,
        start: f32,
        end: f32,
        children: &[Vec<usize>],
        leaves: &[usize],
        map: &StructureMap,
        positions: &mut [(f32, f32)],
    ) {
        let depth = map.nodes[node].depth as f32;
        if depth == 0.0 {
            positions[node] = (0.0, 0.0);
        } else {
            let angle = (start + end) / 2.0;
            positions[node] = (depth * angle.cos(), depth * angle.sin());
        }
        let total: usize = children[node].iter().map(|&c| leaves[c]).sum();
        if total == 0 {
            return;
        }
        let mut cursor = start;
        for &child in &children[node] {
            let span = (end - start) * leaves[child] as f32 / total as f32;
            place(
                child,
                cursor,
                cursor + span,
                children,
                leaves,
                map,
                positions,
            );
            cursor += span;
        }
    }
    // Roots are nodes without a parent; normally exactly one.
    let roots: Vec<usize> = (0..n).filter(|&i| map.nodes[i].parent.is_none()).collect();
    let total: usize = roots.iter().map(|&r| leaves[r]).sum::<usize>().max(1);
    let mut cursor = -std::f32::consts::FRAC_PI_2;
    for root in roots {
        let span = std::f32::consts::TAU * leaves[root] as f32 / total as f32;
        place(
            root,
            cursor,
            cursor + span,
            &children,
            &leaves,
            map,
            &mut positions,
        );
        cursor += span;
    }
    positions
}

fn children_of(map: &StructureMap) -> Vec<Vec<usize>> {
    let mut children = vec![Vec::new(); map.nodes.len()];
    for (i, node) in map.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            if parent < children.len() {
                children[parent].push(i);
            }
        }
    }
    children
}

/// Colour per hive, shared by canvas and SVG so they match.
pub const ROOT_COLORS: [&str; 5] = ["#4f8ff7", "#34a853", "#f29900", "#a142f4", "#e8710a"];

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Render the map as a standalone SVG document (no external refs).
pub fn render_svg(map: &StructureMap, positions: &[(f32, f32)], truncated_note: &str) -> String {
    let size = 1200.0f32;
    let max_radius = positions
        .iter()
        .map(|(x, y)| x.abs().max(y.abs()))
        .fold(1.0f32, f32::max);
    let scale = (size / 2.0 - 40.0) / max_radius;
    let to_px = |(x, y): (f32, f32)| (size / 2.0 + x * scale, size / 2.0 + y * scale);
    let mut out = String::new();
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 {size} {size}\">\n"
    ));
    out.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#101418\"/>\n");
    out.push_str(&format!(
        "<text x=\"24\" y=\"36\" fill=\"#e8eaed\" font-family=\"sans-serif\" font-size=\"20\">{}</text>\n",
        escape_xml(&map.title)
    ));
    if map.truncated {
        out.push_str(&format!(
            "<text x=\"24\" y=\"62\" fill=\"#f29900\" font-family=\"sans-serif\" font-size=\"14\">{}</text>\n",
            escape_xml(truncated_note)
        ));
    }
    for (i, node) in map.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            if parent < positions.len() {
                let (x1, y1) = to_px(positions[parent]);
                let (x2, y2) = to_px(positions[i]);
                out.push_str(&format!(
                    "<line x1=\"{x1:.1}\" y1=\"{y1:.1}\" x2=\"{x2:.1}\" y2=\"{y2:.1}\" stroke=\"#3c4043\" stroke-width=\"1\"/>\n"
                ));
            }
        }
    }
    for (i, node) in map.nodes.iter().enumerate() {
        let (x, y) = to_px(positions[i]);
        let r = 3.0 + node.weight() * 2.2;
        let color = ROOT_COLORS[node.root_index.min(4)];
        out.push_str(&format!(
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{r:.1}\" fill=\"{color}\"><title>{} ({} subkeys, {} values)</title></circle>\n",
            escape_xml(if node.path.is_empty() { &node.name } else { &node.path }),
            node.subkey_count,
            node.value_count
        ));
        if node.depth <= 2 {
            out.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#e8eaed\" font-family=\"sans-serif\" font-size=\"12\">{}</text>\n",
                x + r + 3.0,
                y + 4.0,
                escape_xml(&node.name)
            ));
        }
    }
    out.push_str("</svg>\n");
    out
}

/// Wrap the SVG in a self-contained HTML page.
pub fn render_html(map: &StructureMap, positions: &[(f32, f32)], truncated_note: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{}</title></head>\
         <body style=\"margin:0;background:#101418\">{}</body></html>\n",
        escape_xml(&map.title),
        render_svg(map, positions, truncated_note)
    )
}
