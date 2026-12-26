//! A mission's steps as a drawing: from left to right what waits for what,
//! with steps that can run at the same time under each other. The page lists
//! the same steps in words.

use std::collections::HashMap;

use aivyx_ipc::{TeamStepState, TeamStepView};
use aivyx_line::visible;
use dioxus::prelude::*;

const COL: f64 = 190.0;
const ROW: f64 = 74.0;
/// Letters of a name that fit in a column.
const NAME: usize = 18;

/// The column and row of every step. A step stands one to the right of the
/// last it waits for.
fn places(steps: &[TeamStepView]) -> Vec<(usize, usize)> {
    let at: HashMap<&str, usize> = steps.iter().enumerate().map(|(i, s)| (s.step_id.as_str(), i)).collect();
    let mut col = vec![0; steps.len()];
    // As many rounds as there are steps settle any plan. A plan that waits
    // for itself stops there too.
    for _ in 0..steps.len() {
        let mut moved = false;
        for (i, s) in steps.iter().enumerate() {
            let c = s.deps.iter().filter_map(|d| at.get(d.as_str())).map(|d| col[*d] + 1).max().unwrap_or(0).min(steps.len() - 1);
            moved |= c != col[i];
            col[i] = c;
        }
        if !moved {
            break;
        }
    }
    let mut rows: HashMap<usize, usize> = HashMap::new();
    col.into_iter()
        .map(|c| {
            let row = rows.entry(c).or_default();
            *row += 1;
            (c, *row - 1)
        })
        .collect()
}

fn short(name: &str) -> String {
    let name = visible(name);
    if name.chars().count() <= NAME { name.into_owned() } else { name.chars().take(NAME - 1).chain(['…']).collect() }
}

#[component]
pub fn StepsDrawing(steps: Vec<TeamStepView>) -> Element {
    let at = places(&steps);
    let cols = at.iter().map(|p| p.0 + 1).max().unwrap_or(0);
    let rows = at.iter().map(|p| p.1 + 1).max().unwrap_or(0);
    // A single file says no more than the list does.
    if cols < 2 || rows < 2 {
        return rsx! {};
    }
    let (w, h) = (cols as f64 * COL, rows as f64 * ROW);
    let xy = |(c, r): (usize, usize)| (c as f64 * COL + COL / 2.0, r as f64 * ROW + 24.0);
    let index: HashMap<&str, usize> = steps.iter().enumerate().map(|(i, s)| (s.step_id.as_str(), i)).collect();
    let lines: Vec<_> = steps
        .iter()
        .enumerate()
        .flat_map(|(i, s)| s.deps.iter().filter_map(|d| index.get(d.as_str())).map(move |d| (*d, i)).collect::<Vec<_>>())
        .map(|(from, to)| (format!("{from}-{to}"), xy(at[from]), xy(at[to])))
        .collect();
    let dots: Vec<_> = steps
        .iter()
        .zip(&at)
        .map(|(s, p)| {
            let class = match s.state {
                TeamStepState::Pending => "todo",
                TeamStepState::Running => "works",
                TeamStepState::Awaiting => "waits",
                TeamStepState::Done => "ended",
                TeamStepState::Rejected => "refused",
            };
            (s.step_id.clone(), class, xy(*p), short(&s.step_id))
        })
        .collect();
    rsx! {
        div { class: "steps-drawing",
            svg { view_box: "0 0 {w} {h}", style: "width: {w}px", role: "img", "aria-label": "What waits for what. The list says the same in words.",
                for (key, (x1, y1), (x2, y2)) in lines {
                    line { key: "{key}", x1: "{x1}", y1: "{y1}", x2: "{x2}", y2: "{y2}" }
                }
                for (key, class, (x, y), name) in dots {
                    g { key: "{key}", class,
                        circle { cx: "{x}", cy: "{y}", r: "11" }
                        text { x: "{x}", y: "{y + 32.0}", text_anchor: "middle", "{name}" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, deps: &[&str]) -> TeamStepView {
        TeamStepView {
            label: String::new(), state: TeamStepState::Pending, step_id: id.into(), member: "m".into(), kind: "delegate".into(),
            deps: deps.iter().map(|d| d.to_string()).collect(),
        }
    }

    #[test]
    fn a_step_stands_right_of_all_it_waits_for() {
        let plan = [step("end", &["b", "a"]), step("a", &[]), step("b", &["a"]), step("c", &["a", "gone"])];
        assert_eq!(places(&plan), [(2, 0), (0, 0), (1, 0), (1, 1)]);
    }

    #[test]
    fn a_plan_that_waits_for_itself_still_has_places() {
        let plan = [step("a", &["b"]), step("b", &["a"])];
        assert!(places(&plan).iter().all(|p| p.0 < 2));
        assert!(places(&[]).is_empty());
    }
}
