//! A small label never replaces the actual executable name.
use super::style::*;
use crate::process::{
    activity::{self, Activity},
    tree::Work,
};
use eframe::egui::*;

fn tint(kind: Activity) -> Color32 {
    match kind {
        Activity::DataLoad | Activity::Ssh => CYAN,
        Activity::Training => GOLD,
        Activity::Build => BLUE,
        Activity::Test => MINT,
        Activity::VersionControl => PINK,
        Activity::Transfer => CORAL,
        Activity::Agent => VIOLET,
        Activity::Shell => MUTED,
    }
}

pub(super) fn tag(p: &Painter, right: f32, y: f32, work: Work) -> f32 {
    let (label, color) = match work {
        Work::One(a) => (a.label(), tint(a)),
        Work::Mixed => ("Mixed", GOLD),
        Work::Unknown => return right,
    };
    let width = (label.len() as f32 * 7. + 12.).max(38.);
    let badge = rect(right - width, y - 9., width, 18.);
    field(
        p,
        badge,
        blend(PANEL, color, 0.34),
        blend(PANEL, color, 0.09),
    );
    center(p, badge.center().x, y, label, mono(11.5), color);
    badge.left() - 7.
}

pub(super) fn name(p: &Painter, area: Rect, name: &str, color: Color32) {
    let mut label = area;
    if let Some(a) = activity::classify(name, None)
        && area.width() > name.chars().count() as f32 * 8. + a.label().len() as f32 * 7. + 26.
    {
        label.set_right(tag(p, area.right(), area.center().y, Work::One(a)));
    }
    fit(p, label, name, sans(14.), color, false);
}
