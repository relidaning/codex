//! One vertical lane per prerequisite until its last consumer. Horizontal
//! crossings (╪) do not join. A tee or elbow connects to the task on the right.
use super::{agent_color, text};
use ratatui::{style::Stylize, text::Line};
use serde_json::Value;

fn parents(task: &Value) -> impl Iterator<Item = &str> {
    task["depends_on"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

pub(super) fn lines(tasks: &[Value], width: usize, selected: usize) -> Vec<Line<'static>> {
    let names = tasks
        .iter()
        .map(|t| text(&t["task_id"]))
        .collect::<Vec<_>>();
    let mut order = Vec::new();
    while order.len() < tasks.len() {
        let Some(i) = (0..tasks.len()).find(|i| {
            !order.contains(i)
                && parents(&tasks[*i]).all(|p| order.iter().any(|&j: &usize| names[j] == p))
        }) else {
            return vec![Line::from("Invalid dependencies in snapshot").red()];
        };
        order.push(i);
    }
    let mut lanes: Vec<Option<usize>> = Vec::new();
    let mut rows = vec![Line::from("Dependencies · ╪ crossing · ├ branch").cyan()];
    for (pos, &i) in order.iter().enumerate() {
        let depends = |j: usize| parents(&tasks[i]).any(|p| p == names[j]);
        let needed = |j: usize| {
            order[pos + 1..]
                .iter()
                .any(|&k| parents(&tasks[k]).any(|p| p == names[j]))
        };
        let mut row = Line::default();
        let mut connected = false;
        for lane in &mut lanes {
            if let Some(j) = *lane {
                let symbol = if depends(j) {
                    let joining = connected;
                    connected = true;
                    if needed(j) {
                        if joining { "┼─" } else { "├─" }
                    } else {
                        *lane = None;
                        if joining { "┴─" } else { "└─" }
                    }
                } else if connected {
                    "╪─"
                } else {
                    "│ "
                };
                row.push_span(symbol.fg(agent_color(j)));
            } else {
                row.push_span(if connected { "──" } else { "  " });
            }
        }
        let color = agent_color(i);
        row.push_span(if connected { "▶ " } else { "● " });
        let label = format!("A{} {}", i + 1, names[i]).fg(color).bold();
        row.push_span(if selected == i {
            label.reversed()
        } else {
            label
        });
        row.push_span(format!(" {}", text(&tasks[i]["state"])).dim());
        rows.push(row);
        if needed(i) {
            // Start a new branch beside the node. Reuse released lanes.
            let slot = lanes
                .iter()
                .position(Option::is_none)
                .unwrap_or(lanes.len());
            let mut branch = Line::default();
            for (k, lane) in lanes.iter().enumerate() {
                if k == slot {
                    branch.push_span("┌─".fg(color));
                } else if let Some(j) = lane {
                    branch.push_span(if k < slot { "│ " } else { "╪─" }.fg(agent_color(*j)));
                } else {
                    branch.push_span(if k < slot { "  " } else { "──" });
                }
            }
            if slot == lanes.len() {
                branch.push_span("│".fg(color));
                lanes.push(Some(i));
            } else {
                branch.push_span("┘".fg(color));
                lanes[slot] = Some(i);
            }
            rows.push(branch);
        }
        while lanes.last() == Some(&None) {
            lanes.pop();
        }
    }
    if rows.iter().skip(1).any(|row| row.width() > width) {
        // Keep every edge readable even when many lanes exceed the sidebar.
        let mut compact = vec![Line::from("Dependencies · incoming → task").cyan()];
        for &i in &order {
            let deps = parents(&tasks[i])
                .map(|p| {
                    format!(
                        "A{}",
                        names.iter().position(|n| n == p).unwrap_or_default() + 1
                    )
                })
                .collect::<Vec<_>>()
                .join(" + ");
            let from = if deps.is_empty() {
                "●".into()
            } else {
                format!("{deps} →")
            };
            let line = Line::from(format!(
                "{from} A{} {} {}",
                i + 1,
                names[i],
                text(&tasks[i]["state"])
            ))
            .fg(agent_color(i));
            compact.push(if selected == i { line.reversed() } else { line });
        }
        return compact;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn swarm_graph_routes_forks_and_merges_in_dependency_order() {
        let tasks = [
            json!({"task_id":"join","depends_on":["b","c"]}),
            json!({"task_id":"a"}),
            json!({"task_id":"b","depends_on":["a"]}),
            json!({"task_id":"c","depends_on":["a"]}),
        ];
        let rows = lines(&tasks, 48, 0);
        assert!(rows[1].to_string().contains("● A2 a"));
        assert!(rows[3].to_string().contains("├─▶ A3 b"));
        assert!(rows[5].to_string().contains("└─╪─▶ A4 c"));
        assert!(rows[7].to_string().contains("└─┴─▶ A1 join"));
        assert!(
            lines(&tasks, 12, 0)
                .last()
                .unwrap()
                .to_string()
                .contains("A3 + A4 → A1")
        );
    }
}
