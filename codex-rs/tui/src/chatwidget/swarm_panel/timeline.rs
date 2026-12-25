//! Task windows include verification, rework and integration. Count overlaps in
//! milliseconds before projecting onto terminal cells so rounding cannot invent parallelism.
use super::{elapsed, text};
use ratatui::{style::Stylize, text::Line};
use serde_json::Value;

type Window = (i64, i64);

fn window(task: &Value, end: i64) -> Option<Window> {
    let start = task["started_ms"].as_i64()?;
    let finish = task["finished_ms"].as_i64().or_else(|| {
        matches!(
            task["state"].as_str(),
            Some("RUNNING" | "CHANGES_REQUESTED" | "REPORTED")
        )
        .then_some(end)
    })?;
    (finish >= start).then_some((start, finish))
}

#[derive(Default)]
pub(super) struct Timeline {
    pub peak: usize,
    pub parallel_ms: i64,
    parallel: Vec<Window>,
}

impl Timeline {
    pub fn new(tasks: &[Value], end: i64) -> Self {
        let mut events = Vec::new();
        for (a, b) in tasks.iter().filter_map(|t| window(t, end)) {
            if a < b {
                events.extend([(a, 1i32), (b, -1)]);
            }
        }
        // End events sort before starts at a shared boundary.
        events.sort_unstable();
        let mut timeline = Self::default();
        let mut active = 0;
        let mut prev = 0;
        for (at, delta) in events {
            if active >= 2 && at > prev {
                timeline.parallel.push((prev, at));
                timeline.parallel_ms += at - prev;
            }
            active += delta;
            timeline.peak = timeline.peak.max(active as usize);
            prev = at;
        }
        timeline
    }

    pub fn summary(&self) -> Line<'static> {
        Line::from(format!(
            "Peak {} · parallel {}",
            self.peak,
            elapsed(&Value::from(0), self.parallel_ms.saturating_add(500))
        ))
        .yellow()
    }

    pub fn lines(
        &self,
        tasks: &[Value],
        start: &Value,
        end: i64,
        width: usize,
        selected: usize,
    ) -> Vec<Line<'static>> {
        let Some(origin) = start.as_i64() else {
            return vec![Line::from("Timing unavailable for this run.")];
        };
        let span = end.saturating_sub(origin).max(1);
        let name_width = tasks
            .iter()
            .map(|t| text(&t["task_id"]).len())
            .max()
            .unwrap_or(1)
            .min(13)
            .min(width / 3);
        let columns = width.saturating_sub(name_width + 3).max(1);
        let mut rows = vec![
            self.summary(),
            Line::from("█ solo  ▓ parallel  · idle").dim(),
        ];
        let end_label = elapsed(start, end);
        rows.push(
            Line::from(format!(
                "{:pad$}00:00{:>right$}",
                "",
                end_label,
                pad = name_width + 3,
                right = columns.saturating_sub(5)
            ))
            .dim(),
        );
        let mut sorted = tasks.iter().enumerate().collect::<Vec<_>>();
        sorted.sort_by_key(|(_, t)| t["started_ms"].as_i64().unwrap_or(i64::MAX));
        for (i, t) in sorted {
            let name = text(&t["task_id"]);
            let marker = if selected == i { "›" } else { " " };
            let mut row = Line::from(format!("{marker}{name:name_width$.name_width$} │"));
            let Some((a, b)) = window(t, end) else {
                row.push_span(text(&t["state"]).dim());
                rows.push(row);
                continue;
            };
            for col in 0..columns {
                let boundary = |k: usize| {
                    origin.saturating_add((i128::from(span) * k as i128 / columns as i128) as i64)
                };
                let left = boundary(col).max(a);
                let right = boundary(col + 1).min(b);
                row.push_span(if left >= right {
                    "·".dim()
                } else if self.parallel.iter().any(|&(x, y)| x < right && left < y) {
                    "▓".yellow()
                } else {
                    "█".cyan()
                });
            }
            rows.push(row);
            rows.push(
                Line::from(format!(
                    "  {} → {}  ({})",
                    elapsed(start, a),
                    elapsed(start, b),
                    elapsed(&t["started_ms"], b)
                ))
                .dim(),
            );
        }
        rows.push(Line::from("Task times include checks and rework.").dim());
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn swarm_parallel_time_is_union_not_pairwise_sum() {
        let tasks = json!([
            {"started_ms":0,"finished_ms":1000},
            {"started_ms":1000,"finished_ms":6000},
            {"started_ms":1500,"finished_ms":4500},
            {"started_ms":2000,"state":"RUNNING"},
            {"state":"PENDING"}]);
        let chart = Timeline::new(tasks.as_array().expect("array"), 7000);
        assert_eq!((chart.peak, chart.parallel_ms), (3, 4500));
    }
    #[test]
    fn swarm_touching_tasks_are_serial() {
        let tasks =
            json!([{"started_ms":0,"finished_ms":1000},{"started_ms":1000,"finished_ms":1500}]);
        let chart = Timeline::new(tasks.as_array().expect("array"), 1500);
        assert_eq!((chart.peak, chart.parallel_ms), (1, 0));
    }
    #[test]
    fn swarm_chart_aligns_live_and_finished_tasks() {
        let tasks = [
            json!({"task_id":"b","started_ms":5000,"state":"RUNNING"}),
            json!({"task_id":"a","started_ms":0,"finished_ms":7000}),
        ];
        let rows = Timeline::new(&tasks, 10000).lines(&tasks, &json!(0), 10000, 14, 0);
        assert_eq!(rows[3].to_string(), " a │█████▓▓···");
        assert_eq!(rows[5].to_string(), "›b │·····▓▓███");
    }
}
