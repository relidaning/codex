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
        let columns = width.saturating_sub(5).max(1);
        let mut rows = vec![self.summary()];
        let mut sorted = tasks.iter().enumerate().collect::<Vec<_>>();
        sorted.sort_by_key(|(_, t)| t["started_ms"].as_i64().unwrap_or(i64::MAX));
        let mut legend = Vec::new();
        for (i, t) in sorted {
            let color = super::agent_color(i);
            let marker = if i == selected { "›" } else { " " };
            let mut row = Line::from(format!("{marker}A{:<2}│", i + 1).fg(color).bold());
            let interval = window(t, end);
            for col in 0..columns {
                let boundary = |k: usize| {
                    origin.saturating_add((i128::from(span) * k as i128 / columns as i128) as i64)
                };
                let active =
                    interval.is_some_and(|(a, b)| boundary(col).max(a) < boundary(col + 1).min(b));
                row.push_span(if active {
                    "━".fg(color).bold()
                } else {
                    "·".dim()
                });
            }
            rows.push(row);
            let timing = interval
                .map(|(a, b)| format!("{}–{}", elapsed(start, a), elapsed(start, b)))
                .unwrap_or_else(|| text(&t["state"]));
            legend.push(
                Line::from(format!(
                    "{marker}A{:<2} {}  {timing}",
                    i + 1,
                    text(&t["task_id"])
                ))
                .fg(color),
            );
        }
        rows.extend(axis(span, columns));
        rows.extend(legend);
        rows.push(Line::from("Task windows include checks and rework.").dim());
        rows
    }
}

// Choose readable clock intervals and reserve space for the exact endpoint.
fn axis(span: i64, columns: usize) -> Vec<Line<'static>> {
    let seconds = span / 1000;
    let clock = |s: i64| format!("{}:{:02}", s / 60, s % 60);
    let last = clock(seconds);
    if columns < last.len() + 6 || seconds == 0 {
        return vec![Line::from(format!("     {last}")).dim()];
    }
    let mut ticks = vec!['─'; columns];
    let mut labels = vec![' '; columns];
    let mut next = 0;
    let step = [
        1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400, 86400,
    ]
    .into_iter()
    .find(|&s| seconds / s <= (columns / 7) as i64)
    .unwrap_or(seconds);
    for sec in (0..seconds).step_by(step as usize) {
        let pos = (sec as i128 * 1000 * (columns - 1) as i128 / span as i128) as usize;
        let label = clock(sec);
        let left = pos.saturating_sub(label.len() / 2);
        if left < next || left + label.len() + 1 > columns - last.len() {
            continue;
        }
        ticks[pos] = '┬';
        for (cell, c) in labels[left..].iter_mut().zip(label.chars()) {
            *cell = c;
        }
        next = left + label.len() + 1;
    }
    ticks[columns - 1] = '┐';
    for (cell, c) in labels.iter_mut().rev().zip(last.chars().rev()) {
        *cell = c;
    }
    vec![
        Line::from(format!("    └{}", ticks.into_iter().collect::<String>())).dim(),
        Line::from(format!("     {}", labels.into_iter().collect::<String>())),
    ]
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
    fn swarm_clock_has_minute_ticks() {
        let axis = axis(180000, 30);
        let labels = axis[1].to_string();
        assert_eq!(
            labels.split_whitespace().collect::<Vec<_>>(),
            ["0:00", "1:00", "2:00", "3:00"]
        );
    }
    #[test]
    fn swarm_chart_aligns_live_and_finished_tasks() {
        let tasks = [
            json!({"task_id":"b","started_ms":5000,"state":"RUNNING"}),
            json!({"task_id":"a","started_ms":0,"finished_ms":7000}),
        ];
        let rows = Timeline::new(&tasks, 10000).lines(&tasks, &json!(0), 10000, 15, 0);
        assert_eq!(rows[1].to_string(), " A2 │━━━━━━━···");
        assert_eq!(rows[2].to_string(), "›A1 │·····━━━━━");
    }
}
