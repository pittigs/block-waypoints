//! Where the waypoints' labels go on the screen so that they don't cover each other, in plain Rust.

type Rect = [f32; 4];

/// How near the crosshair an icon has to be for its waypoint to be the one looked at.
const FOCUS: f32 = 30.0;
/// Labels given a place of their own; past that the screen is full, and only icons show.
const PLACED: usize = 200;
const GAP: f32 = 2.0;

pub struct Label {
    /// The middle of the icon.
    pub at: [f32; 2],
    pub icon: f32,
    /// What the text needs; zero for none.
    pub text: [f32; 2],
}

#[derive(Debug, Default, PartialEq)]
pub struct Layout {
    /// The left top corner of each label's text, None where there is no room for it.
    pub texts: Vec<Option<[f32; 2]>>,
    /// How many labels without room lie under each one.
    pub more: Vec<usize>,
    /// The waypoint looked at.
    pub focus: Option<usize>,
}

fn overlap(a: Rect, b: Rect) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}
/// Under the icon, and where else the text may go when that is taken.
fn places(l: &Label) -> [[f32; 2]; 4] {
    let ([x, y], [w, h], r) = (l.at, l.text, l.icon / 2.0 + GAP);
    [[x - w / 2.0, y + r], [x - w / 2.0, y - r - h], [x + r, y - h / 2.0], [x - r - w, y - h / 2.0]]
}

/// Places the texts of `labels`, the most important first. The one nearest the crosshair at
/// `middle` comes before all others, so it can always be read.
pub fn place(labels: &[Label], middle: [f32; 2]) -> Layout {
    let off = |l: &Label| (l.at[0] - middle[0]).hypot(l.at[1] - middle[1]);
    let focus = (0..labels.len())
        .filter(|i| off(&labels[*i]) <= FOCUS)
        .min_by(|a, b| off(&labels[*a]).total_cmp(&off(&labels[*b])));
    let mut out = Layout { texts: vec![None; labels.len()], more: vec![0; labels.len()], focus };
    // What is taken, and by which label.
    let mut taken: Vec<(Rect, usize)> = Vec::new();
    let order = focus.into_iter().chain((0..labels.len()).filter(|i| Some(*i) != focus));
    for i in order.take(PLACED) {
        let l = &labels[i];
        if l.text[0] <= 0.0 || l.text[1] <= 0.0 {
            continue;
        }
        let rect = |p: [f32; 2]| [p[0], p[1], l.text[0], l.text[1]];
        let free = places(l).into_iter().find(|p| !taken.iter().any(|(t, _)| overlap(*t, rect(*p))));
        match free {
            Some(p) => {
                out.texts[i] = Some(p);
                taken.push((rect(p), i));
                let r = l.icon / 2.0;
                taken.push(([l.at[0] - r, l.at[1] - r, l.icon, l.icon], i));
            }
            None => {
                let under = rect(places(l)[0]);
                if let Some((_, by)) = taken.iter().find(|(t, _)| overlap(*t, under)) {
                    out.more[*by] += 1;
                }
            }
        }
    }
    out
}

/// Where the arrow to something out of sight goes: on a frame `margin` inside the screen of `size`
/// (left and right, top, bottom), and which way it points. `to` is the way there from the camera.
pub fn edge(yaw: f32, pitch: f32, to: [f64; 3], size: [f32; 2], margin: [f32; 3]) -> ([f32; 2], [f32; 2]) {
    let ((ys, yc), (ps, pc)) = ((yaw as f64).to_radians().sin_cos(), (pitch as f64).to_radians().sin_cos());
    let right = -yc * to[0] - ys * to[2];
    let up = -ys * ps * to[0] + pc * to[1] + yc * ps * to[2];
    let ahead = -ys * pc * to[0] - ps * to[1] + yc * pc * to[2];
    // What is behind is a turn to the side, whatever its height.
    let right = if ahead < 0.0 { right.hypot(ahead).copysign(right) } else { right };
    let long = right.hypot(up).max(1e-6);
    let [x, y] = [(right / long) as f32, (-up / long) as f32];
    let (half, high) = ((size[0] / 2.0 - margin[0]).max(1.0), (size[1] - margin[1] - margin[2]).max(2.0) / 2.0);
    let far = (half / x.abs().max(1e-6)).min(high / y.abs().max(1e-6));
    ([size[0] / 2.0 + x * far, margin[1] + high + y * far], [x, y])
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIDDLE: [f32; 2] = [200.0, 100.0];
    fn label(x: f32, y: f32) -> Label {
        Label { at: [x, y], icon: 14.0, text: [60.0, 18.0] }
    }
    fn rects(labels: &[Label], layout: &Layout) -> Vec<Rect> {
        labels.iter().zip(&layout.texts).filter_map(|(l, t)| t.map(|t| [t[0], t[1], l.text[0], l.text[1]])).collect()
    }

    #[test]
    fn a_lone_label_stays_under_its_icon() {
        let layout = place(&[label(50.0, 50.0), label(300.0, 50.0)], MIDDLE);
        assert_eq!(layout.texts, vec![Some([20.0, 59.0]), Some([270.0, 59.0])]);
        assert_eq!((layout.more, layout.focus), (vec![0, 0], None));
    }
    #[test]
    fn labels_in_a_line_make_room_or_are_counted() {
        let labels: Vec<Label> = (0..9).map(|i| label(50.0 + i as f32, 50.0)).collect();
        let layout = place(&labels, MIDDLE);
        let shown = rects(&labels, &layout);
        for (i, a) in shown.iter().enumerate() {
            assert!(!shown[i + 1..].iter().any(|b| overlap(*a, *b)));
        }
        assert!(layout.texts[0].is_some() && shown.len() > 1);
        assert_eq!(layout.more.iter().sum::<usize>() + shown.len(), 9);
    }
    #[test]
    fn the_one_at_the_crosshair_comes_first() {
        let mut labels: Vec<Label> = (0..12).map(|i| label(200.0 + 3.0 * i as f32, 104.0)).collect();
        labels.reverse();
        let layout = place(&labels, MIDDLE);
        assert_eq!(layout.focus, Some(11));
        assert_eq!(layout.texts[11], Some([170.0, 113.0]));
    }
    #[test]
    fn the_arrow_points_the_shorter_way() {
        let size = [400.0, 200.0];
        let at = |yaw, pitch, to| edge(yaw, pitch, to, size, [20.0, 20.0, 40.0]);
        let close = |a: [f32; 2], b: [f32; 2]| (0..2).all(|i| (a[i] - b[i]).abs() < 0.1);
        // Looking south, west is right and east is left.
        assert!(close(at(0.0, 0.0, [-9.0, 0.0, 0.1]).0, [380.0, 90.0]));
        assert!(close(at(0.0, 0.0, [9.0, 0.0, 0.1]).0, [20.0, 90.0]));
        // Looking west, south is left.
        assert!(close(at(90.0, 0.0, [0.0, 0.0, 9.0]).1, [-1.0, 0.0]));
        assert!(close(at(0.0, 0.0, [0.0, 50.0, 1.0]).0, [200.0, 20.0]));
        // Looking straight down, what lies ahead is up.
        assert!(close(at(0.0, 90.0, [0.0, 0.0, 9.0]).1, [0.0, -1.0]));
        // What is behind is at the side, also when it is a little lower.
        assert!(close(at(0.0, 0.0, [0.0, 0.0, -9.0]).1, [1.0, 0.0]));
        assert!(close(at(0.0, 0.0, [0.001, -0.5, -9.0]).1, [-1.0, 0.05]));
    }
    #[test]
    fn a_label_without_text_takes_no_room() {
        let mut none = label(50.0, 50.0);
        none.text = [0.0; 2];
        let layout = place(&[none, label(50.0, 50.0)], MIDDLE);
        assert_eq!(layout.texts, vec![None, Some([20.0, 59.0])]);
    }
}
