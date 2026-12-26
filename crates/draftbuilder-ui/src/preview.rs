//! The plot preview: the page that a plot makes, drawn by the renderer of the plot itself, with the choice
//! of the space, the paper and the scale, and a button that writes the same page to a file.
//!
//! The page is drawn on a thread of its own, one at a time, so a large drawing does not hold the window.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use arc_app::shell::{Action, Panel, PanelContext};
use arc_base::error::Value;
use arc_base::{Error, Result};
use arc_doc::Snapshot;
use arc_draft::raster::Raster;
use arc_ui::controls::{combo_mark, primary_button};
use arc_ui::egui::{
    self, Align2, Color32, ColorImage, ComboBox, Rect, TextureHandle, TextureOptions, Ui, vec2,
};
use arc_ui::{Intent, Localize};
use draftbuilder_commands::layout::{current_name, names};
use draftbuilder_commands::plot::{
    Orientation, PLOT, Paper, PreviewParams, PreviewResult, preview,
};
use serde_json::{Map, json};

/// The papers of the choice with their parameter.
const PAPERS: [(Paper, &str, &str); 5] = [
    (Paper::A4, "A4", "a4"),
    (Paper::A3, "A3", "a3"),
    (Paper::A2, "A2", "a2"),
    (Paper::A1, "A1", "a1"),
    (Paper::A0, "A0", "a0"),
];
/// The scales of the choice, each as the N of 1:N.
const SCALES: [f64; 13] = [
    1.0, 2.0, 5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0, 2000.0,
];
/// The most pixels of a side of the image.
const MAX_SIDE: u32 = 4096;
/// The sides of the image are a multiple of this, so that a drag of the panel's edge does not draw the page
/// at every step.
const SIDE_STEP: u32 = 256;

/// A message of the panel.
struct Message {
    message_id: &'static str,
}

const PAGE: Message = Message {
    message_id: "draftbuilder-preview-page",
};
const MODEL: Message = Message {
    message_id: "draftbuilder-preview-model",
};
const PAPER: Message = Message {
    message_id: "draftbuilder-preview-paper",
};
const ORIENTATION: Message = Message {
    message_id: "draftbuilder-preview-orientation",
};
const LANDSCAPE: Message = Message {
    message_id: "draftbuilder-preview-landscape",
};
const PORTRAIT: Message = Message {
    message_id: "draftbuilder-preview-portrait",
};
const SCALE: Message = Message {
    message_id: "draftbuilder-preview-scale",
};
const FIT: Message = Message {
    message_id: "draftbuilder-preview-fit",
};
const WRITE: Message = Message {
    message_id: "draftbuilder-preview-plot",
};
const WORKING: Message = Message {
    message_id: "draftbuilder-preview-working",
};
const CROPPED: Message = Message {
    message_id: "draftbuilder-preview-cropped",
};
const NO_TABLE: Message = Message {
    message_id: "draftbuilder-preview-no-table",
};

const FAILED: Message = Message {
    message_id: "draftbuilder-preview-failed",
};

/// What an image shows: the document and its revision, the page and the size.
#[derive(Clone, PartialEq)]
struct Key {
    document: String,
    revision: u64,
    page: PreviewParams,
    side: u32,
}

type Drawn = Result<(Raster, PreviewResult)>;
/// The page on the screen, or why there is none; no error when the drawing of it ended without one.
type Shown = std::result::Result<(TextureHandle, PreviewResult), Option<Error>>;

/// The panel of the plot preview.
#[derive(Default)]
pub struct PlotPreview {
    /// The layout or the model space (`None`) that was chosen, and the current space it was chosen in; the
    /// panel follows the current space until it is chosen and after the space changes.
    chosen: Option<(Option<String>, Option<String>)>,
    paper: Paper,
    orientation: Orientation,
    scale: Option<f64>,
    running: Option<(Key, Receiver<Drawn>)>,
    shown: Option<(Key, Shown)>,
}

/// The text of `message`.
fn told(localize: &dyn Localize, message: &Message) -> String {
    localize
        .message(message.message_id, &[])
        .unwrap_or_default()
}

/// The text of an error.
fn error_text(localize: &dyn Localize, error: &Error) -> String {
    let args: Vec<(&str, Value)> = error
        .arguments()
        .iter()
        .map(|(name, value)| (*name, value.clone()))
        .collect();
    localize
        .message(error.message_id(), &args)
        .unwrap_or_else(|| error.code().to_owned())
}

/// A choice of one of `choices`: its new index when another one was taken.
fn choice(ui: &mut Ui, name: &str, current: usize, choices: &[String]) -> Option<usize> {
    let mut taken = None;
    let label = ui.label(name);
    ComboBox::from_id_salt(("draftbuilder-preview", name))
        .selected_text(choices.get(current).map_or("", String::as_str))
        .icon(combo_mark)
        .show_ui(ui, |ui| {
            for (index, text) in choices.iter().enumerate() {
                if ui.selectable_label(index == current, text).clicked() && index != current {
                    taken = Some(index);
                }
            }
        })
        .response
        .labelled_by(label.id);
    taken
}

/// The parameters of a plot of `page`; the window asks for the file.
fn plot(page: &PreviewParams) -> Intent {
    let mut params = Map::new();
    if let Some(name) = &page.layout {
        params.insert("layout".into(), json!(name));
    }
    let paper = PAPERS.iter().find(|(p, ..)| Some(*p) == page.paper);
    if let Some((_, _, paper)) = paper {
        params.insert("paper".into(), json!(paper));
    }
    if let Some(orientation) = page.orientation {
        let word = match orientation {
            Orientation::Landscape => "landscape",
            Orientation::Portrait => "portrait",
        };
        params.insert("orientation".into(), json!(word));
    }
    if let Some(scale) = page.scale {
        params.insert("scale".into(), json!(scale));
    }
    Intent {
        command: PLOT.into(),
        params,
    }
}

impl PlotPreview {
    /// The settings above the page, and the page they ask for.
    fn settings(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        cx: &mut PanelContext<'_>,
    ) -> PreviewParams {
        let localize = cx.localize;
        let current = current_name(snapshot);
        let layouts = names(snapshot);
        // A choice holds while its layout is there and the current space is the one it was made in.
        self.chosen = self.chosen.take().filter(|(layout, from)| {
            *from == current && layout.as_ref().is_none_or(|name| layouts.contains(name))
        });
        let mut layout = match &self.chosen {
            Some((layout, _)) => layout.clone(),
            None => current.clone(),
        };
        ui.horizontal_wrapped(|ui| {
            let mut pages = vec![told(localize, &MODEL)];
            pages.extend(layouts.iter().cloned());
            let at = layout
                .as_ref()
                .and_then(|name| layouts.iter().position(|n| n == name))
                .map_or(0, |i| i + 1);
            if let Some(index) = choice(ui, &told(localize, &PAGE), at, &pages) {
                layout = index.checked_sub(1).and_then(|i| layouts.get(i).cloned());
                self.chosen = Some((layout.clone(), current));
            }
            if layout.is_none() {
                self.model_settings(ui, localize);
            }
        });
        let model = layout.is_none();
        PreviewParams {
            layout,
            paper: model.then_some(self.paper),
            orientation: model.then_some(self.orientation),
            scale: self.scale.filter(|_| model),
        }
    }

    fn model_settings(&mut self, ui: &mut Ui, localize: &dyn Localize) {
        let papers = PAPERS.map(|(_, name, _)| name.to_owned());
        let at = PAPERS.iter().position(|(p, ..)| *p == self.paper);
        if let Some((paper, ..)) = choice(ui, &told(localize, &PAPER), at.unwrap_or(0), &papers)
            .and_then(|i| PAPERS.get(i))
        {
            self.paper = *paper;
        }
        let sides = [LANDSCAPE, PORTRAIT].map(|m| told(localize, &m));
        let at = usize::from(self.orientation == Orientation::Portrait);
        if let Some(index) = choice(ui, &told(localize, &ORIENTATION), at, &sides) {
            self.orientation = if index == 0 {
                Orientation::Landscape
            } else {
                Orientation::Portrait
            };
        }
        let mut scales = vec![told(localize, &FIT)];
        scales.extend(SCALES.iter().map(|n| format!("1:{n}")));
        let at = self
            .scale
            .and_then(|n| SCALES.iter().position(|s| *s == n))
            .map_or(0, |i| i + 1);
        if let Some(index) = choice(ui, &told(localize, &SCALE), at, &scales) {
            self.scale = index.checked_sub(1).and_then(|i| SCALES.get(i).copied());
        }
    }

    /// Takes a finished image, and starts the one of `key` when nothing shows it or draws it.
    fn follow(&mut self, ctx: &egui::Context, key: Key, snapshot: &Snapshot) {
        if let Some((drawn, receiver)) = &self.running {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result.map_err(Some)),
                Err(TryRecvError::Empty) => None,
                // The thread ended without an answer.
                Err(TryRecvError::Disconnected) => Some(Err(None)),
            };
            if let Some(result) = result {
                let shown = result.map(|(raster, page)| {
                    let size = [raster.width as usize, raster.height as usize];
                    let image = ColorImage::from_rgba_unmultiplied(size, &raster.rgba);
                    let name = "draftbuilder-preview";
                    (ctx.load_texture(name, image, TextureOptions::LINEAR), page)
                });
                self.shown = Some((drawn.clone(), shown));
                self.running = None;
            }
        }
        if self.running.is_some() || self.shown.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let (sender, receiver) = channel();
        let (snapshot, page, side) = (snapshot.clone(), key.page.clone(), key.side);
        let repaint = ctx.clone();
        let started = std::thread::Builder::new()
            .name("plot-preview".to_owned())
            .spawn(move || {
                // The panel may be gone by now.
                let _ = sender.send(preview(&snapshot, &page, side));
                repaint.request_repaint();
            });
        // Without a thread the next frame tries again.
        if started.is_ok() {
            self.running = Some((key, receiver));
        }
    }
}

impl Panel for PlotPreview {
    fn show(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>) {
        let Some((id, Ok(tab))) = cx.tab.map(|id| (id, cx.app.tab(id))) else {
            return;
        };
        let snapshot = tab.document().snapshot();
        let page = self.settings(ui, &snapshot, cx);
        ui.horizontal(|ui| {
            if ui.add(primary_button(told(cx.localize, &WRITE))).clicked() {
                cx.actions.push(Action::Dispatch(plot(&page)));
            }
            let note = match &self.shown {
                _ if self.running.is_some() => Some(&WORKING),
                Some((_, Ok((_, p)))) if p.cropped => Some(&CROPPED),
                Some((_, Ok((_, p)))) if p.style_table_missing => Some(&NO_TABLE),
                _ => None,
            };
            if let Some(note) = note {
                ui.weak(told(cx.localize, note));
            }
        });
        let area = ui.available_rect_before_wrap();
        let wanted = area.width().max(area.height()) * ui.pixels_per_point();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a size on the screen"
        )]
        let side = (wanted.clamp(1.0, 1e6) as u32)
            .next_multiple_of(SIDE_STEP)
            .min(MAX_SIDE);
        let key = Key {
            document: format!("{id:?}"),
            revision: snapshot.revision(),
            page,
            side,
        };
        let same = |shown: &Key| shown.document == key.document;
        if self.shown.as_ref().is_some_and(|(shown, _)| !same(shown)) {
            self.shown = None;
        }
        self.follow(ui.ctx(), key, &snapshot);
        match &self.shown {
            Some((_, Ok((texture, _)))) => {
                let size = texture.size_vec2();
                let fit = (area.width() / size.x).min(area.height() / size.y).max(0.0);
                let page = Rect::from_center_size(area.center(), size * fit);
                let uv = Rect::from_min_size(egui::Pos2::ZERO, vec2(1.0, 1.0));
                ui.painter().image(texture.id(), page, uv, Color32::WHITE);
            }
            Some((_, Err(error))) => {
                let text = match error {
                    Some(error) => error_text(cx.localize, error),
                    None => told(cx.localize, &FAILED),
                };
                let font = egui::TextStyle::Body.resolve(ui.style());
                let color = ui.visuals().weak_text_color();
                let at = area.center();
                ui.painter()
                    .text(at, Align2::CENTER_CENTER, text, font, color);
            }
            None => {}
        }
        ui.allocate_rect(area, egui::Sense::hover());
    }
}
