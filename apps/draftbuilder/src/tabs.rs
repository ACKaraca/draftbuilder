//! The command tabs of the DraftBuilder window, the quick access buttons and their icons. A button submits the
//! typed name of a command, as if the user typed it.

use arc_app::shell::{ButtonSize, CommandGroup, CommandTab, ToolItem};

use crate::chrome::{self, Label};

fn button(label: Label, line: &str, icon: &str, size: ButtonSize) -> ToolItem {
    ToolItem::IconButton {
        label: label.message_id.to_owned(),
        hint: None,
        line: line.to_owned(),
        icon: icon.to_owned(),
        size,
    }
}

fn group(label: Label, items: Vec<ToolItem>) -> CommandGroup {
    CommandGroup {
        label: label.message_id.to_owned(),
        items,
    }
}

fn tab(label: Label, groups: Vec<CommandGroup>) -> CommandTab {
    CommandTab {
        label: label.message_id.to_owned(),
        groups,
        context: None,
    }
}

#[allow(clippy::too_many_lines, reason = "one row for each button")]
fn home() -> CommandTab {
    tab(
        Label {
            message_id: "draftbuilder-tab-home",
        },
        vec![
            group(
                Label {
                    message_id: "draftbuilder-group-draw",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-line",
                        },
                        "LINE",
                        "line",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-polyline",
                        },
                        "PLINE",
                        "polyline",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-circle",
                        },
                        "CIRCLE",
                        "circle",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-arc",
                        },
                        "ARC",
                        "arc",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-rectangle",
                        },
                        "RECTANG",
                        "rectangle",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-polygon",
                        },
                        "POLYGON",
                        "polygon",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-ellipse",
                        },
                        "ELLIPSE",
                        "ellipse",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-spline",
                        },
                        "SPLINE",
                        "spline",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-boundary",
                        },
                        "BOUNDARY",
                        "boundary",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-hatch",
                        },
                        "HATCH",
                        "hatch",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-point",
                        },
                        "POINT",
                        "point",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-modify",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-move",
                        },
                        "MOVE",
                        "move",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-copy",
                        },
                        "COPY",
                        "copy",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-erase",
                        },
                        "ERASE",
                        "erase",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-rotate",
                        },
                        "ROTATE",
                        "rotate",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-mirror",
                        },
                        "MIRROR",
                        "mirror",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-scale",
                        },
                        "SCALE",
                        "scale",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-stretch",
                        },
                        "STRETCH",
                        "stretch",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-trim",
                        },
                        "TRIM",
                        "trim",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-extend",
                        },
                        "EXTEND",
                        "extend",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-offset",
                        },
                        "OFFSET",
                        "offset",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-fillet",
                        },
                        "FILLET",
                        "fillet",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-chamfer",
                        },
                        "CHAMFER",
                        "chamfer",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-array",
                        },
                        "ARRAYRECT",
                        "array",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-break",
                        },
                        "BREAK",
                        "break",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-join",
                        },
                        "JOIN",
                        "join",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-explode",
                        },
                        "EXPLODE",
                        "explode",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-layers",
                },
                vec![
                    chrome::layers(),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-layer-new",
                        },
                        "LAYER",
                        "layer-new",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-layer-isolate",
                        },
                        "LAYISO",
                        "layer-isolate",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-layer-restore",
                        },
                        "LAYUNISO",
                        "layer-restore",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-layer-freeze",
                        },
                        "LAYFRZ",
                        "layer-freeze",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-layer-match",
                        },
                        "LAYMCH",
                        "layer-match",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-block",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-block-insert",
                        },
                        "INSERT",
                        "block-insert",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-block-create",
                        },
                        "BLOCK",
                        "block-create",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-view",
                },
                vec![ToolItem::ZoomExtentsIcon {
                    label: Label {
                        message_id: "draftbuilder-tool-zoom-extents",
                    }
                    .message_id
                    .into(),
                    hint: None,
                    icon: "zoom-extents".into(),
                    size: ButtonSize::Large,
                }],
            ),
        ],
    )
}

/// The commands that bring a file into the drawing or write one.
fn files() -> CommandGroup {
    group(
        Label {
            message_id: "draftbuilder-group-files",
        },
        vec![
            button(
                Label {
                    message_id: "draftbuilder-tool-insert-file",
                },
                "INSERTFILE",
                "insert-file",
                ButtonSize::Large,
            ),
            button(
                Label {
                    message_id: "draftbuilder-tool-write-block",
                },
                "WBLOCK",
                "write-block",
                ButtonSize::Small,
            ),
            button(
                Label {
                    message_id: "draftbuilder-tool-attach",
                },
                "XATTACH",
                "attach",
                ButtonSize::Large,
            ),
            button(
                Label {
                    message_id: "draftbuilder-tool-xref",
                },
                "XREF",
                "references",
                ButtonSize::Small,
            ),
            button(
                Label {
                    message_id: "draftbuilder-tool-image",
                },
                "IMAGEATTACH",
                "image",
                ButtonSize::Large,
            ),
            button(
                Label {
                    message_id: "draftbuilder-tool-image-clip",
                },
                "IMAGECLIP",
                "image-clip",
                ButtonSize::Small,
            ),
            button(
                Label {
                    message_id: "draftbuilder-tool-image-adjust",
                },
                "IMAGEADJUST",
                "image-adjust",
                ButtonSize::Small,
            ),
        ],
    )
}

fn insert() -> CommandTab {
    tab(
        Label {
            message_id: "draftbuilder-tab-insert",
        },
        vec![
            group(
                Label {
                    message_id: "draftbuilder-group-block",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-block-insert",
                        },
                        "INSERT",
                        "block-insert",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-block-create",
                        },
                        "BLOCK",
                        "block-create",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-attribute-define",
                        },
                        "ATTDEF",
                        "attribute-define",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-attribute-edit",
                        },
                        "ATTEDIT",
                        "attribute-edit",
                        ButtonSize::Small,
                    ),
                ],
            ),
            files(),
            group(
                Label {
                    message_id: "draftbuilder-group-clipboard",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-paste",
                        },
                        "PASTECLIP",
                        "paste",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-clip-copy",
                        },
                        "COPYCLIP",
                        "clip-copy",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-cut",
                        },
                        "CUTCLIP",
                        "cut",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-paste-block",
                        },
                        "PASTEBLOCK",
                        "paste-block",
                        ButtonSize::Small,
                    ),
                ],
            ),
        ],
    )
}

#[allow(clippy::too_many_lines, reason = "one row for each button")]
fn annotate() -> CommandTab {
    tab(
        Label {
            message_id: "draftbuilder-tab-annotate",
        },
        vec![
            group(
                Label {
                    message_id: "draftbuilder-group-text",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-mtext",
                        },
                        "MTEXT",
                        "mtext",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-text",
                        },
                        "TEXT",
                        "text",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-text-edit",
                        },
                        "TEXTEDIT",
                        "text-edit",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-text-style",
                        },
                        "STYLE",
                        "text-style",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-find",
                        },
                        "FIND",
                        "find",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-dimensions",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-linear",
                        },
                        "DIMLINEAR",
                        "dim-linear",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-aligned",
                        },
                        "DIMALIGNED",
                        "dim-aligned",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-angular",
                        },
                        "DIMANGULAR",
                        "dim-angular",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-radius",
                        },
                        "DIMRADIUS",
                        "dim-radius",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-diameter",
                        },
                        "DIMDIAMETER",
                        "dim-diameter",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-ordinate",
                        },
                        "DIMORDINATE",
                        "dim-ordinate",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-arc",
                        },
                        "DIMARC",
                        "dim-arc",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-baseline",
                        },
                        "DIMBASELINE",
                        "dim-baseline",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-continue",
                        },
                        "DIMCONTINUE",
                        "dim-continue",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dim-style",
                        },
                        "DIMSTYLE",
                        "dim-style",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-leaders",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-mleader",
                        },
                        "MLEADER",
                        "mleader",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-mleader-edit",
                        },
                        "MLEADEREDIT",
                        "mleader-edit",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-mleader-style",
                        },
                        "MLEADERSTYLE",
                        "mleader-style",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-tables",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-table",
                        },
                        "TABLE",
                        "table",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-table-edit",
                        },
                        "TABLEDIT",
                        "table-edit",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-table-modify",
                        },
                        "TABLEMODIFY",
                        "table-modify",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-table-style",
                        },
                        "TABLESTYLE",
                        "table-style",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-markup",
                },
                vec![button(
                    Label {
                        message_id: "draftbuilder-tool-revcloud",
                    },
                    "REVCLOUD",
                    "revcloud",
                    ButtonSize::Large,
                )],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-annotation-scale",
                },
                vec![button(
                    Label {
                        message_id: "draftbuilder-tool-object-scale",
                    },
                    "OBJECTSCALE",
                    "object-scale",
                    ButtonSize::Large,
                )],
            ),
        ],
    )
}

#[expect(clippy::too_many_lines, reason = "one entry for each button")]
fn output() -> CommandTab {
    tab(
        Label {
            message_id: "draftbuilder-tab-output",
        },
        vec![
            group(
                Label {
                    message_id: "draftbuilder-group-layout",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-layout",
                        },
                        "LAYOUT",
                        "layout",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-viewport",
                        },
                        "MVIEW",
                        "viewport",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-page-setup",
                        },
                        "PAGESETUP",
                        "page-setup",
                        ButtonSize::Small,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-output",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-plot",
                        },
                        "PLOT",
                        "plot",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-preview",
                        },
                        "PREVIEW",
                        "preview",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-publish",
                        },
                        "PUBLISH",
                        "publish",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-dwg",
                        },
                        "DWGOUT",
                        "dwg-copy",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-sheet-set",
                        },
                        "SHEETSET",
                        "sheet-set",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-plot-style",
                        },
                        "PLOTSTYLE",
                        "plot-style",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-sheet-set-new",
                        },
                        "NEWSHEETSET",
                        "sheet-set-new",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-sheet-list",
                        },
                        "SHEETLIST",
                        "sheet-list",
                        ButtonSize::Small,
                    ),
                ],
            ),
        ],
    )
}

#[expect(clippy::too_many_lines, reason = "one entry for each button")]
fn tools() -> CommandTab {
    tab(
        Label {
            message_id: "draftbuilder-tab-tools",
        },
        vec![
            group(
                Label {
                    message_id: "draftbuilder-group-inquiry",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-distance",
                        },
                        "DIST",
                        "distance",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-area",
                        },
                        "AREA",
                        "area",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-locate",
                        },
                        "ID",
                        "locate",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-list",
                        },
                        "LIST",
                        "list",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-compare",
                        },
                        "COMPARE",
                        "compare",
                        ButtonSize::Large,
                    ),
                ],
            ),
            group(
                Label {
                    message_id: "draftbuilder-group-drawing",
                },
                vec![
                    button(
                        Label {
                            message_id: "draftbuilder-tool-routine-load",
                        },
                        draftbuilder_commands::interaction::LOAD_WORD,
                        "routine-load",
                        ButtonSize::Large,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-units",
                        },
                        "UNITS",
                        "units",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-audit",
                        },
                        "AUDIT",
                        "audit",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-purge",
                        },
                        "PURGE",
                        "purge",
                        ButtonSize::Small,
                    ),
                    button(
                        Label {
                            message_id: "draftbuilder-tool-overkill",
                        },
                        "OVERKILL",
                        "overkill",
                        ButtonSize::Small,
                    ),
                ],
            ),
        ],
    )
}

/// The command tabs, left to right.
#[must_use]
pub fn command_tabs() -> Vec<CommandTab> {
    vec![home(), insert(), annotate(), output(), tools()]
}

/// The buttons beside the menus.
#[must_use]
pub fn quick_access() -> Vec<ToolItem> {
    vec![
        button(
            Label {
                message_id: "draftbuilder-tool-undo",
            },
            "UNDO",
            "undo",
            ButtonSize::Small,
        ),
        button(
            Label {
                message_id: "draftbuilder-tool-redo",
            },
            "REDO",
            "redo",
            ButtonSize::Small,
        ),
    ]
}

/// The icons of the tabs: name and SVG source.
#[must_use]
#[expect(clippy::too_many_lines, reason = "one entry for each icon")]
pub fn icons() -> Vec<(String, String)> {
    macro_rules! icons {
        ($($name:literal),* $(,)?) => {
            vec![$(($name.to_owned(), include_str!(concat!("../icons/", $name, ".svg")).to_owned())),*]
        };
    }
    icons![
        "line",
        "polyline",
        "circle",
        "arc",
        "rectangle",
        "polygon",
        "ellipse",
        "spline",
        "hatch",
        "boundary",
        "preview",
        "point",
        "revcloud",
        "move",
        "copy",
        "erase",
        "rotate",
        "mirror",
        "scale",
        "stretch",
        "trim",
        "extend",
        "offset",
        "fillet",
        "chamfer",
        "array",
        "break",
        "join",
        "explode",
        "layer-new",
        "layer-isolate",
        "layer-restore",
        "layer-freeze",
        "layer-match",
        "block-insert",
        "block-create",
        "insert-file",
        "write-block",
        "attach",
        "references",
        "image",
        "image-clip",
        "image-adjust",
        "attribute-define",
        "attribute-edit",
        "paste",
        "clip-copy",
        "cut",
        "paste-block",
        "zoom-extents",
        "mtext",
        "text",
        "text-edit",
        "text-style",
        "find",
        "dim-linear",
        "dim-aligned",
        "dim-angular",
        "dim-radius",
        "dim-diameter",
        "dim-ordinate",
        "dim-arc",
        "mleader",
        "mleader-edit",
        "mleader-style",
        "table",
        "table-edit",
        "table-modify",
        "table-style",
        "dim-baseline",
        "dim-continue",
        "dim-style",
        "object-scale",
        "layout",
        "viewport",
        "page-setup",
        "plot",
        "plot-style",
        "publish",
        "dwg-copy",
        "sheet-set",
        "sheet-set-new",
        "sheet-list",
        "distance",
        "area",
        "locate",
        "list",
        "compare",
        "routine-load",
        "units",
        "audit",
        "purge",
        "overkill",
        "undo",
        "redo"
    ]
}
