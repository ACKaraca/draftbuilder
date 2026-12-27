//! The DraftBuilder desktop application (wiring only): the DraftBuilder type set and commands
//! in the windowed shell of `arc-app`, with the viewport and the layout tabs of `draftbuilder-ui`
//! drawing the current space. DXF is a native format of the application: a `.dxf` file
//! opens and saves through the application's own open and save path, and a `.dwg` file opens and is
//! saved as DXF. The binary builds this
//! product and starts the event loop; tests drive the same product headless.

use std::path::Path;
use std::sync::Arc;

use arc_app::application::Banner;
use arc_app::product::{
    Entry, Extractor, FileType, NativeFormat, Opened, PathDialog, PathFilter, PathMode, Product,
    ProductBuilder,
};
use arc_app::shell::{self, AssistantPanel, CommandLinePanel, OutlinerPanel, ShellConfig};
use arc_base::{Error, Result};
use arc_command::{Clock, Session};
use arc_doc::DocumentConfig;
use arc_doc::package::LockOwner;
use arc_gpu::extract;
use arc_ui::{Axis, Binding, Dock, DockLayout};
use draftbuilder_ui::{preview::PlotPreview, properties::Properties, sheet, tabs::SheetViewport};

pub mod chrome;
mod display;
pub mod interaction;
mod preview;
pub mod routine;
pub mod tabs;

/// The viewport panel.
pub const VIEWPORT: &str = "draftbuilder.viewport";
/// The property grid.
pub const PROPERTIES: &str = "draftbuilder.properties";
/// The outliner.
pub const OUTLINER: &str = "draftbuilder.outliner";
/// The command line.
pub const COMMAND_LINE: &str = "draftbuilder.command_line";
/// The preview of a plot.
pub const PREVIEW: &str = "draftbuilder.preview";
/// The panel that lets an assistant work on the open drawing.
pub const ASSISTANT: &str = "draftbuilder.assistant";

/// A message of the application.
struct Message {
    message_id: &'static str,
}

const TITLE: Message = Message {
    message_id: "draftbuilder-title",
};

fn entry(id: &str, label: Message, make: fn() -> Box<dyn shell::Panel>) -> Entry {
    Entry {
        id: id.into(),
        message_id: label.message_id.into(),
        factory: Arc::new(make),
    }
}

/// Shown above a drawing whose file has entities that the drawing does not hold.
const UNREAD: Message = Message {
    message_id: "draftbuilder-file-unread",
};

/// Opens a DXF or DWG file, with a message when entities of the file are missing from the drawing.
fn open_drawing(path: &Path, config: DocumentConfig, session: &Session) -> Result<Opened> {
    let (document, unread) = draftbuilder_commands::open_counted(path, config, session)?;
    let mut opened = Opened::from(document);
    if unread.count > 0 {
        opened.banners.push(
            Banner::new(UNREAD.message_id)
                .with("count", unread.count)
                .with("kinds", unread.kinds),
        );
    }
    Ok(opened)
}

/// The product of the application: the type set and commands of `draftbuilder-commands`, the
/// shell commands and settings, the `draftb` package, the native `dxf` file type and `dwg` for
/// reading, the panels and the drafting extractor.
///
/// # Errors
/// The registries' errors; none occur for this set.
pub fn product(clock: Arc<dyn Clock>, owner: LockOwner) -> Result<Product> {
    let mut builder = ProductBuilder::new("draftbuilder", env!("CARGO_PKG_VERSION"))
        .with_types(draftbuilder_commands::types()?)
        .with_commands(draftbuilder_commands::registry()?);
    arc_app::commands::register(builder.commands_mut())?;
    draftbuilder_commands::interaction::register_load(builder.commands_mut())?;
    builder.last_objects(draftbuilder_commands::last_objects);
    builder.new_document_command(draftbuilder_commands::new_drawing::ID);
    let messages = localizer(&os_locales()).ok().map(Arc::new);
    builder.interaction(move || Box::new(interaction::DrawingInteraction::new(messages.clone())));
    shell::prefs::register_settings(&mut builder)?;
    arc_app::automation::register_settings(&mut builder)?;
    builder.package_extension("draftb");
    builder.file_type(FileType {
        extension: "draftb".into(),
        message_id: "draftbuilder-file-draftb".into(),
        open: true,
        save: true,
    })?;
    builder.file_type(FileType {
        extension: "dxf".into(),
        message_id: "draftbuilder-file-dxf".into(),
        open: true,
        save: true,
    })?;
    // Read only: a drawing from a DWG file is saved as DXF, which the shell asks a file for.
    builder.file_type(FileType {
        extension: "dwg".into(),
        message_id: "draftbuilder-file-dwg".into(),
        open: true,
        save: false,
    })?;
    for extension in ["dxf", "dwg"] {
        builder.opener(
            extension,
            NativeFormat::new(open_drawing, draftbuilder_commands::save_document),
        )?;
    }
    path_dialogs(&mut builder);
    let panels = [
        entry(
            VIEWPORT,
            Message {
                message_id: "draftbuilder-panel-viewport",
            },
            || shell::panel(SheetViewport::new()),
        ),
        entry(
            PROPERTIES,
            Message {
                message_id: "draftbuilder-panel-properties",
            },
            || shell::panel(Properties::default()),
        ),
        entry(
            OUTLINER,
            Message {
                message_id: "draftbuilder-panel-outliner",
            },
            || shell::panel(OutlinerPanel::default()),
        ),
        entry(
            COMMAND_LINE,
            Message {
                message_id: "draftbuilder-panel-command-line",
            },
            || shell::panel(CommandLinePanel),
        ),
        entry(
            ASSISTANT,
            Message {
                message_id: "draftbuilder-panel-assistant",
            },
            || shell::panel(AssistantPanel::default()),
        ),
        entry(
            PREVIEW,
            Message {
                message_id: "draftbuilder-panel-preview",
            },
            || shell::panel(PlotPreview::default()),
        ),
    ];
    for panel in panels {
        builder.panel(panel)?;
    }
    builder.extractor(Extractor {
        id: "draftbuilder.draft".into(),
        types: sheet::types().map(str::to_owned).collect(),
        factory: Arc::new(|| -> extract::Extractor {
            let drawing = sheet::Drawing::default();
            shell::extractor(move |snapshot, object, _| drawing.extract(snapshot, object))
        }),
    })?;
    builder.extraction_dependents(display::dependents);
    // An assistant that asks for a view sees the model space, as `draftbuilder-cli render` draws it.
    builder.view_renderer(Arc::new(arc_app::render::SnapshotRenderer::with_drawing(
        display::model_space,
    )));
    builder.build(clock, owner)
}

fn tabs(panels: &[&str]) -> Dock {
    Dock::Tabs {
        tabs: panels.iter().map(|p| (*p).to_owned()).collect(),
        active: 0,
    }
}

/// The shell configuration: the viewport in the middle, the outliner and the property grid on
/// the right, the command line below; the default menu bar; and key bindings for the file
/// commands. `seed` seeds the invocations (see [`ShellConfig::seed`]).
///
/// # Errors
/// None for this layout and menu; their validation errors otherwise.
pub fn config(seed: u64) -> Result<ShellConfig> {
    let right = Dock::Split {
        axis: Axis::Vertical,
        fraction: 0.3,
        first: Box::new(tabs(&[OUTLINER])),
        second: Box::new(tabs(&[PROPERTIES, ASSISTANT])),
    };
    let top = Dock::Split {
        axis: Axis::Horizontal,
        fraction: 0.7,
        first: Box::new(tabs(&[VIEWPORT, PREVIEW])),
        second: Box::new(right),
    };
    let root = Dock::Split {
        axis: Axis::Vertical,
        fraction: 0.7,
        first: Box::new(top),
        second: Box::new(tabs(&[COMMAND_LINE])),
    };
    let binding = |keys: &str, command: &str| Binding {
        keys: keys.into(),
        command: command.into(),
    };
    Ok(ShellConfig {
        layout: DockLayout::new(root, Vec::new())?,
        menu: shell::default_menu()?,
        bindings: vec![
            binding("Ctrl+N", arc_app::commands::FILE_NEW),
            binding("Ctrl+O", arc_app::commands::FILE_OPEN),
            binding("Ctrl+S", arc_app::commands::FILE_SAVE),
            binding("Ctrl+Shift+S", arc_app::commands::FILE_SAVE_AS),
            binding("Ctrl+W", arc_app::commands::FILE_CLOSE),
            binding("Ctrl+Q", arc_app::commands::APP_QUIT),
        ],
        // Dark, as drafting applications are drawn; a user's choice overrides it.
        appearance: arc_ui::Appearance {
            theme: arc_ui::ThemeId::Dark,
            ..arc_ui::Appearance::default()
        },
        display: Some(arc_app::shell::DisplayProbe(Arc::new(chrome::display))),
        overlays: None,
        work_plane: None,
        initial_view: None,
        start_title: Some("draftbuilder-title".to_owned()),
        start_items: Vec::new(),
        toolbar: Vec::new(),
        command_tabs: tabs::command_tabs(),
        offer_contextual_tabs: false,
        quick_access: tabs::quick_access(),
        icons: tabs::icons(),
        status: chrome::status(),
        status_text: None,
        seed,
    })
}

/// The languages the operating system asks for, in the order the environment names them.
#[must_use]
pub fn os_locales() -> Vec<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|n| std::env::var(n).ok())
        .collect()
}

/// The file windows of the commands that ask for a file.
#[expect(clippy::too_many_lines, reason = "one entry for each file window")]
fn path_dialogs(builder: &mut ProductBuilder) {
    builder.path_dialog(
        draftbuilder_commands::plot::PLOT,
        PathDialog {
            mode: PathMode::Save,
            title: "db-cmd-plot-label".into(),
            filters: vec![
                PathFilter {
                    message_id: "draftbuilder-file-pdf".into(),
                    extensions: vec!["pdf".into()],
                },
                PathFilter {
                    message_id: "draftbuilder-file-svg".into(),
                    extensions: vec!["svg".into()],
                },
                PathFilter {
                    message_id: "draftbuilder-file-png".into(),
                    extensions: vec!["png".into()],
                },
                PathFilter {
                    message_id: "draftbuilder-file-tiff".into(),
                    extensions: vec!["tiff".into()],
                },
            ],
            default_name: Some("{document}.pdf".into()),
        },
    );
    builder.path_dialog(
        draftbuilder_commands::hatch::LOAD_PATTERNS,
        PathDialog {
            mode: PathMode::Open,
            title: "db-cmd-hatch-load-label".into(),
            filters: vec![PathFilter {
                message_id: "draftbuilder-file-pat".into(),
                extensions: vec!["pat".into()],
            }],
            default_name: None,
        },
    );
    builder.path_dialog(
        draftbuilder_commands::interaction::LOAD,
        PathDialog {
            mode: PathMode::Open,
            title: "db-routine-load-label".into(),
            filters: vec![PathFilter {
                message_id: "draftbuilder-file-lsp".into(),
                extensions: vec!["lsp".into()],
            }],
            default_name: None,
        },
    );
    for (command, title) in [
        (
            draftbuilder_commands::compare::COMPARE,
            "db-cmd-compare-label",
        ),
        (
            draftbuilder_commands::block::INSERT_FILE,
            "db-cmd-block-insert-file-label",
        ),
        (
            draftbuilder_commands::block::ATTACH,
            "db-cmd-xref-attach-label",
        ),
        (
            draftbuilder_commands::block::MANAGE,
            "db-cmd-xref-manage-label",
        ),
    ] {
        builder.path_dialog(
            command,
            PathDialog {
                mode: PathMode::Open,
                title: title.into(),
                filters: vec![PathFilter {
                    message_id: "draftbuilder-file-drawing".into(),
                    extensions: vec!["dxf".into(), "dwg".into()],
                }],
                default_name: None,
            },
        );
    }
    builder.path_dialog(
        draftbuilder_commands::image::ATTACH,
        PathDialog {
            mode: PathMode::Open,
            title: "db-cmd-image-attach-label".into(),
            filters: vec![PathFilter {
                message_id: "draftbuilder-file-image".into(),
                extensions: ["png", "jpg", "jpeg", "tif", "tiff", "bmp"]
                    .map(String::from)
                    .to_vec(),
            }],
            default_name: None,
        },
    );
    builder.path_dialog(
        draftbuilder_commands::block::WRITE,
        PathDialog {
            mode: PathMode::Save,
            title: "db-cmd-block-write-label".into(),
            filters: vec![PathFilter {
                message_id: "draftbuilder-file-dxf-write".into(),
                extensions: vec!["dxf".into()],
            }],
            default_name: Some("block.dxf".into()),
        },
    );
}

/// The message catalogs the application formats with, for the requested languages: the shell's
/// ([`arc_app::locale::shell_catalogs`]) with the application's and the crates'
/// messages appended.
///
/// # Errors
/// `app.locale.catalog_invalid` when a catalog does not parse.
pub fn localizer(requested: &[String]) -> Result<arc_app::locale::Localizer> {
    let mut catalogs = arc_app::locale::shell_catalogs()?;
    let english = [
        include_str!("../../../locales/en-US/draftbuilder.ftl"),
        include_str!("../../../locales/en-US/draftbuilder-commands.ftl"),
        include_str!("../../../locales/en-US/draftbuilder-io.ftl"),
        include_str!("../../../locales/en-US/draftbuilder-ui.ftl"),
    ]
    .concat();
    catalogs.append("en-US", &english)?;
    let turkish = [
        include_str!("../../../locales/tr-TR/draftbuilder.ftl"),
        include_str!("../../../locales/tr-TR/draftbuilder-commands.ftl"),
        include_str!("../../../locales/tr-TR/draftbuilder-io.ftl"),
        include_str!("../../../locales/tr-TR/draftbuilder-ui.ftl"),
    ]
    .concat();
    catalogs.append("tr-TR", &turkish)?;
    arc_app::locale::Localizer::new(catalogs, requested)
}

/// The window title.
#[must_use]
pub fn title(localizer: &arc_app::locale::Localizer) -> String {
    localizer.format(TITLE.message_id, &[]).text
}

/// The error of a start-up step, for the report on standard error.
#[must_use]
pub fn describe(error: &Error, localizer: Option<&arc_app::locale::Localizer>) -> String {
    match localizer {
        Some(l) => format!("{}: {}", error.code(), l.format_error(error).text),
        None => error.code().to_owned(),
    }
}
