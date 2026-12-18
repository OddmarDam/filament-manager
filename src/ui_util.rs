//! Buttons that say why they are disabled.

use eframe::egui::{Response, Ui, Widget};

/// Shown on everything that would change the printer while it prints.
pub const PRINTING: &str = "The printer is printing; this can be done after the print.";
/// Shown while another change is being written.
pub const BUSY: &str = "Another change is still being written; wait a moment.";

/// The first reason in `blocked` whose condition is true, if any.
pub fn reason<'a>(blocked: &[(bool, &'a str)]) -> Option<&'a str> {
    blocked.iter().find(|(b, _)| *b).map(|(_, r)| *r)
}

/// Adds `w`, disabled when any condition in `blocked` is true; its tooltip then gives the reason.
pub fn gated(ui: &mut Ui, blocked: &[(bool, &str)], w: impl Widget) -> Response {
    let why = reason(blocked);
    let r = ui.add_enabled(why.is_none(), w);
    match why {
        Some(t) => r.on_disabled_hover_text(t),
        None => r,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn first_true_reason_wins() {
        assert_eq!(super::reason(&[(false, "a"), (true, "b"), (true, "c")]), Some("b"));
        assert_eq!(super::reason(&[(false, "a")]), None);
    }
}

/// A number field that also takes a decimal comma ("0,5"), for countries that type it that way.
pub fn dv<'a, N: eframe::egui::emath::Numeric>(value: &'a mut N) -> eframe::egui::DragValue<'a> {
    eframe::egui::DragValue::new(value).custom_parser(|s| s.trim().replace(',', ".").parse::<f64>().ok())
}
