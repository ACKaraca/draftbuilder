//! The interaction adapter of the DraftBuilder window: translation only. The headless controller of
//! `draftbuilder-commands` owns the command line, the prompts, the pointer resolution, the selection
//! and the dynamic input of a tab. This module turns the shell's pointer events, line actions and
//! dynamic input edits into controller events, and the controller's outputs into what the shell
//! shows. Two conversions happen here and nowhere else: the controller works in meters, the drawing
//! and the viewport in drawing units; and the host's session permissions are handed to the controller
//! before each event.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use arc_app::commands::{
    APP_QUIT, EDIT_REDO, EDIT_UNDO, FILE_CLOSE, FILE_NEW, FILE_OPEN, FILE_SAVE, FILE_SAVE_AS,
    SELECT_CLEAR,
};
use arc_app::locale::Localizer;
use arc_app::settings::SettingValue;
use arc_app::shell::{
    DynamicOutput, Interaction, InteractionContext, InteractionOutput, KeyInput, KeyReply,
    ViewRequest,
};
use arc_base::error::Value;
use arc_base::math::{Point3, Vector3};
use arc_base::{Error, ErrorCode, ObjectId, Result};
use arc_command::{Invocation, Permission};
use arc_doc::{Document, Snapshot};
use arc_draft::snap::SnapKind;
use arc_geom::view::ViewFrame;
use arc_ui::egui::{Key, PointerButton};
use arc_ui::{
    BandKind, DynamicEvent, DynamicField, Intent, LineAction, LineStatus, OptionControl,
    OverlayColor, PointerEvent, PointerKind, ProductOverlay, PromptControls,
    SnapKind as MarkerKind,
};
use draftbuilder_commands::clipboard;
use draftbuilder_commands::compare::Class;
use draftbuilder_commands::interaction::{
    BandMode, BandOut, Controller, CrossingPicker, DynamicMode, DynamicOut, ErrorOut, Event,
    Expect, HistoryLine, LOAD, LOAD_WORD, LineRole, Outputs, ViewOut, meters_per_unit,
};
use draftbuilder_commands::settings::{self, store::Values};
use draftbuilder_commands::sheet_set;
use serde_json::Value as Json;

/// The pick aperture of a click or a hover, in pixels: the half side of the pick box.
const PICK_APERTURE_PIXELS: f64 = 5.0;

/// How long a routine works in one frame.
const ROUTINE_TIME: std::time::Duration = std::time::Duration::from_millis(12);

/// Half the side of a grip, in pixels.
const GRIP_HALF_PIXELS: f64 = 4.0;

/// A message the adapter formats: its identifier in the application's catalogs.
struct Message {
    message_id: &'static str,
}

const DISTANCE: Message = Message {
    message_id: "draftbuilder-dynamic-distance",
};
const ANGLE: Message = Message {
    message_id: "draftbuilder-dynamic-angle",
};
const TITLE: Message = Message {
    message_id: "draftbuilder-title",
};
const X: Message = Message {
    message_id: "draftbuilder-dynamic-x",
};
const Y: Message = Message {
    message_id: "draftbuilder-dynamic-y",
};
const X_SIZE: Message = Message {
    message_id: "draftbuilder-dynamic-x-size",
};
const Y_SIZE: Message = Message {
    message_id: "draftbuilder-dynamic-y-size",
};
const HISTORY_RAN: Message = Message {
    message_id: "draftbuilder-history-ran",
};
const HISTORY_CANCELLED: Message = Message {
    message_id: "draftbuilder-history-cancelled",
};
const HISTORY_UNDO: Message = Message {
    message_id: "draftbuilder-history-undo",
};
const HISTORY_REDO: Message = Message {
    message_id: "draftbuilder-history-redo",
};
const HISTORY_FAILED: Message = Message {
    message_id: "draftbuilder-history-failed",
};
const HISTORY_RESTORED: Message = Message {
    message_id: "draftbuilder-history-restored",
};
const HISTORY_SCRIPT: Message = Message {
    message_id: "draftbuilder-history-script",
};
const HISTORY_SCRIPT_STOPPED: Message = Message {
    message_id: "draftbuilder-history-script-stopped",
};

/// The interaction of one tab. Without a controller it consumes no pointer events and reports the
/// construction error on the command line.
pub struct DrawingInteraction {
    controller: Option<Controller>,
    /// Why there is no controller.
    unavailable: Option<ErrorOut>,
    /// What the controller showed after its last event.
    shown: Outputs,
    /// The text typed in each dynamic field; used while the field is locked.
    typed: [String; 2],
    /// The controller errors of the last click or dynamic event, reported by the next line action
    /// that has no error of its own. A pointer event has no other channel for them.
    pending: Vec<ErrorOut>,
    /// The document revision the controller last saw; a change in between came from outside.
    seen: Option<u64>,
    /// Meters per drawing unit of the document at the last event.
    scale: f64,
    /// Formats the history lines; without it the message identifiers are shown.
    messages: Option<Arc<Localizer>>,
    /// The view change a zoom asked for, until the shell takes it.
    view: Option<ViewRequest>,
    /// The displacement a pan asked for, in drawing units, until the camera is at hand.
    pan: Option<[f64; 2]>,
    /// The digits of the drawing's length precision, for the status bar coordinates.
    precision: usize,
    /// The height of the view, in drawing units, and the share of it one pixel takes, known since the
    /// first pointer event: grips keep their size on the screen while the view zooms.
    view_height: f64,
    pixel_share: Option<f64>,
    /// The tab's selection at the last frame: another one was made outside the drawing.
    tab_selection: Vec<ObjectId>,
    /// The space the last frame showed, and the camera each space was last seen with.
    space: Option<ObjectId>,
    cameras: BTreeMap<ObjectId, ViewFrame>,
    /// Whether the routines of the setting were named to the controller.
    started: bool,
}

/// The files of the setting [`crate::START_ROUTINES`]: paths, with or without quotes, between semicolons.
fn start_files(setting: &str) -> Vec<String> {
    let files = setting.split(';').map(|file| file.trim().trim_matches('"'));
    files.filter(|f| !f.is_empty()).map(str::to_owned).collect()
}

impl DrawingInteraction {
    /// The interaction of a new tab.
    #[must_use]
    pub fn new(messages: Option<Arc<Localizer>>) -> Self {
        match Controller::new() {
            Ok(mut controller) => {
                controller.set_routines(Arc::new(crate::routine::start));
                Self::with(Some(controller), None, messages)
            }
            Err(error) => Self::failed(&error, messages),
        }
    }

    /// An interaction without a controller, which reports `error` on every line action.
    #[must_use]
    pub fn failed(error: &Error, messages: Option<Arc<Localizer>>) -> Self {
        Self::with(None, Some(error_out(error)), messages)
    }

    fn with(
        controller: Option<Controller>,
        unavailable: Option<ErrorOut>,
        messages: Option<Arc<Localizer>>,
    ) -> Self {
        Self {
            controller,
            unavailable,
            shown: Outputs::default(),
            typed: [String::new(), String::new()],
            pending: Vec::new(),
            seen: None,
            scale: 1.0,
            messages,
            view: None,
            pan: None,
            precision: 3,
            view_height: 1.0,
            pixel_share: None,
            tab_selection: Vec::new(),
            space: None,
            cameras: BTreeMap::new(),
            started: false,
        }
    }

    /// A pointer event on `document` for a host session with `permissions`. A primary click is
    /// consumed; the other events are left to the viewport.
    pub fn pointer_on(
        &mut self,
        document: &Document,
        permissions: &BTreeSet<Permission>,
        event: &PointerEvent,
    ) -> bool {
        self.sync(document, permissions);
        let (Some(model), Some(pixels_per_unit)) = (
            event.model,
            event.pixels_per_unit.filter(|v| v.is_finite() && *v > 0.0),
        ) else {
            return false;
        };
        self.pixel_share = Some(1.0 / (pixels_per_unit * self.view_height));
        let at = self.to_meters([model.x, model.y]);
        let aperture = self.length_to_meters(PICK_APERTURE_PIXELS / pixels_per_unit);
        match event.kind {
            PointerKind::Move => {
                // A hover error is not kept: the next command must not report it.
                let _ = self.run(document, Event::Move { at, aperture });
                false
            }
            // The secondary button is Enter: it finishes a selection, accepts a default, and with
            // no command repeats the last one.
            PointerKind::Press if event.button == Some(PointerButton::Secondary) => {
                if self.controller.is_none() {
                    return false;
                }
                self.pending = self.run(document, Event::Submit(String::new()));
                true
            }
            PointerKind::Click if event.button == Some(PointerButton::Primary) => {
                if self.controller.is_none() {
                    return false;
                }
                self.pending = self.run(document, Event::Click { at, aperture });
                true
            }
            _ => false,
        }
    }

    /// An edit of the dynamic input on `document` for a host session with `permissions`.
    pub fn dynamic_on(
        &mut self,
        document: &Document,
        permissions: &BTreeSet<Permission>,
        event: &DynamicEvent,
    ) {
        self.sync(document, permissions);
        let event = match event {
            DynamicEvent::Edited { index, text } => {
                if let Some(typed) = self.typed.get_mut(*index) {
                    typed.clone_from(text);
                }
                Event::Field {
                    index: *index,
                    text: text.clone(),
                }
            }
            DynamicEvent::Tab { .. } => Event::Tab,
            DynamicEvent::Cancel { .. } => Event::Escape,
            DynamicEvent::Enter { .. } => Event::Submit(String::new()),
        };
        self.pending = self.run(document, event);
    }

    /// A command-line action on `document` for a host session with `permissions`.
    ///
    /// Returns the error of this action when it has one, else the error of the last click or dynamic
    /// event that no line action has reported yet, else the document command the controller does not
    /// own (undo and redo are the controller's). The caller runs that command and then calls
    /// [`Self::refresh_on`] and [`Self::stale_error`].
    ///
    /// # Errors
    ///
    /// The construction error when there is no controller, the action's own error, or a pending error.
    pub fn line_on(
        &mut self,
        document: &Document,
        permissions: &BTreeSet<Permission>,
        action: LineAction,
    ) -> Result<Option<Invocation>> {
        self.sync(document, permissions);
        if let Some(unavailable) = &self.unavailable {
            return Err(error_of(unavailable));
        }
        let mut errors = Vec::new();
        let request = match action {
            LineAction::ClearInput => None,
            LineAction::Submit(text) => {
                errors = self.run(document, Event::Submit(text));
                None
            }
            LineAction::Repeat => {
                errors = self.run(document, Event::Submit(String::new()));
                None
            }
            LineAction::Back => {
                errors = self.run(document, Event::Undo);
                None
            }
            LineAction::Cancel => {
                errors = self.run(document, Event::Escape);
                None
            }
            LineAction::Invoke(intent) => self.intent(document, intent, &mut errors),
            LineAction::CancelThen(intent) => {
                errors = self.run(document, Event::Escape);
                self.intent(document, intent, &mut errors)
            }
        };
        if let Some(own) = errors.first() {
            self.pending.clear();
            return Err(error_of(own));
        }
        match request {
            Some(invocation) => Ok(Some(invocation)),
            None => self.stale_error().map(|()| None),
        }
    }

    /// Shows the controller's state for `document` after the caller ran a document command.
    pub fn refresh_on(&mut self, document: &Document) {
        self.note(document);
        if let Some(controller) = self.controller.as_mut() {
            let out = controller.refresh(document);
            self.keep(out);
        }
    }

    /// Shows `out` and keeps the view change it asks for until the shell takes it.
    fn keep(&mut self, mut out: Outputs) {
        if let Some(view) = out.view.take() {
            self.view = Some(match view {
                ViewOut::Extents => ViewRequest::Extents,
                ViewOut::Previous => ViewRequest::Previous,
                ViewOut::Window { a, b } => ViewRequest::Window { a, b },
                ViewOut::Scale(f) => ViewRequest::Scale(f),
            });
        }
        if let Some(pan) = out.pan.take() {
            self.pan = Some(pan);
        }
        self.shown = out;
    }

    /// The pending error of the last click or dynamic event, taken: reported once.
    ///
    /// # Errors
    ///
    /// That error, when one is pending.
    pub fn stale_error(&mut self) -> Result<()> {
        let errors = std::mem::take(&mut self.pending);
        errors.first().map_or(Ok(()), |e| Err(error_of(e)))
    }

    /// The tab's document is closing: ends the undo groups this controller left open. It changes no
    /// document content; ending a group only moves its steps onto the undo stack.
    pub fn closing_on(&mut self, document: &Document) {
        if let Some(controller) = self.controller.as_mut() {
            controller.close_groups(document);
        }
    }

    /// The prompt of the active command, with its default as text.
    fn prompt_now(&self) -> Option<arc_command::prompt::Prompt> {
        let mut prompt = self.controller.as_ref()?.active_prompt()?.clone();
        if let Some(default) = self.default_text(&prompt) {
            prompt.message.args.insert("default".to_owned(), default);
        }
        Some(prompt)
    }

    /// What the shell shows now.
    #[must_use]
    pub fn output_now(&self) -> InteractionOutput {
        InteractionOutput {
            overlays: self.overlays(&self.shown),
            ..self.state_now()
        }
    }

    /// [`Self::output_now`] without the overlays, which are costly on a large selection.
    fn state_now(&self) -> InteractionOutput {
        let prompt = self.prompt_now();
        let busy = self.controller.as_ref().is_some_and(Controller::busy);
        let shown = &self.shown;
        InteractionOutput {
            command: self
                .controller
                .as_ref()
                .and_then(Controller::active_command)
                .map(str::to_owned),
            status: LineStatus {
                active: prompt.is_some(),
                answers: self.controller.as_ref().map_or(0, Controller::answers),
                has_selection: !shown.selection.is_empty() || busy,
                has_last: self.controller.as_ref().is_some_and(Controller::repeatable),
            },
            prompt,
            options: PromptControls {
                options: shown
                    .prompt
                    .as_ref()
                    .map(|p| {
                        p.options
                            .iter()
                            .map(|o| OptionControl {
                                id: o.id.clone(),
                                label: o.label.clone(),
                                shortcut: o.shortcut,
                                tooltip: None,
                                selected: false,
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                parameters: Vec::new(),
            },
            // The shell echoes what was typed, as a command or as the answer to a prompt.
            history: shown
                .history
                .iter()
                .filter(|l| l.role != LineRole::Input)
                .map(|l| self.history_text(l))
                .collect(),
            history_first: shown.history_first,
            reports_results: true,
            cursor: shown.cursor.map(|c| self.to_drawing(c.point)),
            precision: Some(self.precision),
            dynamic: shown.dynamic.as_ref().map(|d| self.dynamic_output(d)),
            selection: Some(shown.selection.clone()),
            inline_arguments: false,
            ..InteractionOutput::default()
        }
    }

    /// The default of `prompt` as the person reads it: a distance in drawing units, an angle in
    /// degrees, a keyword by its label, a text as it is.
    fn default_text(&self, prompt: &arc_command::prompt::Prompt) -> Option<String> {
        use arc_command::PromptInput;
        let number = |v: f64| {
            let text = format!("{v:.6}");
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        };
        match prompt.default.as_ref()? {
            PromptInput::Distance(m) => Some(number(m / self.scale)),
            PromptInput::Angle(r) => Some(number(r.to_degrees())),
            PromptInput::Number(q) => Some(number(q.value())),
            PromptInput::Keyword(id) => {
                let option = prompt.keyword_options().find(|o| &o.id == id)?;
                Some(match &self.messages {
                    Some(localizer) => localizer.format(&option.label, &[]).text,
                    None => option.label.clone(),
                })
            }
            PromptInput::Text(text) => Some(text.clone()).filter(|t| !t.is_empty()),
            _ => None,
        }
    }

    /// Names the routine files of the setting to the controller, once for the drawing.
    fn load_at_start(&mut self, cx: &InteractionContext<'_>) {
        if std::mem::replace(&mut self.started, true) {
            return;
        }
        if let (Some(controller), Some(SettingValue::Text(files))) =
            (self.controller.as_mut(), cx.setting(crate::START_ROUTINES))
        {
            controller.set_file(cx.document_path());
            controller.load_at_start(start_files(&files));
        }
    }

    /// Runs one event through the controller, keeps what it shows and returns its errors.
    fn run(&mut self, document: &Document, event: Event) -> Vec<ErrorOut> {
        let Some(controller) = self.controller.as_mut() else {
            return Vec::new();
        };
        let mut out = controller.handle(document, event, &CrossingPicker);
        let errors = std::mem::take(&mut out.errors);
        self.keep(out);
        self.note(document);
        errors
    }

    /// A line-action intent: undo, redo and clear-selection are the controller's; any other command
    /// is returned for the host to run.
    /// The command of the shell that a line asks for: a file command typed with no command waiting, or
    /// the file window at the prompt of a file when Enter is pressed. Any other action comes back, with
    /// the file the window returned as the answer of its prompt.
    fn for_shell(&self, action: LineAction) -> std::result::Result<Intent, LineAction> {
        let Some(controller) = self.controller.as_ref() else {
            return Err(action);
        };
        let waiting = controller.file_prompt();
        match (action, waiting) {
            (LineAction::Repeat, Some(id)) => Ok(Intent::new(id)),
            (LineAction::Submit(text), Some(id)) if text.trim().is_empty() => Ok(Intent::new(id)),
            (LineAction::Submit(text), None) if controller.active_prompt().is_none() => {
                file_command(&text).ok_or(LineAction::Submit(text))
            }
            (LineAction::Invoke(intent), Some(id)) if intent.command == id => {
                Err(match intent.params.get("path").and_then(Json::as_str) {
                    Some(path) => LineAction::Submit(path.to_owned()),
                    None => LineAction::Invoke(intent),
                })
            }
            (action, _) => Err(action),
        }
    }

    fn intent(
        &mut self,
        document: &Document,
        intent: Intent,
        errors: &mut Vec<ErrorOut>,
    ) -> Option<Invocation> {
        let event = match intent.command.as_str() {
            EDIT_UNDO => Event::Undo,
            EDIT_REDO => Event::Redo,
            SELECT_CLEAR => Event::Escape,
            sheet_set::EDIT => Event::EditSheetSet(Json::Object(intent.params)),
            // The controller runs the file; the command by itself only names it.
            LOAD => {
                let path = intent.params.get("path").and_then(Json::as_str);
                Event::Submit(format!("{LOAD_WORD} {}", path.unwrap_or_default()))
            }
            _ => {
                return Some(Invocation::new(intent.command, Json::Object(intent.params)));
            }
        };
        errors.extend(self.run(document, event));
        None
    }

    /// Takes the document's scale and revision after the controller ran.
    fn note(&mut self, document: &Document) {
        let snapshot = document.snapshot();
        self.scale = meters_per_unit(&snapshot);
        self.seen = Some(snapshot.revision());
        let digits = Values::of(&snapshot, &|_: &str| None).int(settings::LENGTH_PRECISION);
        self.precision = usize::try_from(digits).map_or(3, |d| d.min(12));
    }

    /// Before an event: hands the host's permissions to the controller, and when the document
    /// changed since the last event without the controller, ends the active command.
    fn sync(&mut self, document: &Document, permissions: &BTreeSet<Permission>) {
        let snapshot = document.snapshot();
        let revision = snapshot.revision();
        let changed = self.seen.is_some_and(|seen| seen != revision);
        self.scale = meters_per_unit(&snapshot);
        self.seen = Some(revision);
        if let Some(controller) = self.controller.as_mut() {
            controller.set_permissions(permissions);
            if changed {
                let out = controller.external_change(document);
                self.keep(out);
            }
        }
    }

    /// The conversions between drawing units and the controller's meters. They are the only
    /// conversions of this adapter.
    fn to_meters(&self, p: [f64; 2]) -> [f64; 2] {
        [p[0] * self.scale, p[1] * self.scale]
    }

    fn to_drawing(&self, p: [f64; 2]) -> [f64; 2] {
        [p[0] / self.scale, p[1] / self.scale]
    }

    fn length_to_meters(&self, length: f64) -> f64 {
        length * self.scale
    }

    fn text(&self, message: &Message, arguments: &[(&str, Value)]) -> String {
        match &self.messages {
            Some(localizer) => localizer.format(message.message_id, arguments).text,
            None => message.message_id.to_owned(),
        }
    }

    fn history_text(&self, line: &HistoryLine) -> String {
        match line.role {
            LineRole::Input => line.text.clone(),
            LineRole::Command => {
                // The typed name (`LINE`) reads better than the identifier the history keeps.
                let name = typed_name(&line.text);
                self.text(&HISTORY_RAN, &[("command", Value::Text(name))])
            }
            LineRole::Cancelled => self.text(
                &HISTORY_CANCELLED,
                &[("command", Value::Text(typed_name(&line.text)))],
            ),
            LineRole::Failed => self.text(
                &HISTORY_FAILED,
                &[("command", Value::Text(typed_name(&line.text)))],
            ),
            LineRole::Report => {
                let args: Vec<(&str, Value)> = line
                    .args
                    .iter()
                    .map(|(name, value)| {
                        let shown = match (&self.messages, *name) {
                            // The panels name the kinds of entities.
                            (Some(localizer), "kind") => {
                                let id = format!("draftbuilder-kind-{}", value.replace('_', "-"));
                                localizer.format(&id, &[]).text
                            }
                            (Some(localizer), "properties") => property_names(localizer, value),
                            _ => value.clone(),
                        };
                        (*name, Value::Text(shown))
                    })
                    .collect();
                match &self.messages {
                    Some(localizer) => localizer.format(&line.text, &args).text,
                    None => line.text.clone(),
                }
            }
            LineRole::Undo => self.text(&HISTORY_UNDO, &[]),
            LineRole::Redo => self.text(&HISTORY_REDO, &[]),
            LineRole::Restored => self.text(
                &HISTORY_RESTORED,
                &[("count", Value::Text(line.text.clone()))],
            ),
            LineRole::Script => self.text(
                &HISTORY_SCRIPT,
                &[("count", Value::Text(line.text.clone()))],
            ),
            LineRole::ScriptStopped => self.text(
                &HISTORY_SCRIPT_STOPPED,
                &[("line", Value::Text(line.text.clone()))],
            ),
        }
    }

    fn dynamic_output(&self, out: &DynamicOut) -> DynamicOutput {
        let labels = match out.mode {
            DynamicMode::Relative => [&DISTANCE, &ANGLE],
            DynamicMode::Absolute => [&X, &Y],
            DynamicMode::Size => [&X_SIZE, &Y_SIZE],
        };
        let fields = out
            .fields
            .iter()
            .zip(labels)
            .enumerate()
            .map(|(index, (field, label))| DynamicField {
                label: label.message_id.to_owned(),
                // An unlocked field is empty: typed characters go into it, and the value at the
                // cursor is what the controller reports, not text the field holds.
                text: match (field.locked, self.typed.get(index)) {
                    (true, Some(typed)) if !typed.is_empty() => typed.clone(),
                    (true, _) => format!("{:.3}", field.value),
                    (false, _) => String::new(),
                },
                locked: field.locked,
                // The fields never take the keyboard: typed text goes to the command line, which
                // accepts coordinates and distances; a click puts the cursor in a field.
                focused: false,
                select_all: false,
                unit: String::new(),
                note: String::new(),
                warning: false,
                // Escape stays with the shell, which cancels the command through the line.
                escape_cancels: false,
            })
            .collect();
        DynamicOutput {
            // The panel at the pointer takes no arguments, so it gets the text.
            prompt: self.prompt_now().map_or_else(String::new, |p| {
                let args: Vec<(&str, Value)> = p
                    .message
                    .args
                    .iter()
                    .map(|(name, value)| (name.as_str(), Value::Text(value.clone())))
                    .collect();
                match &self.messages {
                    Some(localizer) => localizer.format(&p.message.id, &args).text,
                    None => p.message.id,
                }
            }),
            fields,
        }
    }

    fn overlays(&self, shown: &Outputs) -> Vec<ProductOverlay> {
        let mut overlays = Vec::new();
        self.difference_overlays(shown, &mut overlays);
        self.grip_overlays(shown, &mut overlays);
        if shown.placed.len() > 1 {
            overlays.push(ProductOverlay::Path {
                points: shown
                    .placed
                    .iter()
                    .map(|p| point3(self.to_drawing(*p)))
                    .collect(),
                dashed: false,
            });
        }
        if let Some(band) = shown.band {
            overlays.push(self.band_overlay(band));
        }
        if let (Some(cursor), Some(prompt)) = (shown.cursor, shown.prompt.as_ref()) {
            let taken: Vec<[f64; 2]> = shown.taken.iter().map(|p| self.to_drawing(*p)).collect();
            let radius_next =
                prompt.expects.contains(&Expect::Value) && !prompt.expects.contains(&Expect::Point);
            if let Some(points) = crate::preview::outline(
                &prompt.command,
                &taken,
                self.to_drawing(cursor.point),
                radius_next,
            ) {
                overlays.push(ProductOverlay::Path {
                    points: points.into_iter().map(point3).collect(),
                    dashed: false,
                });
            }
        }
        if let Some(snap) = shown.snap
            && let Some(kind) = marker_of(snap.kind)
        {
            overlays.push(ProductOverlay::Snap {
                kind,
                at: point3(self.to_drawing(snap.point)),
            });
        }
        overlays
    }

    /// What COMPARE found: what is new, what changed, and dashed what only the other drawing has.
    fn difference_overlays(&self, shown: &Outputs, overlays: &mut Vec<ProductOverlay>) {
        for difference in shown.differences.iter().flat_map(|d| d.iter()) {
            let points = match (difference.path.as_slice(), self.grip_half()) {
                ([point], Some(half)) => square(*point, half),
                (path, _) => path.iter().map(|p| point3(*p)).collect(),
            };
            let path = ProductOverlay::Path {
                points,
                dashed: difference.class == Class::Removed,
            };
            overlays.push(path.colored(match difference.class {
                Class::Added => OverlayColor::Accent,
                Class::Removed => OverlayColor::Error,
                Class::Modified => OverlayColor::Warning,
            }));
        }
    }

    /// Half the side of a grip, in drawing units.
    fn grip_half(&self) -> Option<f64> {
        let share = self.pixel_share?;
        Some(share * self.view_height * GRIP_HALF_PIXELS)
    }

    /// The grips as squares of a fixed size on the screen, the one being moved in another color, and
    /// what moving it to the cursor makes.
    fn grip_overlays(&self, shown: &Outputs, overlays: &mut Vec<ProductOverlay>) {
        for path in &shown.result {
            overlays.push(ProductOverlay::Path {
                points: path.iter().map(|p| point3(self.to_drawing(*p))).collect(),
                dashed: false,
            });
        }
        let Some(half) = self.grip_half() else {
            return;
        };
        for grip in &shown.grips {
            let outline = square(self.to_drawing(*grip), half);
            let color = if shown.hot == Some(*grip) {
                OverlayColor::Warning
            } else {
                OverlayColor::Accent
            };
            let fill = ProductOverlay::Fill {
                rings: vec![outline[..4].to_vec()],
            };
            let path = ProductOverlay::Path {
                points: outline,
                dashed: false,
            };
            overlays.extend([fill.colored(color), path.colored(color)]);
        }
    }

    fn band_overlay(&self, band: BandOut) -> ProductOverlay {
        let (start, end) = (
            point3(self.to_drawing(band.base)),
            point3(self.to_drawing(band.current)),
        );
        match band.mode {
            BandMode::Rubber => ProductOverlay::Line {
                from: start,
                to: end,
            },
            BandMode::Window => ProductOverlay::Band {
                start,
                end,
                kind: BandKind::Window,
            },
            BandMode::Crossing => ProductOverlay::Band {
                start,
                end,
                kind: BandKind::Crossing,
            },
        }
    }
}

/// The names of properties as the property panel writes them; those it does not have are its details.
fn property_names(localizer: &Localizer, names: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for name in names.split(", ") {
        let id = format!("draftbuilder-prop-{}", name.replace('_', "-"));
        let mut label = localizer.format(&id, &[]);
        if label.locale.is_none() {
            label = localizer.format("draftbuilder-prop-details", &[]);
        }
        if !out.contains(&label.text) {
            out.push(label.text);
        }
    }
    out.join(", ")
}

/// The closed outline of a square around a point.
fn square([x, y]: [f64; 2], half: f64) -> Vec<Point3> {
    [
        (-1.0, -1.0),
        (1.0, -1.0),
        (1.0, 1.0),
        (-1.0, 1.0),
        (-1.0, -1.0),
    ]
    .map(|(dx, dy)| point3([x + dx * half, y + dy * half]))
    .to_vec()
}

impl DrawingInteraction {
    /// Shows another current space the way it was last seen, a layout seen for the first time with its
    /// whole paper.
    fn follow_space(&mut self, snapshot: &Snapshot, camera: &ViewFrame) {
        let now = draftbuilder_commands::current_space(snapshot);
        if let Some(before) = self.space
            && now != self.space
        {
            self.cameras.insert(before, *camera);
            let seen = now.and_then(|space| self.cameras.get(&space));
            let paper = || draftbuilder_commands::layout::paper(snapshot, now?);
            self.view = Some(match (seen, seen.map_or_else(paper, |_| None)) {
                (Some(camera), _) => ViewRequest::Camera(*camera),
                (None, Some([a, b])) => {
                    // A little room around the paper.
                    let room = 0.05 * (b[0] - a[0]).max(b[1] - a[1]);
                    ViewRequest::Window {
                        a: [a[0] - room, a[1] - room],
                        b: [b[0] + room, b[1] + room],
                    }
                }
                (None, None) => ViewRequest::Extents,
            });
        }
        self.space = now;
    }

    /// Takes over a selection of the tab that was made outside the drawing, in the outliner. The
    /// shell hands the controller's own selection back as the tab's.
    fn follow_selection(&mut self, document: &Document, selection: &[ObjectId]) {
        if self.tab_selection != selection {
            self.tab_selection = selection.to_vec();
            if self.shown.selection != selection
                && let Some(controller) = self.controller.as_mut()
            {
                let out = controller.select(document, selection);
                self.keep(out);
            }
        }
    }

    /// Asks for `camera` moved by the pan the controller handed over.
    fn follow_pan(&mut self, camera: &ViewFrame) {
        if let Some(pan) = self.pan.take()
            && let Some(camera) = panned(camera, pan)
        {
            self.view = Some(ViewRequest::Camera(camera));
        }
    }

    /// Takes the height of the view for the size of the grips. A drawing is seen without perspective.
    fn follow_zoom(&mut self, camera: &ViewFrame) {
        if let arc_geom::view::Projection::Orthographic { height } = camera.projection() {
            self.view_height = height;
        }
    }

    /// Hands the controller the status bar toggles the user switched in this tab.
    fn use_toggles(&mut self, cx: &InteractionContext<'_>) {
        let tab = format!("{:?}", cx.tab());
        if let Some(controller) = self.controller.as_mut() {
            let toggles: Vec<(&str, Option<bool>)> = draftbuilder_commands::view::TOGGLES
                .iter()
                .map(|(name, _)| (*name, draftbuilder_commands::view::switched(&tab, name)))
                .collect();
            controller.set_toggles(&toggles);
        }
    }
}

impl Interaction for DrawingInteraction {
    fn handles(&self, command: &str) -> bool {
        // Undo, redo and clearing the selection are the controller's: undo steps back one answer.
        matches!(command, EDIT_UNDO | EDIT_REDO | SELECT_CLEAR)
    }

    fn pointer(&mut self, cx: &InteractionContext<'_>, event: &PointerEvent) -> bool {
        self.use_toggles(cx);
        self.follow_zoom(cx.camera());
        match cx.document() {
            Ok(document) => self.pointer_on(document, &cx.session().permissions, event),
            Err(_) => false,
        }
    }

    fn frame(&mut self, cx: &InteractionContext<'_>) {
        self.load_at_start(cx);
        if let Ok(document) = cx.document() {
            self.follow_space(&document.snapshot(), cx.camera());
            self.follow_selection(document, cx.selection());
        }
        self.follow_pan(cx.camera());
        self.follow_zoom(cx.camera());
    }

    fn advance(&mut self, cx: &InteractionContext<'_>) -> Result<bool> {
        let running = |this: &Self| {
            this.controller
                .as_ref()
                .is_some_and(Controller::routine_due)
        };
        if !running(self) {
            return Ok(false);
        }
        let document = cx.document()?;
        self.sync(document, &cx.session().permissions);
        let Some((mut out, more)) = self
            .controller
            .as_mut()
            .and_then(|c| c.advance(document, ROUTINE_TIME))
        else {
            return Ok(false);
        };
        let errors = std::mem::take(&mut out.errors);
        let file = self
            .controller
            .as_mut()
            .and_then(Controller::take_file_question);
        if let Some(command) = file {
            cx.ask(Intent::new(command));
        }
        self.keep(out);
        self.note(document);
        // The end of the routine shows in the next frame too.
        errors
            .first()
            .map_or(Ok(more || !running(self)), |e| Err(error_of(e)))
    }

    fn key(&mut self, cx: &InteractionContext<'_>, input: &KeyInput) -> KeyReply {
        let idle = self
            .controller
            .as_ref()
            .is_some_and(|c| c.active_prompt().is_none());
        match clipboard_command(input).filter(|_| idle) {
            Some(command) => {
                // The history of the command line shows what went wrong.
                let _ = self.line(cx, LineAction::Submit(command.to_owned()));
                KeyReply::Consumed
            }
            None => KeyReply::Pass,
        }
    }

    fn dynamic(&mut self, cx: &InteractionContext<'_>, event: &DynamicEvent) {
        self.use_toggles(cx);
        if let Ok(document) = cx.document() {
            self.dynamic_on(document, &cx.session().permissions, event);
        }
    }

    fn line(&mut self, cx: &InteractionContext<'_>, action: LineAction) -> Result<()> {
        self.use_toggles(cx);
        if let Some(controller) = self.controller.as_mut() {
            controller.set_file(cx.document_path());
        }
        let action = match self.for_shell(action) {
            Ok(intent) => {
                cx.ask(intent);
                return Ok(());
            }
            Err(action) => action,
        };
        let document = cx.document()?;
        let ran = self.line_on(document, &cx.session().permissions, action);
        if self
            .controller
            .as_mut()
            .is_some_and(Controller::take_previewed)
        {
            cx.ask_panel(crate::PREVIEW);
        }
        if self
            .controller
            .as_mut()
            .is_some_and(Controller::take_sheet_set_opened)
        {
            cx.ask_panel(crate::SHEET_SET);
        }
        if clipboard::take_fresh() {
            // The platform reports the paste shortcut only when the system clipboard has something.
            cx.ask_clipboard_text(&self.text(&TITLE, &[]));
        }
        match ran {
            Err(error) => Err(error),
            Ok(None) => Ok(()),
            Ok(Some(invocation)) => {
                let run = cx.invoke(invocation).map(|_| ());
                self.refresh_on(document);
                // The invocation's own error is reported first; a pending error does not hide it.
                run.and(self.stale_error())
            }
        }
    }

    fn output(&self) -> InteractionOutput {
        self.output_now()
    }

    fn state(&self) -> InteractionOutput {
        self.state_now()
    }

    fn take_view(&mut self) -> Option<ViewRequest> {
        self.view.take()
    }

    fn closing(&mut self, cx: &InteractionContext<'_>) {
        if let Ok(document) = cx.document() {
            self.closing_on(document);
        }
    }
}

/// `camera` moved so that the drawing moves by `pan` on the screen; `None` when no frame is there.
fn panned(camera: &ViewFrame, pan: [f64; 2]) -> Option<ViewFrame> {
    let by = Vector3::new(pan[0], pan[1], 0.0);
    ViewFrame::new(
        camera.eye() - by,
        camera.target() - by,
        camera.up_hint(),
        camera.projection(),
        camera.near(),
        camera.far(),
    )
    .ok()
}

/// The clipboard command of a key with the command key: C, X or V.
fn clipboard_command(input: &KeyInput) -> Option<&'static str> {
    if !input.modifiers.command || input.modifiers.alt {
        return None;
    }
    match input.key? {
        Key::C => Some("COPYCLIP"),
        Key::X => Some("CUTCLIP"),
        Key::V => Some("PASTECLIP"),
        _ => None,
    }
}

/// The shell command that the typed line `text` names, with the file after the name when there is one.
fn file_command(text: &str) -> Option<Intent> {
    let text = text.trim();
    let (word, file) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let file = file.trim().trim_matches('"');
    let id = match (word.to_ascii_uppercase().as_str(), file.is_empty()) {
        ("NEW", true) => FILE_NEW,
        ("OPEN", _) => FILE_OPEN,
        ("SAVE" | "QSAVE", true) => FILE_SAVE,
        ("SAVE" | "SAVEAS", _) => FILE_SAVE_AS,
        ("CLOSE", true) => FILE_CLOSE,
        ("QUIT" | "EXIT", true) => APP_QUIT,
        _ => return None,
    };
    let intent = Intent::new(id);
    Some(match file {
        "" => intent,
        file => intent.with("path", file),
    })
}

/// The typed name of the command `id` (`LINE`), or the identifier when it has none.
fn typed_name(id: &str) -> String {
    draftbuilder_commands::vocabulary::NAMES
        .iter()
        .find(|name| name.id == id)
        .and_then(|name| name.typed)
        .map_or_else(|| id.to_owned(), str::to_owned)
}

/// The marker of a snap kind; kinds without a marker in the UI kit are not drawn.
fn marker_of(kind: SnapKind) -> Option<MarkerKind> {
    Some(match kind {
        SnapKind::Endpoint => MarkerKind::Endpoint,
        SnapKind::Midpoint => MarkerKind::Midpoint,
        SnapKind::Center => MarkerKind::Center,
        SnapKind::Intersection => MarkerKind::Intersection,
        SnapKind::Perpendicular => MarkerKind::Perpendicular,
        SnapKind::Tangent => MarkerKind::Tangent,
        SnapKind::Nearest => MarkerKind::Nearest,
        SnapKind::Node => MarkerKind::Node,
        SnapKind::Quadrant => MarkerKind::Quadrant,
        _ => return None,
    })
}

/// A model point (drawing units) as a model point of the viewport.
fn point3(p: [f64; 2]) -> Point3 {
    Point3::new(p[0], p[1], 0.0)
}

fn error_out(error: &Error) -> ErrorOut {
    ErrorOut {
        code: error.code(),
        category: error.category(),
        message_id: error.message_id(),
        arguments: error
            .arguments()
            .iter()
            .map(|(name, value)| (*name, value.clone()))
            .collect(),
        details: error
            .details()
            .iter()
            .map(|(name, value)| (*name, value.clone()))
            .collect(),
    }
}

/// The error a controller error reports: its code, category, message and arguments.
fn error_of(out: &ErrorOut) -> Error {
    let mut error = Error::new(ErrorCode {
        code: out.code,
        category: out.category,
        message_id: out.message_id,
    });
    for (name, value) in out.arguments.iter().cloned() {
        error = error.with_arg(name, value);
    }
    for (name, value) in out.details.iter().cloned() {
        error = error.with_detail(name, value);
    }
    error
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod tests {
    use std::collections::BTreeSet;

    use arc_app::commands::{EDIT_REDO, EDIT_UNDO, SELECT_CLEAR};
    use arc_base::Limits;
    use arc_base::error::{Category, Value};
    use arc_base::math::Point3;
    use arc_command::{Invocation, Invoker, Permission, Session, Surface};
    use arc_doc::graph::Evaluators;
    use arc_doc::{Document, DocumentConfig, Snapshot};
    use arc_draft::types::LINE;
    use arc_draft_dxf::fields::Reader;
    use arc_geom::Segment2;
    use arc_geom::encoding::GeomCodec;
    use arc_ui::egui::{Modifiers, PointerButton};
    use arc_ui::{DynamicEvent, Intent, LineAction, PointerEvent, PointerKind, ProductOverlay};
    use draftbuilder_commands::{install, model_space, registry, types};
    use serde_json::json;

    use super::*;

    fn session() -> Session {
        Session::new(
            Surface::CommandLine,
            [
                Permission::Read,
                Permission::Edit,
                Permission::FileRead,
                Permission::FileWrite,
            ],
        )
    }

    /// A document with the product's types, without a model space.
    fn bare_document() -> Document {
        let config = DocumentConfig {
            workers: 0,
            ..DocumentConfig::default()
        };
        let document = Document::open(
            Snapshot::empty(Arc::new(types().unwrap())),
            Arc::new(Evaluators::new()),
            config,
        )
        .unwrap();
        install(&document);
        document
    }

    /// A new drawing with the given `draftbuilder.drawing.new` parameters.
    fn drawing(params: serde_json::Value) -> Document {
        let document = bare_document();
        Invoker::new(&registry().unwrap())
            .invoke(
                &document,
                &session(),
                Invocation::new("draftbuilder.drawing.new", params),
            )
            .unwrap();
        document
    }

    fn edit() -> BTreeSet<Permission> {
        [Permission::Read, Permission::Edit].into_iter().collect()
    }

    fn read_only() -> BTreeSet<Permission> {
        [Permission::Read].into_iter().collect()
    }

    fn adapter() -> DrawingInteraction {
        DrawingInteraction::new(Some(Arc::new(crate::localizer(&[]).unwrap())))
    }

    fn pointer(kind: PointerKind, at: [f64; 2], button: Option<PointerButton>) -> PointerEvent {
        PointerEvent {
            kind,
            button,
            modifiers: Modifiers::NONE,
            pixel: at,
            model: Some(Point3::new(at[0], at[1], 0.0)),
            pixels_per_unit: Some(1.0),
        }
    }

    fn click(
        adapter: &mut DrawingInteraction,
        document: &Document,
        permissions: &BTreeSet<Permission>,
        at: [f64; 2],
    ) -> bool {
        adapter.pointer_on(
            document,
            permissions,
            &pointer(PointerKind::Click, at, Some(PointerButton::Primary)),
        )
    }

    fn hover(
        adapter: &mut DrawingInteraction,
        document: &Document,
        permissions: &BTreeSet<Permission>,
        at: [f64; 2],
    ) -> bool {
        adapter.pointer_on(document, permissions, &pointer(PointerKind::Move, at, None))
    }

    fn typed(
        adapter: &mut DrawingInteraction,
        document: &Document,
        permissions: &BTreeSet<Permission>,
        text: &str,
    ) -> Result<()> {
        adapter
            .line_on(document, permissions, LineAction::Submit(text.to_owned()))
            .map(|request| assert!(request.is_none()))
    }

    /// The segments of the model space as (start, end) pairs, in drawing units.
    fn segments(document: &Document) -> Vec<([f64; 2], [f64; 2])> {
        let snapshot = document.snapshot();
        let mut out = Vec::new();
        for (_, object) in snapshot.iter_type(LINE).unwrap() {
            let reader = Reader::new(snapshot.registry(), LINE, &object.values);
            if let Some(arc_doc::Value::Geometry(bytes)) = reader.get("geometry") {
                let segment = Segment2::decode(&bytes.0, &Limits::DEFAULT).unwrap();
                let (a, b) = (segment.start(), segment.end());
                out.push(([a.x, a.y], [b.x, b.y]));
            }
        }
        out
    }

    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn a_line_drawn_by_two_clicks_shows_its_rubber_line_and_is_written() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        assert!(a.output_now().status.active);
        // The shell echoes the typed command; the controller's history holds only its results.
        assert!(a.output_now().history.is_empty());

        assert!(click(&mut a, &document, &p, [0.0, 0.0]));
        assert_eq!(a.output_now().status.answers, 1);
        assert!(!hover(&mut a, &document, &p, [4.0, 0.0]));
        assert!(a.output_now().overlays.iter().any(|o| matches!(
            o,
            ProductOverlay::Line { from, to }
                if near([from.x, from.y], [0.0, 0.0]) && near([to.x, to.y], [4.0, 0.0])
        )),);

        assert!(click(&mut a, &document, &p, [10.0, 0.0]));
        typed(&mut a, &document, &p, "").unwrap();
        let out = a.output_now();
        assert!(!out.status.active);
        assert!(out.status.has_last);
        assert_eq!(segments(&document), vec![([0.0, 0.0], [10.0, 0.0])]);
    }

    #[test]
    fn millimeter_coordinates_are_drawing_units_in_and_out() {
        // The default drawing is metric: its drawing unit is a millimeter.
        let document = drawing(json!({}));
        let scale = meters_per_unit(&document.snapshot());
        assert!((scale - 0.001).abs() < 1e-12, "{scale}");

        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        assert!(click(&mut a, &document, &p, [100.0, 0.0]));
        assert!(!hover(&mut a, &document, &p, [150.0, 0.0]));
        let rubber = a.output_now().overlays.into_iter().find_map(|o| match o {
            ProductOverlay::Line { from, to } => Some(([from.x, from.y], [to.x, to.y])),
            _ => None,
        });
        let (from, to) = rubber.expect("a rubber line");
        assert!(
            near(from, [100.0, 0.0]) && near(to, [150.0, 0.0]),
            "{from:?} {to:?}"
        );

        assert!(click(&mut a, &document, &p, [200.0, 0.0]));
        typed(&mut a, &document, &p, "").unwrap();
        let lines = segments(&document);
        assert_eq!(lines.len(), 1);
        assert!(near(lines[0].0, [100.0, 0.0]) && near(lines[0].1, [200.0, 0.0]));
    }

    #[test]
    fn escape_cancels_the_line_and_says_so_in_the_history() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        click(&mut a, &document, &p, [0.0, 0.0]);
        assert!(
            a.line_on(&document, &p, LineAction::Cancel)
                .unwrap()
                .is_none()
        );
        let out = a.output_now();
        assert!(out.prompt.is_none());
        assert!(!out.status.active);
        assert!(segments(&document).is_empty());
        let last = out.history.last().unwrap();
        assert!(last.starts_with("Cancelled"), "{last}");
        assert!(last.contains("LINE"), "{last}");
    }

    #[test]
    fn a_keyboard_entered_coordinate_answers_the_point() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        typed(&mut a, &document, &p, "1,2").unwrap();
        typed(&mut a, &document, &p, "@10,0").unwrap();
        typed(&mut a, &document, &p, "").unwrap();
        let lines = segments(&document);
        assert_eq!(lines.len(), 1);
        assert!(near(lines[0].0, [1.0, 2.0]) && near(lines[0].1, [11.0, 2.0]));
    }

    #[test]
    fn dynamic_fields_start_empty_and_follow_the_typed_text() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        click(&mut a, &document, &p, [0.0, 0.0]);
        let dynamic = a.output_now().dynamic.expect("point input shows the panel");
        assert_eq!(dynamic.fields[0].label, DISTANCE.message_id);
        assert_eq!(dynamic.fields[1].label, ANGLE.message_id);
        assert_eq!(dynamic.fields[0].text, "");
        assert!(!dynamic.fields[0].locked);

        let edit_field = |a: &mut DrawingInteraction, text: &str| {
            a.dynamic_on(
                &document,
                &p,
                &DynamicEvent::Edited {
                    index: 0,
                    text: text.to_owned(),
                },
            );
        };
        edit_field(&mut a, "1");
        edit_field(&mut a, "15");
        let field = &a.output_now().dynamic.unwrap().fields[0];
        assert_eq!((field.text.as_str(), field.locked), ("15", true));

        edit_field(&mut a, "");
        let field = &a.output_now().dynamic.unwrap().fields[0];
        assert_eq!((field.text.as_str(), field.locked), ("", false));
    }

    #[test]
    fn undo_then_redo_restores_the_line() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        click(&mut a, &document, &p, [0.0, 0.0]);
        click(&mut a, &document, &p, [10.0, 0.0]);
        typed(&mut a, &document, &p, "").unwrap();
        assert_eq!(segments(&document).len(), 1);

        let undo = a.line_on(&document, &p, LineAction::Invoke(Intent::new(EDIT_UNDO)));
        assert!(undo.unwrap().is_none());
        assert!(segments(&document).is_empty());

        let redo = a.line_on(&document, &p, LineAction::Invoke(Intent::new(EDIT_REDO)));
        assert!(
            redo.unwrap().is_none(),
            "redo is the controller's, not a host command"
        );
        assert_eq!(segments(&document), vec![([0.0, 0.0], [10.0, 0.0])]);
        assert_eq!(a.output_now().history.last().unwrap(), "Redo");
    }

    #[test]
    fn only_a_primary_click_is_consumed() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        let secondary = pointer(
            PointerKind::Click,
            [1.0, 1.0],
            Some(PointerButton::Secondary),
        );
        assert!(!a.pointer_on(&document, &p, &secondary));
        assert_eq!(a.output_now().status.answers, 0);
    }

    #[test]
    fn a_line_action_reports_its_own_error_with_its_arguments() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        let result = a.line_on(
            &document,
            &p,
            LineAction::Submit("NOSUCHCOMMAND".to_owned()),
        );
        let Err(error) = result else {
            panic!("an unknown command is an error");
        };
        assert_eq!(
            error.arguments().get("name"),
            Some(&Value::Text("NOSUCHCOMMAND".to_owned()))
        );
        let localizer = crate::localizer(&[]).unwrap();
        assert!(
            localizer
                .format_error(&error)
                .text
                .contains("NOSUCHCOMMAND"),
            "{}",
            localizer.format_error(&error).text
        );
    }

    #[test]
    fn a_hover_error_is_not_reported_by_a_later_command() {
        // No model space: a hover fails, and the next command-line action succeeds.
        let document = bare_document();
        let p = edit();
        let mut a = adapter();
        assert!(!hover(&mut a, &document, &p, [1.0, 1.0]));
        assert!(
            a.line_on(&document, &p, LineAction::Submit(String::new()))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_dynamic_error_is_reported_once_by_the_next_line_action() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        click(&mut a, &document, &p, [0.0, 0.0]);
        a.dynamic_on(
            &document,
            &p,
            &DynamicEvent::Edited {
                index: 0,
                text: "abc".to_owned(),
            },
        );
        a.dynamic_on(&document, &p, &DynamicEvent::Enter { index: 0 });

        assert!(a.line_on(&document, &p, LineAction::Cancel).is_err());
        assert!(
            a.line_on(&document, &p, LineAction::Cancel)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_host_without_edit_cannot_draw_the_line() {
        let document = drawing(json!({"unit": "meter"}));
        let read = read_only();
        let mut a = adapter();
        let started = a.line_on(&document, &read, LineAction::Submit("LINE".to_owned()));
        click(&mut a, &document, &read, [0.0, 0.0]);
        click(&mut a, &document, &read, [10.0, 0.0]);
        let finished = a.line_on(&document, &read, LineAction::Submit(String::new()));
        assert!(started.is_err() || finished.is_err());
        assert!(segments(&document).is_empty());
    }

    #[test]
    fn escape_clears_a_pending_window_when_no_command_is_active() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        assert!(click(&mut a, &document, &p, [0.0, 0.0]));
        let out = a.output_now();
        assert!(
            out.status.has_selection,
            "a pending window counts as a selection to clear"
        );
        assert!(
            out.overlays
                .iter()
                .any(|o| matches!(o, ProductOverlay::Band { .. }))
        );

        a.line_on(&document, &p, LineAction::Invoke(Intent::new(SELECT_CLEAR)))
            .unwrap();
        let out = a.output_now();
        assert!(!out.status.has_selection);
        assert!(
            !out.overlays
                .iter()
                .any(|o| matches!(o, ProductOverlay::Band { .. }))
        );
    }

    #[test]
    fn a_change_made_outside_the_controller_ends_the_command() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        click(&mut a, &document, &p, [0.0, 0.0]);
        assert!(a.output_now().status.active);

        let space = model_space(&document.snapshot()).unwrap().to_string();
        Invoker::new(&registry().unwrap())
            .invoke(
                &document,
                &session(),
                Invocation::new(
                    "core.draft.entity.create",
                    json!({"owner": space, "geometry": {"kind": "segment", "start": [50.0, 0.0], "end": [60.0, 0.0]}}),
                ),
            )
            .unwrap();

        hover(&mut a, &document, &p, [5.0, 5.0]);
        let out = a.output_now();
        assert!(!out.status.active);
        assert!(out.prompt.is_none());
    }

    #[test]
    fn a_zero_or_non_finite_scale_is_absent_and_consumes_nothing() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "LINE").unwrap();
        for scale in [0.0, f64::NAN, f64::INFINITY, -1.0] {
            let event = PointerEvent {
                pixels_per_unit: Some(scale),
                ..pointer(PointerKind::Click, [0.0, 0.0], Some(PointerButton::Primary))
            };
            assert!(!a.pointer_on(&document, &p, &event), "scale {scale}");
        }
        assert_eq!(a.output_now().status.answers, 0);
    }

    #[test]
    fn a_group_left_open_is_closed_by_closing_and_undoes_as_one_step() {
        let document = drawing(json!({"unit": "meter"}));
        let p = edit();
        let mut a = adapter();
        typed(&mut a, &document, &p, "UNDO GROUP batch").unwrap();
        typed(&mut a, &document, &p, "LINE").unwrap();
        click(&mut a, &document, &p, [0.0, 0.0]);
        click(&mut a, &document, &p, [10.0, 0.0]);
        typed(&mut a, &document, &p, "").unwrap();
        typed(&mut a, &document, &p, "LINE").unwrap();
        click(&mut a, &document, &p, [0.0, 5.0]);
        click(&mut a, &document, &p, [10.0, 5.0]);
        typed(&mut a, &document, &p, "").unwrap();
        assert_eq!(a.controller.as_ref().unwrap().open_groups(), 1);
        assert_eq!(segments(&document).len(), 2);

        let revision = document.snapshot().revision();
        a.closing_on(&document);
        assert_eq!(a.controller.as_ref().unwrap().open_groups(), 0);
        assert_eq!(
            document.snapshot().revision(),
            revision,
            "closing a group changes no document content"
        );
        assert_eq!(segments(&document).len(), 2);

        let mut fresh = adapter();
        let undo = fresh.line_on(&document, &p, LineAction::Invoke(Intent::new(EDIT_UNDO)));
        assert!(undo.unwrap().is_none());
        assert!(
            segments(&document).is_empty(),
            "the closed group undoes as one step in a fresh controller"
        );
    }

    #[test]
    fn an_interaction_without_a_controller_reports_its_error_on_every_line_action() {
        let document = bare_document();
        let p = edit();
        let error = Error::new(ErrorCode {
            code: "draftbuilder.test.unavailable",
            category: Category::InvalidInput,
            message_id: "draftbuilder-test-unavailable",
        });
        let mut a = DrawingInteraction::failed(&error, None);
        assert!(a.line_on(&document, &p, LineAction::ClearInput).is_err());
        assert!(
            a.line_on(&document, &p, LineAction::Submit("LINE".to_owned()))
                .is_err()
        );
        assert!(!click(&mut a, &document, &p, [0.0, 0.0]));
    }

    #[test]
    fn a_pan_moves_the_drawing_with_the_camera_once() {
        let document = drawing(json!({"unit": "millimeter"}));
        let mut adapter = adapter();
        for line in ["PAN", "0,0", "30,-10"] {
            let action = LineAction::Submit(line.to_owned());
            adapter.line_on(&document, &edit(), action).unwrap();
        }
        let camera = ViewFrame::new(
            Point3::new(5.0, 5.0, 100.0),
            Point3::new(5.0, 5.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            arc_geom::view::Projection::Orthographic { height: 50.0 },
            -1000.0,
            1000.0,
        )
        .unwrap();
        adapter.follow_pan(&camera);
        let Some(ViewRequest::Camera(moved)) = adapter.view.take() else {
            panic!("a pan asks for a camera")
        };
        let moved_by = moved.target() - camera.target();
        assert!((moved_by - Vector3::new(-30.0, 10.0, 0.0)).norm() < 1e-9);
        assert_eq!(moved.projection(), camera.projection());
        adapter.follow_pan(&camera);
        assert_eq!(adapter.view, None);
    }

    #[test]
    fn a_selection_made_in_the_outliner_is_the_selection_of_the_drawing() {
        let document = drawing(json!({"unit": "millimeter"}));
        let mut adapter = adapter();
        for line in ["LINE", "0,0", "10,0", ""] {
            let action = LineAction::Submit(line.to_owned());
            adapter.line_on(&document, &edit(), action).unwrap();
        }
        let snapshot = document.snapshot();
        let line = snapshot.iter_type(LINE).unwrap().next().unwrap().1.id;
        adapter.follow_selection(&document, &[line]);
        assert_eq!(adapter.shown.selection, [line]);
        // The drawing clears it; the tab still reports the selection of the last frame.
        adapter
            .line_on(&document, &edit(), LineAction::Cancel)
            .unwrap();
        adapter.follow_selection(&document, &[line]);
        assert!(adapter.shown.selection.is_empty());
    }

    #[test]
    fn the_clipboard_keys_run_the_clipboard_commands() {
        let command = |key, alt| {
            let mut input = KeyInput::key(key);
            input.modifiers.command = true;
            input.modifiers.alt = alt;
            super::clipboard_command(&input)
        };
        assert_eq!(command(Key::C, false), Some("COPYCLIP"));
        assert_eq!(command(Key::V, false), Some("PASTECLIP"));
        assert_eq!(command(Key::V, true), None);
        assert_eq!(super::clipboard_command(&KeyInput::key(Key::X)), None);
    }

    #[test]
    fn typed_file_commands_go_to_the_shell() {
        let id = |text: &str| super::file_command(text).map(|i| i.command);
        assert_eq!(id("qsave").as_deref(), Some("app.file.save"));
        assert_eq!(id("QUIT").as_deref(), Some("app.shell.quit"));
        assert_eq!(id("LINE"), None);
        assert_eq!(id("NEW wall"), None);
        let open = super::file_command("Open \"/my plans/a.dxf\"").unwrap();
        assert_eq!(open.command, "app.file.open");
        assert_eq!(open.params["path"], "/my plans/a.dxf");
    }
}
