//! Deterministic relation-graph layout and camera math. Layout is pure so the
//! same input always produces the same positions; pinned nodes override the
//! computed position, and one transform serves both painting and hit testing.
//! / 确定性的关系图布局与相机数学。布局是纯函数：同一输入总得到同一位置；
//! 图钉覆盖计算位置，绘制与命中共用同一变换。

use std::collections::HashMap;

/// A world-space node: the focus at the origin, first-hop neighbours on an
/// inner ring, second-hop nodes on an outer ring.
/// / 世界坐标节点：焦点在原点，一跳邻居在内环，二跳节点在外环。
#[derive(Debug, Clone, PartialEq)]
pub struct GraphNode {
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    /// Ring index: 0 focus, 1 direct neighbour, 2 second hop.
    /// / 环序号：0 焦点、1 直接邻居、2 二跳。
    pub ring: u8,
}

/// Pan/zoom state. `pan` is the screen-space position of world origin; `zoom`
/// scales world units into pixels. / 平移缩放状态：`pan` 是世界原点在屏幕上的
/// 位置，`zoom` 把世界单位换算为像素。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub pan_x: f64,
    pub pan_y: f64,
    pub zoom: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
        }
    }
}

impl Camera {
    pub fn zoom_at(&mut self, cursor_x: f64, cursor_y: f64, factor: f64) {
        let next = (self.zoom * factor).clamp(0.35, 2.5);
        if (next - self.zoom).abs() < f64::EPSILON {
            return;
        }
        // Keep the world point under the cursor fixed. / 光标下的世界坐标保持不动。
        let world_x = (cursor_x - self.pan_x) / self.zoom;
        let world_y = (cursor_y - self.pan_y) / self.zoom;
        self.zoom = next;
        self.pan_x = cursor_x - world_x * next;
        self.pan_y = cursor_y - world_y * next;
    }

    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        self.pan_x += dx;
        self.pan_y += dy;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn to_screen(&self, x: f64, y: f64) -> (f64, f64) {
        (self.pan_x + x * self.zoom, self.pan_y + y * self.zoom)
    }

    pub fn to_world(&self, screen_x: f64, screen_y: f64) -> (f64, f64) {
        (
            (screen_x - self.pan_x) / self.zoom,
            (screen_y - self.pan_y) / self.zoom,
        )
    }
}

/// Inner/outer ring radii in world units. / 内外环半径（世界单位）。
const INNER_RADIUS: f64 = 170.0;
const OUTER_RADIUS: f64 = 320.0;

/// Builds a deterministic layout: focus first, then neighbours sorted by name
/// evenly spaced on the inner ring, then second-hop nodes on the outer ring.
/// Pins replace the computed position for their node.
/// / 生成确定性布局：焦点、按名称排序并均分内环的一跳邻居、外环二跳节点；
/// 图钉替换对应节点的计算位置。
pub fn layout(
    focus: &str,
    nodes: &[(String, String, u8)],
    pins: &HashMap<String, (f64, f64)>,
) -> Vec<GraphNode> {
    let mut rings: [Vec<(String, String)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (id, name, ring) in nodes {
        rings[(*ring).min(2) as usize].push((id.clone(), name.clone()));
    }
    for ring in &mut rings[1..] {
        ring.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    }
    let mut laid_out = Vec::with_capacity(nodes.len());
    for (ring, entries) in rings.iter().enumerate() {
        let count = entries.len();
        for (index, (id, name)) in entries.iter().enumerate() {
            let angle = if count == 0 {
                0.0
            } else {
                -std::f64::consts::FRAC_PI_2
                    + (index as f64) * std::f64::consts::TAU / (count as f64)
            };
            let radius = match ring {
                0 => 0.0,
                1 => INNER_RADIUS,
                _ => OUTER_RADIUS,
            };
            let (mut x, mut y) = (radius * angle.cos(), radius * angle.sin());
            if let Some((pin_x, pin_y)) = pins.get(id) {
                x = *pin_x;
                y = *pin_y;
            }
            laid_out.push(GraphNode {
                id: id.clone(),
                name: name.clone(),
                x,
                y,
                ring: ring as u8,
            });
            let _ = focus;
        }
    }
    laid_out
}

/// Whether a screen point falls inside a node's circle. Radius grows with
/// zoom so hit testing matches the painted size. / 屏幕点是否落在节点圆内；
/// 半径随缩放变化，与绘制尺寸一致。
pub fn hits(node: &GraphNode, camera: &Camera, screen_x: f64, screen_y: f64) -> bool {
    let (x, y) = camera.to_screen(node.x, node.y);
    let radius = node_radius(node.ring, camera.zoom);
    let dx = screen_x - x;
    let dy = screen_y - y;
    dx * dx + dy * dy <= radius * radius
}

pub fn node_radius(ring: u8, zoom: f64) -> f64 {
    let base = if ring == 0 { 30.0 } else { 24.0 };
    base * zoom
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<(String, String, u8)> {
        vec![
            ("focus".into(), "阿青".into(), 0),
            ("b".into(), "白露".into(), 1),
            ("a".into(), "陈舟".into(), 1),
            ("c".into(), "云城".into(), 2),
        ]
    }

    #[test]
    fn layout_is_deterministic_and_ordered_by_name() {
        let first = layout("focus", &sample(), &HashMap::new());
        let second = layout("focus", &sample(), &HashMap::new());
        assert_eq!(first, second);
        let names: Vec<&str> = first.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names[0], "阿青");
        // Neighbours sorted by name: 白露 then 陈舟 (byte order).
        assert_eq!(first[1].name, "白露");
        assert_eq!(first[2].name, "陈舟");
        assert_eq!(first[3].ring, 2);
        // Inner ring nodes share a radius. / 内环节点同半径。
        let r1 = (first[1].x * first[1].x + first[1].y * first[1].y).sqrt();
        let r2 = (first[2].x * first[2].x + first[2].y * first[2].y).sqrt();
        assert!((r1 - r2).abs() < 1e-9);
        assert!((r1 - INNER_RADIUS).abs() < 1e-9);
    }

    #[test]
    fn pins_override_computed_positions() {
        let mut pins = HashMap::new();
        pins.insert("b".to_owned(), (-40.0, 70.0));
        let nodes = layout("focus", &sample(), &pins);
        let pinned = nodes.iter().find(|node| node.id == "b").unwrap();
        assert_eq!((pinned.x, pinned.y), (-40.0, 70.0));
    }

    #[test]
    fn zoom_keeps_the_cursor_world_point_fixed() {
        let mut camera = Camera::default();
        let (world_x, world_y) = camera.to_world(300.0, 200.0);
        camera.zoom_at(300.0, 200.0, 1.4);
        let (again_x, again_y) = camera.to_world(300.0, 200.0);
        assert!((world_x - again_x).abs() < 1e-9);
        assert!((world_y - again_y).abs() < 1e-9);
        assert!((camera.zoom - 1.4).abs() < 1e-9);
        // Clamping keeps extreme zooms usable. / 极端缩放被限制在可用范围。
        camera.zoom_at(0.0, 0.0, 100.0);
        assert!((camera.zoom - 2.5).abs() < 1e-9);
        camera.zoom_at(0.0, 0.0, 0.0001);
        assert!((camera.zoom - 0.35).abs() < 1e-9);
    }

    #[test]
    fn hit_testing_uses_the_painted_transform() {
        let nodes = layout("focus", &sample(), &HashMap::new());
        let mut camera = Camera::default();
        let focus = nodes.iter().find(|node| node.ring == 0).unwrap();
        let (x, y) = camera.to_screen(focus.x, focus.y);
        assert!(hits(focus, &camera, x, y));
        assert!(!hits(focus, &camera, x + 200.0, y));
        camera.pan_by(50.0, -25.0);
        camera.zoom_at(0.0, 0.0, 1.5);
        let (x, y) = camera.to_screen(focus.x, focus.y);
        assert!(hits(focus, &camera, x + 10.0, y + 10.0));
        assert!(!hits(focus, &camera, x + 100.0, y));
    }
}
