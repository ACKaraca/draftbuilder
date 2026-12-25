//! The layout tabs: a strip below the drawing with the model space and every layout. A click makes the
//! space current through `draftbuilder.layout.edit`, as `LAYOUT` does.

use arc_app::shell::{Action, Panel, PanelContext, ViewportPanel};
use arc_ui::egui::{self, Rect, ScrollArea, Ui, UiBuilder};
use arc_ui::{Intent, flat_tab};
use draftbuilder_commands::layout::{MODEL_NAME, current_name, names};
use serde_json::{Map, json};

/// The viewport with the layout tabs of its drawing. A drawing without a layout has no strip.
#[derive(Debug, Default)]
pub struct SheetViewport {
    viewport: ViewportPanel,
}

impl SheetViewport {
    /// The viewport panel of the shell under the tabs.
    #[must_use]
    pub fn new() -> Self {
        Self {
            viewport: ViewportPanel::new(),
        }
    }
}

/// The names in the strip and the index of the current one; empty without a layout.
fn strip(cx: &PanelContext<'_>) -> (Vec<String>, usize) {
    let Some(Ok(tab)) = cx.tab.map(|id| cx.app.tab(id)) else {
        return (Vec::new(), 0);
    };
    let snapshot = tab.document().snapshot();
    let mut shown = names(&snapshot);
    if shown.is_empty() {
        return (shown, 0);
    }
    shown.insert(0, MODEL_NAME.to_owned());
    let active = current_name(&snapshot).and_then(|name| shown.iter().position(|n| *n == name));
    (shown, active.unwrap_or(0))
}

impl Panel for SheetViewport {
    fn flush(&self) -> bool {
        true
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>) {
        let (names, active) = strip(cx);
        if names.is_empty() {
            return self.viewport.show(ui, cx);
        }
        let area = ui.available_rect_before_wrap();
        let height = arc_ui::theme::tokens(ui.ctx()).metrics.tab_height;
        let (drawing, tabs) = area.split_top_bottom_at_y(area.bottom() - height);
        ui.scope_builder(UiBuilder::new().max_rect(drawing), |ui| {
            self.viewport.show(ui, cx);
        });
        ui.scope_builder(UiBuilder::new().max_rect(tabs), |ui| {
            show_tabs(ui, tabs, &names, active, cx.actions);
        });
    }
}

fn show_tabs(ui: &mut Ui, area: Rect, names: &[String], active: usize, actions: &mut Vec<Action>) {
    ui.shrink_clip_rect(area);
    ScrollArea::horizontal()
        .id_salt("draftbuilder-layout-tabs")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (index, name) in names.iter().enumerate() {
                    let (tab, _) = flat_tab(ui, name, name, index == active, "", false);
                    if tab.clicked() && index != active {
                        let mut params = Map::new();
                        params.insert("operation".into(), json!({"action": "set", "name": name}));
                        actions.push(Action::Start(Intent {
                            command: "draftbuilder.layout.edit".into(),
                            params,
                        }));
                    }
                }
            });
        });
}
