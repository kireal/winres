//! Point inspection is transient and never changes Byte's conversation.
//! Use a local process only on the exact matching local observation.
use super::*;
use crate::history::Metric;
use crate::ui::chart::{
    self,
    marker::{Highlight, Scope},
};

fn title(metric: Metric) -> &'static str {
    match metric {
        Metric::Cpu => "CPU",
        Metric::Gpu(_) => "GPU",
        Metric::Memory => "Memory",
        Metric::Download => "Download",
        Metric::Upload => "Upload",
        Metric::Read => "Disk reads",
        Metric::Write => "Disk writes",
        _ => "Load",
    }
}

impl Byte {
    pub(in crate::ui) fn describe(&self, mark: Highlight) -> String {
        let spike = mark.spike;
        let what = title(spike.metric);
        let high = fmt::metric(spike.metric, Some(spike.value));
        let quiet = fmt::metric(spike.metric, Some(spike.quiet));
        let mut line = format!("{what} hit {high}. Quiet periods averaged {quiet}.");
        if mark.scope == Scope::Local
            && let Some(actor) = self.journal.spike_actor(&spike)
        {
            let who = voice::clean_name(&actor.name);
            let reading = fmt::metric(spike.metric, Some(actor.value as f32));
            if matches!(spike.metric, Metric::Download | Metric::Upload) {
                line.push_str(&format!(
                    " {who} led both directions combined at {reading}."
                ));
            } else {
                line.push_str(&format!(" {who} led at {reading}."));
            }
        } else if matches!(
            spike.metric,
            Metric::Download | Metric::Upload | Metric::Read | Metric::Write
        ) {
            let amount = fmt::sized((spike.value as f64 * spike.interval as f64).round() as u64);
            let direction = match spike.metric {
                Metric::Download => "received",
                Metric::Upload => "sent",
                Metric::Read => "read",
                _ => "written",
            };
            line.push_str(&format!(
                " About {amount} {direction} in {:.1} s.",
                spike.interval
            ));
        } else if let Some((metric, level)) = spike.concurrent {
            line.push_str(&format!(
                " {} was {} then.",
                title(metric),
                fmt::metric(metric, Some(level))
            ));
        }
        line
    }
    pub(in crate::ui) fn spike_card(&self, ctx: &Context, mark: Highlight, paused: bool) {
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("byte-peak")));
        let line = self.describe(mark);
        let text = painter.layout(line, sans(13.), BRIGHT, 206.);
        let rows = ((text.size().y + 7.) / 22.).ceil() as usize;
        let card = chart::readout_rect(ctx.content_rect(), mark.plot, rows);
        panel(&painter, card, blend(EDGE, VIOLET, 0.65), PANEL);
        let x = card.left() + 12.;
        let y = card.top() + 15.;
        Glyph::Talk.paint(&painter, pos2(x + 7., y), 15., VIOLET);
        left(&painter, x + 20., y, "BYTE", pixel(17.), BRIGHT);
        right(
            &painter,
            card.right() - 12.,
            y,
            caption(mark, paused),
            mono(11.),
            VIOLET,
        );
        hline(&painter, x, card.top() + 28., card.width() - 24., EDGE);
        painter.galley(pos2(x, card.top() + 34.), text, BRIGHT);
    }
}

pub(super) fn caption(mark: Highlight, paused: bool) -> String {
    let age = if paused {
        if mark.age < 0.1 {
            "At pause".into()
        } else {
            format!(
                "{} before pause",
                fmt::span(mark.age.round().max(1.) as u64)
            )
        }
    } else {
        chart::hover_age(mark.age)
    };
    match mark.scope {
        Scope::Local => age,
        Scope::Remote => format!("Host · {age}"),
        Scope::Swarm => format!("Swarm · {age}"),
    }
}
