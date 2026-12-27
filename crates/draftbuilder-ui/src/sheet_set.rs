//! The panel of the sheet set that was opened last: its sheets under the names of their subsets, the fields
//! of the chosen ones, and buttons that add, order, number, open and publish sheets.
//!
//! The panel holds no data of the set. A change runs the command `draftbuilder.sheet_set.edit`, and what
//! that wrote is shown.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use arc_app::commands::FILE_OPEN;
use arc_app::shell::{Action, Panel, PanelContext};
use arc_ui::controls::{primary_button, section_header};
use arc_ui::egui::{Button, Grid, RichText, ScrollArea, TextEdit, Ui};
use arc_ui::{Intent, LineAction, Localize};
use draftbuilder_commands::publish::PUBLISH as PUBLISH_COMMAND;
use draftbuilder_commands::sheet_set::{
    CREATE, EDIT, LIST as LIST_COMMAND, OPEN as OPEN_COMMAND, Sheet, SheetSetResult, current,
    drawing_of,
};
use serde_json::{Map, Value, json};

/// A message of the panel.
struct Message {
    message_id: &'static str,
}

const NONE: Message = Message {
    message_id: "draftbuilder-sheets-none",
};
const NO_SHEETS: Message = Message {
    message_id: "draftbuilder-sheets-empty",
};
const NEW: Message = Message {
    message_id: "draftbuilder-sheets-new",
};
const OPEN: Message = Message {
    message_id: "draftbuilder-sheets-open",
};
const PUBLISH: Message = Message {
    message_id: "draftbuilder-sheets-publish",
};
const LIST: Message = Message {
    message_id: "draftbuilder-sheets-list",
};
const ADD: Message = Message {
    message_id: "draftbuilder-sheets-add",
};
const ADD_HINT: Message = Message {
    message_id: "draftbuilder-sheets-add-hint",
};
const MISSING: Message = Message {
    message_id: "draftbuilder-sheets-missing",
};
const NUMBER: Message = Message {
    message_id: "draftbuilder-sheets-number",
};
const TITLE: Message = Message {
    message_id: "draftbuilder-sheets-title",
};
const SUBSET: Message = Message {
    message_id: "draftbuilder-sheets-subset",
};
const SUBSET_HINT: Message = Message {
    message_id: "draftbuilder-sheets-subset-hint",
};
const NO_SUBSET: Message = Message {
    message_id: "draftbuilder-sheets-no-subset",
};
const DRAWING: Message = Message {
    message_id: "draftbuilder-sheets-drawing",
};
const UP: Message = Message {
    message_id: "draftbuilder-sheets-up",
};
const DOWN: Message = Message {
    message_id: "draftbuilder-sheets-down",
};
const REMOVE: Message = Message {
    message_id: "draftbuilder-sheets-remove",
};
const OPEN_DRAWING: Message = Message {
    message_id: "draftbuilder-sheets-open-drawing",
};
const COUNT_FROM: Message = Message {
    message_id: "draftbuilder-sheets-count-from",
};
const COUNT_HINT: Message = Message {
    message_id: "draftbuilder-sheets-count-hint",
};
const COUNT: Message = Message {
    message_id: "draftbuilder-sheets-count",
};

fn told(localize: &dyn Localize, message: &Message) -> String {
    localize
        .message(message.message_id, &[])
        .unwrap_or_default()
}

/// The fields of the chosen sheets while they are typed in.
#[derive(Default)]
struct Fields {
    number: String,
    title: String,
    subset: String,
}

/// The panel of the sheet set.
#[derive(Default)]
pub struct SheetSetPanel {
    /// What is shown.
    shown: Option<Arc<SheetSetResult>>,
    chosen: BTreeSet<u32>,
    fields: Fields,
    /// The number the first sheet gets when the sheets are numbered.
    first: String,
}

/// The prefix, the number and its digits of the number of a sheet that ends with digits.
fn parts(number: &str) -> Option<(&str, u32, usize)> {
    let prefix = number.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = number.strip_prefix(prefix)?;
    Some((prefix, digits.parse().ok()?, digits.len()))
}

/// The value all `sheets` have; empty when they differ.
fn common<'a>(mut values: impl Iterator<Item = &'a String>) -> String {
    let first = values.next().cloned().unwrap_or_default();
    if values.all(|value| *value == first) {
        first
    } else {
        String::new()
    }
}

/// Types `lines` on the command line, after an Escape for a command that waits.
fn type_lines(cx: &mut PanelContext<'_>, lines: &[&str]) {
    cx.actions.push(Action::Line(LineAction::Cancel));
    for line in lines {
        let line = LineAction::Submit((*line).to_owned());
        cx.actions.push(Action::Line(line));
    }
}

impl SheetSetPanel {
    /// Takes over a set that was read or written since the last frame.
    fn follow(&mut self) {
        let now = current();
        let same = match (&self.shown, &now) {
            (Some(shown), Some(now)) => Arc::ptr_eq(shown, now),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let path = |set: &Option<Arc<SheetSetResult>>| set.as_ref().map(|s| s.path.clone());
        if path(&self.shown) != path(&now) {
            self.chosen.clear();
            self.first.clear();
        }
        self.shown = now;
        self.fill();
    }

    /// The chosen sheets in their order.
    fn sheets(&self) -> Vec<&Sheet> {
        let sheets = self.shown.iter().flat_map(|shown| &shown.set.sheets);
        sheets
            .filter(|sheet| self.chosen.contains(&sheet.id))
            .collect()
    }

    fn fill(&mut self) {
        let sheets = self.shown.iter().flat_map(|shown| &shown.set.sheets);
        let there: BTreeSet<u32> = sheets.map(|sheet| sheet.id).collect();
        self.chosen.retain(|id| there.contains(id));
        let sheets = self.sheets();
        self.fields = Fields {
            number: common(sheets.iter().map(|s| &s.number)),
            title: common(sheets.iter().map(|s| &s.title)),
            subset: common(sheets.iter().map(|s| &s.subset)),
        };
    }

    fn edit(cx: &mut PanelContext<'_>, path: &str, operation: &Value) {
        let mut params = Map::new();
        params.insert("path".into(), json!(path));
        params.insert("operation".into(), operation.clone());
        let intent = Intent {
            command: EDIT.into(),
            params,
        };
        cx.actions.push(Action::Line(LineAction::Invoke(intent)));
    }

    /// The buttons over the sheets.
    fn commands(ui: &mut Ui, cx: &mut PanelContext<'_>, shown: Option<&SheetSetResult>) {
        let words = |message: &Message| told(cx.localize, message);
        let labels = [&PUBLISH, &LIST, &ADD, &ADD_HINT, &OPEN, &NEW].map(words);
        let [publish, list, add, add_hint, open, new] = labels;
        ui.horizontal_wrapped(|ui| {
            if let Some(shown) = shown {
                let some = !shown.set.sheets.is_empty();
                if ui.add_enabled(some, primary_button(publish)).clicked() {
                    // The empty line asks for the file to write.
                    type_lines(cx, &[PUBLISH_COMMAND, &shown.path, ""]);
                }
                if ui.add_enabled(some, Button::new(list)).clicked() {
                    type_lines(cx, &[LIST_COMMAND]);
                }
                let tab = cx.tab.and_then(|id| cx.app.tab(id).ok());
                let file = tab.and_then(|tab| tab.path()).filter(|path| {
                    path.extension()
                        .is_some_and(|e| ["dxf", "dwg"].iter().any(|d| e.eq_ignore_ascii_case(d)))
                });
                let response = ui.add_enabled(file.is_some(), Button::new(add));
                let response = response
                    .on_hover_text(&add_hint)
                    .on_disabled_hover_text(&add_hint);
                if let Some(file) = file.filter(|_| response.clicked()) {
                    let sheets = json!([{"drawing": file.to_string_lossy()}]);
                    let operation = json!({"action": "add", "sheets": sheets});
                    Self::edit(cx, &shown.path, &operation);
                }
            }
            if ui.button(open).clicked() {
                type_lines(cx, &[OPEN_COMMAND, ""]);
            }
            if ui.button(new).clicked() {
                type_lines(cx, &[CREATE]);
            }
        });
    }

    /// The sheets, each a row that a click chooses; Ctrl keeps the ones chosen before.
    fn rows(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>, shown: &SheetSetResult) {
        let missing = told(cx.localize, &MISSING);
        let mut subset = "";
        let mut clicked = None;
        for sheet in &shown.set.sheets {
            if sheet.subset != subset {
                subset = &sheet.subset;
                if subset.is_empty() {
                    section_header(ui, &told(cx.localize, &NO_SUBSET), None);
                } else {
                    section_header(ui, subset, None);
                }
            }
            let name = format!("{}  {}", sheet.number, sheet.title);
            let lost = shown.missing.contains(&sheet.id);
            let mut text = RichText::new(name.trim());
            if lost {
                text = text.color(ui.visuals().warn_fg_color);
            }
            let row = ui.selectable_label(self.chosen.contains(&sheet.id), text);
            if row.clicked() {
                clicked = Some(sheet.id);
            }
            if row.double_clicked() {
                open(cx, shown, sheet);
            }
            let layout = sheet.layout.as_deref().unwrap_or_default();
            let about = format!("{} {layout}", sheet.drawing);
            row.on_hover_text(if lost {
                format!("{about}\n{missing}")
            } else {
                about
            });
        }
        if let Some(id) = clicked {
            if !ui.input(|i| i.modifiers.command) {
                self.chosen.clear();
                self.chosen.insert(id);
            } else if !self.chosen.remove(&id) {
                self.chosen.insert(id);
            }
            self.fill();
        }
    }

    /// The fields and the buttons of the chosen sheets.
    fn details(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>, shown: &SheetSetResult) {
        let chosen: Vec<Sheet> = self.sheets().into_iter().cloned().collect();
        let Some(first) = chosen.first() else {
            return;
        };
        let ids: Vec<u32> = chosen.iter().map(|sheet| sheet.id).collect();
        let hint = told(cx.localize, &SUBSET_HINT);
        let subset = common(chosen.iter().map(|sheet| &sheet.subset));
        let mut change = None;
        Grid::new("draftbuilder-sheet")
            .num_columns(2)
            .show(ui, |ui| {
                let mut field =
                    |label: &Message, key: &str, was: String, text: &mut String, hint: &str| {
                        let label = ui.label(told(cx.localize, label));
                        let edit = TextEdit::singleline(text).hint_text(hint);
                        let response = ui.add(edit).labelled_by(label.id);
                        if response.lost_focus() && *text != was {
                            change = Some((key.to_owned(), text.clone()));
                        }
                        ui.end_row();
                    };
                if chosen.len() == 1 {
                    field(
                        &NUMBER,
                        "number",
                        first.number.clone(),
                        &mut self.fields.number,
                        "",
                    );
                    field(
                        &TITLE,
                        "title",
                        first.title.clone(),
                        &mut self.fields.title,
                        "",
                    );
                }
                field(&SUBSET, "subset", subset, &mut self.fields.subset, &hint);
            });
        if let Some((key, text)) = change {
            let operation = json!({"action": "change", "ids": ids, key: text});
            Self::edit(cx, &shown.path, &operation);
        }
        ui.label(format!(
            "{}: {} {}",
            told(cx.localize, &DRAWING),
            first.drawing,
            first.layout.as_deref().unwrap_or_default()
        ));
        self.order(ui, cx, shown, &ids);
        if ui.button(told(cx.localize, &OPEN_DRAWING)).clicked() {
            open(cx, shown, first);
        }
    }

    /// The buttons that move and remove the chosen sheets.
    fn order(&self, ui: &mut Ui, cx: &mut PanelContext<'_>, shown: &SheetSetResult, ids: &[u32]) {
        let sheets = &shown.set.sheets;
        let at = |id: &u32| sheets.iter().position(|sheet| sheet.id == *id);
        let (Some(top), Some(bottom)) = (ids.first().and_then(at), ids.last().and_then(at)) else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            let mut button = |on: bool, label: &Message| {
                let button = Button::new(told(cx.localize, label));
                ui.add_enabled(on, button).clicked()
            };
            let up = button(top > 0, &UP);
            let down = button(bottom + 1 < sheets.len(), &DOWN);
            let remove = button(true, &REMOVE);
            if up || down {
                let before = if up {
                    top.checked_sub(1)
                } else {
                    Some(bottom + 2)
                };
                let before = before.and_then(|at| sheets.get(at)).map(|sheet| sheet.id);
                let operation = json!({"action": "move", "ids": ids, "before": before});
                Self::edit(cx, &shown.path, &operation);
            }
            if remove {
                let operation = json!({"action": "remove", "ids": ids});
                Self::edit(cx, &shown.path, &operation);
            }
        });
    }

    /// The numbering of the chosen sheets, or of all when fewer than two are chosen.
    fn numbering(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>, shown: &SheetSetResult) {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(told(cx.localize, &COUNT_FROM));
            let edit = TextEdit::singleline(&mut self.first)
                .hint_text("A-101")
                .desired_width(80.0);
            ui.add(edit).labelled_by(label.id);
            let count = parts(self.first.trim());
            let button = Button::new(told(cx.localize, &COUNT));
            let hint = told(cx.localize, &COUNT_HINT);
            let response = ui.add_enabled(count.is_some(), button).on_hover_text(hint);
            if let Some((prefix, first, digits)) = count.filter(|_| response.clicked()) {
                let some = self.chosen.len() > 1;
                let ids: Vec<u32> = self.chosen.iter().copied().filter(|_| some).collect();
                let operation = json!({
                    "action": "number", "ids": ids, "prefix": prefix, "first": first,
                    "digits": digits.min(9)
                });
                Self::edit(cx, &shown.path, &operation);
            }
        });
    }
}

/// Opens the drawing of `sheet`.
fn open(cx: &mut PanelContext<'_>, shown: &SheetSetResult, sheet: &Sheet) {
    let path = drawing_of(Path::new(&shown.path), sheet);
    let mut params = Map::new();
    params.insert("path".into(), json!(path.to_string_lossy()));
    cx.actions.push(Action::Dispatch(Intent {
        command: FILE_OPEN.into(),
        params,
    }));
}

impl Panel for SheetSetPanel {
    fn show(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>) {
        self.follow();
        let shown = self.shown.clone();
        if cx.tab.is_none() {
            // The commands run on the command line of a drawing.
            ui.weak(told(cx.localize, &NONE));
            return;
        }
        if let Some(shown) = &shown {
            ui.strong(&shown.set.name).on_hover_text(&shown.path);
        }
        Self::commands(ui, cx, shown.as_deref());
        let Some(shown) = shown else {
            ui.weak(told(cx.localize, &NONE));
            return;
        };
        if shown.set.sheets.is_empty() {
            ui.weak(told(cx.localize, &NO_SHEETS));
            return;
        }
        // The fields stay in view beside a long list.
        let half = ui.available_height() / 2.0;
        ScrollArea::vertical()
            .id_salt("draftbuilder-sheets-list")
            .auto_shrink([false, true])
            .max_height(half)
            .show(ui, |ui| self.rows(ui, cx, &shown));
        ui.separator();
        ScrollArea::vertical()
            .id_salt("draftbuilder-sheets-fields")
            .auto_shrink(false)
            .show(ui, |ui| {
                self.details(ui, cx, &shown);
                self.numbering(ui, cx, &shown);
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_a_prefix_and_digits() {
        assert_eq!(parts("A-101"), Some(("A-", 101, 3)));
        assert_eq!(parts("K2.01"), Some(("K2.", 1, 2)));
        assert_eq!(parts("7"), Some(("", 7, 1)));
        assert!(
            ["", "A", "A1b", "99999999999"]
                .iter()
                .all(|n| parts(n).is_none())
        );
    }
}
