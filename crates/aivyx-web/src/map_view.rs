//! A map of things and how they connect: circles sized by how much is known,
//! and lines between them. It is for looking around with a mouse; whoever
//! shows one lists the same things as strips below it.

use std::collections::HashMap;

use dioxus::prelude::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Dot {
    pub name: String,
    /// How much is known about it.
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tie {
    pub from: String,
    pub to: String,
    pub weight: f32,
    /// What the tie means. One with a meaning has a direction too.
    pub says: Option<String>,
}

/// Past this many dots the names would cover each other, so only the one
/// under the pointer has its name.
const NAMES_UP_TO: usize = 25;

/// The map itself. It is drawn the same way every time.
#[component]
pub fn Map(dots: Vec<Dot>, ties: Vec<Tie>, on_select: EventHandler<String>) -> Element {
    // Laid out again only when what is on it changes, not on every drag.
    let layout = use_memo(use_reactive!(|dots, ties| {
        let pos = compute_layout(&dots, &ties);
        let sides = label_sides(&dots, &pos);
        (pos, sides)
    }));
    let (pos, sides) = layout();
    let named = dots.len() <= NAMES_UP_TO;
    let mut hovered = use_signal(|| None::<usize>);
    let mut zoom = use_signal(|| 1.0_f64);
    let mut pan = use_signal(|| (0.0_f64, 0.0_f64));
    let mut dragging = use_signal(|| None::<(f64, f64)>);
    let (x, y) = pan();
    let (w, h) = (GRAPH_W / zoom(), GRAPH_H / zoom());
    // Closer or further, around the middle of what is in sight.
    let mut scale = move |by: f64| {
        let new = (zoom() * by).clamp(0.5, 3.0);
        let (x, y) = pan();
        pan.set((x + (GRAPH_W / zoom() - GRAPH_W / new) / 2.0, y + (GRAPH_H / zoom() - GRAPH_H / new) / 2.0));
        zoom.set(new);
    };
    let idx: HashMap<&str, usize> = dots.iter().enumerate().map(|(i, d)| (d.name.as_str(), i)).collect();
    let most = ties.iter().map(|t| t.weight).fold(0.1_f32, f32::max);
    let lines: Vec<_> = ties
        .iter()
        .filter_map(|t| {
            let (i, j) = (*idx.get(t.from.as_str())?, *idx.get(t.to.as_str())?);
            let ((x1, y1), (cx, cy)) = (pos[i], pos[j]);
            let (dx, dy) = (cx - x1, cy - y1);
            let length = (dx * dx + dy * dy).sqrt().max(0.01);
            // An arrow stops at the rim of the dot, where it can be seen.
            let short = if t.says.is_some() { node_radius(dots[j].size) + 4.0 } else { 0.0 };
            let end = (cx - dx / length * short, cy - dy / length * short);
            let share = (t.weight / most).clamp(0.1, 1.0) as f64;
            let middle = ((x1 + cx) / 2.0, (y1 + cy) / 2.0 - 3.0);
            Some(((x1, y1), end, middle, 0.8 + share * 2.6, t.says.clone()))
        })
        .collect();
    let circles: Vec<_> = dots
        .iter()
        .enumerate()
        .map(|(i, dot)| {
            let ((x, y), r, half) = (pos[i], node_radius(dot.size), label_width(&dot.name) / 2.0);
            // A name by the edge moves in, so all of it shows.
            let tx = x.min(GRAPH_W - half).max(half);
            let ty = if sides[i] > 0.0 { y + r + 12.0 } else { y - r - 5.0 };
            (dot.name.clone(), (x, y), r, (tx, ty))
        })
        .collect();

    rsx! {
        div { class: "map",
            div { class: "map-frame",
                svg {
                    role: "img",
                    "aria-label": "A map. Everything on it is in the list below.",
                    view_box: "{x} {y} {w} {h}",
                    onmousedown: move |e| {
                        let p = e.client_coordinates();
                        dragging.set(Some((p.x, p.y)));
                    },
                    onmousemove: move |e| {
                        if let Some((sx, sy)) = dragging() {
                            let p = e.client_coordinates();
                            let (px, py) = pan();
                            pan.set((px - (p.x - sx) / zoom(), py - (p.y - sy) / zoom()));
                            dragging.set(Some((p.x, p.y)));
                        }
                    },
                    onmouseup: move |_| dragging.set(None),
                    onmouseleave: move |_| dragging.set(None),
                    defs {
                        marker {
                            id: "map-arrow", view_box: "0 0 10 10", ref_x: "9", ref_y: "5",
                            marker_width: "9", marker_height: "9", marker_units: "userSpaceOnUse", orient: "auto-start-reverse",
                            path { d: "M 0 0 L 10 5 L 0 10 z", class: "map-arrow" }
                        }
                    }
                    for (i, ((x1, y1), (x2, y2), (mx, my), width, says)) in lines.into_iter().enumerate() {
                        line {
                            key: "t{i}", class: "map-tie", x1: "{x1}", y1: "{y1}", x2: "{x2}", y2: "{y2}", stroke_width: "{width}",
                            marker_end: if says.is_some() { "url(#map-arrow)" },
                        }
                        if let Some(says) = says.as_ref().filter(|_| named) {
                            text { key: "s{i}", class: "map-says", x: "{mx}", y: "{my}", text_anchor: "middle", "{says}" }
                        }
                    }
                    for (i, (name, (cx, cy), r, (tx, ty))) in circles.into_iter().enumerate() {
                        g {
                            key: "d{i}", class: "map-dot",
                            onclick: { let name = name.clone(); move |_| on_select.call(name.clone()) },
                            onmouseenter: move |_| hovered.set(Some(i)),
                            onmouseleave: move |_| if hovered() == Some(i) { hovered.set(None) },
                            circle { cx: "{cx}", cy: "{cy}", r: "{r}" }
                            if named || hovered() == Some(i) {
                                text { x: "{tx}", y: "{ty}", text_anchor: "middle", "{name}" }
                            }
                        }
                    }
                }
            }
            div { class: "map-foot",
                button { class: "btn", onclick: move |_| scale(1.25), "Closer" }
                button { class: "btn", onclick: move |_| scale(0.8), "Further" }
                p { "Drag to move it. Press a dot to open it below." }
            }
        }
    }
}

/// The graph canvas size (SVG viewBox units).
const GRAPH_W: f64 = 760.0;
const GRAPH_H: f64 = 460.0;

/// A stable, deterministic hash of a topic name — seeds the layout so the graph
/// doesn't jitter between renders.
fn stable_hash(s: &str) -> u64 {
    // FNV-1a.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Deterministic Fruchterman–Reingold layout: repulsion between all nodes,
/// attraction along (weighted) edges, cooled over a fixed iteration count.
/// Returns one `(x, y)` per node, index-aligned with `nodes`.
fn compute_layout(nodes: &[Dot], edges: &[Tie]) -> Vec<(f64, f64)> {
    let n = nodes.len();
    if n == 0 {
        return Vec::new();
    }
    let k = (GRAPH_W * GRAPH_H / n as f64).sqrt() * 0.5; // ideal edge length
    // Seed positions on a spiral from a stable per-topic hash.
    let mut pos: Vec<(f64, f64)> = nodes
        .iter()
        .map(|node| {
            let h = stable_hash(&node.name);
            let ang = (h % 628) as f64 / 100.0; // 0..2π
            let r = 40.0 + (h / 628 % 170) as f64;
            (GRAPH_W / 2.0 + r * ang.cos(), GRAPH_H / 2.0 + r * ang.sin())
        })
        .collect();
    let idx: HashMap<&str, usize> =
        nodes.iter().enumerate().map(|(i, nd)| (nd.name.as_str(), i)).collect();

    let mut temp = GRAPH_W / 8.0;
    for _ in 0..220 {
        let mut disp = vec![(0.0_f64, 0.0_f64); n];
        // Repulsion (all pairs).
        for i in 0..n {
            for j in (i + 1)..n {
                let dx = pos[i].0 - pos[j].0;
                let dy = pos[i].1 - pos[j].1;
                let d = (dx * dx + dy * dy).sqrt().max(0.01);
                let f = k * k / d;
                let (ux, uy) = (dx / d * f, dy / d * f);
                disp[i].0 += ux;
                disp[i].1 += uy;
                disp[j].0 -= ux;
                disp[j].1 -= uy;
            }
        }
        // Attraction along edges (stronger for higher-affinity pairs).
        for e in edges {
            if let (Some(&i), Some(&j)) = (idx.get(e.from.as_str()), idx.get(e.to.as_str())) {
                let w = (e.weight.max(0.1) as f64).min(4.0);
                let dx = pos[i].0 - pos[j].0;
                let dy = pos[i].1 - pos[j].1;
                let d = (dx * dx + dy * dy).sqrt().max(0.01);
                let f = d * d / k * (0.5 + 0.25 * w);
                let (ux, uy) = (dx / d * f, dy / d * f);
                disp[i].0 -= ux;
                disp[i].1 -= uy;
                disp[j].0 += ux;
                disp[j].1 += uy;
            }
        }
        // A pull to the middle, so that groups without a tie between them stay
        // together and don't end up in the corners. The map is wide, so it
        // pulls harder up and down.
        for (d, p) in disp.iter_mut().zip(&pos) {
            d.0 += (GRAPH_W / 2.0 - p.0) * 0.9;
            d.1 += (GRAPH_H / 2.0 - p.1) * 1.6;
        }
        // Apply, capped by temperature, clamped to the canvas.
        for i in 0..n {
            let dl = (disp[i].0 * disp[i].0 + disp[i].1 * disp[i].1).sqrt().max(0.01);
            let mv = dl.min(temp);
            pos[i].0 = (pos[i].0 + disp[i].0 / dl * mv).clamp(28.0, GRAPH_W - 28.0);
            pos[i].1 = (pos[i].1 + disp[i].1 / dl * mv).clamp(28.0, GRAPH_H - 28.0);
        }
        temp *= 0.965;
    }
    pos
}

/// A dot's radius (sqrt-scaled, clamped).
fn node_radius(size: u32) -> f64 {
    (6.0 + (size as f64).sqrt() * 3.0).min(24.0)
}

/// Approximate on-screen width of a label in SVG viewBox units. No real
/// text-measurement API exists outside the DOM, so this is a fixed
/// per-character estimate tuned to `.mem-node text`'s font-size — a
/// heuristic for a collision *check*, not a pixel-perfect layout.
const LABEL_CHAR_WIDTH: f64 = 6.0;
const LABEL_HEIGHT: f64 = 12.0;

fn label_width(label: &str) -> f64 {
    label.chars().count() as f64 * LABEL_CHAR_WIDTH
}

/// Two labels "collide" when their approximate bounding boxes — centered
/// on `(ax, ay)`/`(bx, by)`, `label_width` wide, `LABEL_HEIGHT` tall —
/// overlap.
fn labels_collide(ax: f64, ay: f64, a_label: &str, bx: f64, by: f64, b_label: &str) -> bool {
    let (aw, bw) = (label_width(a_label), label_width(b_label));
    let dx = (ax - bx).abs();
    let dy = (ay - by).abs();
    dx < (aw + bw) / 2.0 && dy < LABEL_HEIGHT
}

/// One label placement side per node, in `nodes`/`pos` order: `1.0` places
/// the label below the node (today's only behavior), `-1.0` places it
/// above. A node's label goes above only when placing it below would
/// collide with an EARLIER node's label at that node's own decided side —
/// a single greedy left-to-right pass, not a full layout solve, but
/// enough to break the dense-cluster case that made every label overlap.
fn label_sides(nodes: &[Dot], pos: &[(f64, f64)]) -> Vec<f64> {
    let mut sides: Vec<f64> = Vec::with_capacity(nodes.len());
    for i in 0..nodes.len() {
        let (xi, yi) = pos[i];
        let ri = node_radius(nodes[i].size);
        let below = yi + ri + 11.0;
        let collides = (0..i).any(|j| {
            let (xj, yj) = pos[j];
            let rj = node_radius(nodes[j].size);
            let yj_label = yj + sides[j] * (rj + 11.0);
            labels_collide(xi, below, &nodes[i].name, xj, yj_label, &nodes[j].name)
        });
        sides.push(if collides { -1.0 } else { 1.0 });
    }
    sides
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, size: u32) -> Dot {
        Dot { name: name.to_string(), size }
    }

    #[test]
    fn far_apart_labels_both_go_below() {
        let nodes = vec![node("alpha", 1), node("beta", 1)];
        let pos = vec![(0.0, 0.0), (500.0, 400.0)];
        let sides = label_sides(&nodes, &pos);
        assert_eq!(sides, vec![1.0, 1.0]);
    }

    #[test]
    fn dots_without_ties_stay_off_the_edges_and_apart() {
        let dots: Vec<Dot> = (0..12).map(|i| node(&format!("topic-{i}"), 2)).collect();
        let pos = compute_layout(&dots, &[]);
        for (i, a) in pos.iter().enumerate() {
            assert!(a.0 > 40.0 && a.0 < GRAPH_W - 40.0 && a.1 > 30.0 && a.1 < GRAPH_H - 30.0, "{i} is at {a:?}");
            for b in &pos[..i] {
                assert!((a.0 - b.0).hypot(a.1 - b.1) > 40.0, "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn close_labels_alternate_to_avoid_collision() {
        let nodes = vec![node("alpha", 1), node("beta", 1)];
        // Same y, close x — "below" placement for both would overlap.
        let pos = vec![(100.0, 100.0), (108.0, 100.0)];
        let sides = label_sides(&nodes, &pos);
        assert_eq!(sides[0], 1.0);
        assert_eq!(sides[1], -1.0);
    }
}
