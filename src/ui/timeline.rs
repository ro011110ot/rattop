//! The recorded time in one line. Peaks of the CPU stand out, and a mark shows the moment
//! on the screen.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::{Symbols, View};
use crate::theme::Metric;

pub fn draw(view: &View, area: Rect, buf: &mut Buffer) {
    let recorder = &view.app.recorder;
    let minutes = recorder.span().as_secs_f64() / 60.0;
    let start = format!("-{minutes:.0} min ");
    let count = usize::from(area.width).saturating_sub(start.len() + 5);
    let position = view.app.rewound_to();
    let position = position.and_then(|at| recorder.part(at, count));
    let alarms = recorder.alarm_starts(count);
    let mut line = Line::styled(start, view.theme.dim);
    for (index, peak) in recorder.cpu_peaks(count).into_iter().enumerate() {
        line.push_span(match peak {
            _ if position == Some(index) => Span::styled("▲", view.theme.key),
            _ if alarms[index] => Span::styled("!", view.theme.warning),
            Some(usage) => {
                let style = view.theme.percent(Metric::Cpu, usage);
                Span::styled(bar(usage, view.symbols), style)
            }
            None => Span::styled("·", view.theme.dim),
        });
    }
    line.push_span(Span::styled(" live", view.theme.dim));
    line.render(area, buf);
}

fn bar(usage: f64, symbols: Symbols) -> &'static str {
    let bars: &[&str] = match symbols {
        Symbols::Braille => &["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"],
        // The font of the Linux console has only these.
        Symbols::Blocks => &["_", "▄", "█"],
    };
    let index = (usage / 100.0 * bars.len() as f64) as usize;
    bars[index.min(bars.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_for_all_values() {
        assert_eq!(bar(0.0, Symbols::Braille), "▁");
        assert_eq!(bar(100.0, Symbols::Braille), "█");
        assert_eq!(bar(50.0, Symbols::Blocks), "▄");
        assert_eq!(bar(f64::NAN, Symbols::Blocks), "_");
    }
}
