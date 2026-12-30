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
        let mut line = match self.guide.voice() {
            Persona::Byte => format!("{what} hit {high}. Quiet periods averaged {quiet}."),
            Persona::Vega => {
                format!("{what} spike confirmed at {high}. Quiet baseline averaged {quiet}.")
            }
            Persona::Riff => format!("{what} jumped to {high}! The quiet parts averaged {quiet}."),
            Persona::Skye => format!(
                "I spotted a jump in {what} to {high}. It averaged {quiet} during quieter stretches."
            ),
            Persona::Quill => {
                format!("I found a {what} peak at {high}. The nearby quiet average was {quiet}.")
            }
        };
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
        let pal = palette(ctx);
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("byte-peak")));
        let line = self.describe(mark);
        let text = painter.layout(line, sans(13.), pal.bright, 206.);
        // A paused Swarm timestamp can take almost the whole card.
        let stamp = painter.layout_no_wrap(caption(mark, paused), mono(11.), pal.secondary);
        let name = painter.layout_no_wrap(self.guide.title().into(), pal.display(17.), pal.bright);
        let stacked = 20. + name.size().x + 8. + stamp.size().x > 206.;
        let rows = ((text.size().y + 7.) / 22.).ceil() as usize + usize::from(stacked);
        let card = chart::readout_rect(ctx.content_rect(), mark.plot, rows);
        panel(
            &painter,
            card,
            blend(pal.edge, pal.secondary, 0.65),
            pal.panel,
        );
        let x = card.left() + 12.;
        let y = card.top() + 15.;
        Glyph::Talk.paint(&painter, pos2(x + 7., y), 15., pal.secondary);
        painter.galley(pos2(x + 20., y - name.size().y / 2.), name, pal.bright);
        let (sx, dy) = if stacked {
            (x, 22.)
        } else {
            (card.right() - 12. - stamp.size().x, 0.)
        };
        painter.galley(pos2(sx, y + dy - stamp.size().y / 2.), stamp, pal.secondary);
        hline(
            &painter,
            x,
            card.top() + 28. + dy,
            card.width() - 24.,
            pal.edge,
        );
        painter.galley(pos2(x, card.top() + 34. + dy), text, pal.bright);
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
