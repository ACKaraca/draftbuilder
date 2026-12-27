//! The lines the history shows for what a command found: the inquiry commands, FIND and COMPARE. Each line is a
//! message with the display forms of the command's result, so the window and a script read one value.

use serde_json::Value;

use super::{HistoryLine, LineRole};
use crate::error::Message;

/// The most objects LIST writes to the history; the rest is counted.
const MAX_LISTED: usize = 20;

const DISTANCE: Message = Message {
    message_id: "db-report-distance",
};
const POINT: Message = Message {
    message_id: "db-report-point",
};
const AREA: Message = Message {
    message_id: "db-report-area",
};
const LENGTH: Message = Message {
    message_id: "db-report-length",
};
const OBJECT: Message = Message {
    message_id: "db-report-object",
};
const OBJECT_LENGTH: Message = Message {
    message_id: "db-report-object-length",
};
const MORE: Message = Message {
    message_id: "db-report-more",
};
const CENTROID: Message = Message {
    message_id: "db-report-centroid",
};
const FOUND: Message = Message {
    message_id: "db-report-found",
};
const REPLACED: Message = Message {
    message_id: "db-report-replaced",
};

const INSERTED: Message = Message {
    message_id: "db-report-block-inserted",
};
const KEPT: Message = Message {
    message_id: "db-report-block-kept",
};
/// The most references XREF writes to the history.
const MAX_REFERENCES: usize = 200;
const REFERENCES_NONE: Message = Message {
    message_id: "db-report-xref-none",
};
const REFERENCE_LOADED: Message = Message {
    message_id: "db-report-xref-loaded",
};
const REFERENCE_CHANGED: Message = Message {
    message_id: "db-report-xref-changed",
};
const REFERENCE_UNLOADED: Message = Message {
    message_id: "db-report-xref-unloaded",
};
const REFERENCE_NOT_FOUND: Message = Message {
    message_id: "db-report-xref-not-found",
};
const REFERENCE_UNREADABLE: Message = Message {
    message_id: "db-report-xref-unreadable",
};
const WRITTEN: Message = Message {
    message_id: "db-report-block-written",
};

const DWG_WRITTEN: Message = Message {
    message_id: "db-report-dwg-written",
};
const DWG_COMPLETE: Message = Message {
    message_id: "db-report-dwg-complete",
};
const DWG_MISSING: Message = Message {
    message_id: "db-report-dwg-missing",
};
const DWG_CURVES: Message = Message {
    message_id: "db-report-dwg-curves",
};
const DWG_CHANGED: Message = Message {
    message_id: "db-report-dwg-changed",
};
const COMPARED: Message = Message {
    message_id: "db-report-compared",
};
const ADDED: Message = Message {
    message_id: "db-report-compare-added",
};
const REMOVED: Message = Message {
    message_id: "db-report-compare-removed",
};
const MODIFIED: Message = Message {
    message_id: "db-report-compare-modified",
};

const PUBLISHED: Message = Message {
    message_id: "db-report-published",
};
const NOT_PUBLISHED: Message = Message {
    message_id: "db-report-not-published",
};
const PUBLISHED_WITHOUT: Message = Message {
    message_id: "db-report-published-without",
};
const SHEET_SET: Message = Message {
    message_id: "db-report-sheet-set",
};
const SHEETS_MISSING: Message = Message {
    message_id: "db-report-sheets-missing",
};

fn line(message: Message, args: Vec<(&'static str, String)>) -> HistoryLine {
    HistoryLine {
        role: LineRole::Report,
        text: message.message_id.to_owned(),
        args,
    }
}

/// The value at `path` as text; empty when it is not there.
fn at(value: &Value, path: &str) -> String {
    match value.pointer(path) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn count(value: &Value, path: &str) -> usize {
    value
        .pointer(path)
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// The line of one object of LIST.
fn object(item: &Value) -> HistoryLine {
    let key = at(item, "/kind");
    let kind = key.rsplit('.').next().unwrap_or_default().to_owned();
    let mut args = vec![("kind", kind), ("layer", at(item, "/layer"))];
    let length = at(item, "/length_text");
    if length.is_empty() {
        return line(OBJECT, args);
    }
    args.push(("length", length));
    line(OBJECT_LENGTH, args)
}

/// The line of one external reference.
fn reference(item: &Value) -> HistoryLine {
    let message = match at(item, "/status").as_str() {
        "loaded" => REFERENCE_LOADED,
        "changed" => REFERENCE_CHANGED,
        "unloaded" => REFERENCE_UNLOADED,
        "not_found" => REFERENCE_NOT_FOUND,
        _ => REFERENCE_UNREADABLE,
    };
    line(
        message,
        vec![("name", at(item, "/name")), ("path", at(item, "/path"))],
    )
}

/// The line with the names for which the definition of the drawing holds.
fn kept(value: &Value) -> Option<HistoryLine> {
    let kept = value.get("kept").and_then(Value::as_array)?;
    let kept: Vec<&str> = kept.iter().filter_map(Value::as_str).collect();
    (!kept.is_empty()).then(|| line(KEPT, vec![("names", kept.join(", "))]))
}

/// One line per reference of the drawing.
fn references(value: &Value) -> Vec<HistoryLine> {
    let references = value.get("references").and_then(Value::as_array);
    let mut out: Vec<HistoryLine> = references
        .into_iter()
        .flatten()
        .take(MAX_REFERENCES)
        .map(reference)
        .collect();
    if out.is_empty() {
        out.push(line(REFERENCES_NONE, Vec::new()));
    }
    out.extend(kept(value));
    out
}

/// The first differences of a comparison, then its counts, which stay in view.
fn compared(value: &Value) -> Vec<HistoryLine> {
    let counts = ["added", "removed", "modified", "same"];
    let mut args = vec![("path", at(value, "/path"))];
    args.extend(counts.map(|key| (key, at(value, &format!("/{key}")))));
    let mut out = Vec::new();
    let differences = value.get("differences").and_then(Value::as_array);
    out.extend(differences.into_iter().flatten().take(MAX_LISTED).map(|d| {
        let mut args = vec![("kind", at(d, "/kind")), ("layer", at(d, "/layer"))];
        let message = match at(d, "/class").as_str() {
            "added" => ADDED,
            "removed" => REMOVED,
            _ => {
                let changes = d.get("changes").and_then(Value::as_array);
                let names = changes.into_iter().flatten().map(|c| at(c, "/property"));
                args.push(("properties", names.collect::<Vec<_>>().join(", ")));
                MODIFIED
            }
        };
        line(message, args)
    }));
    let all: usize = ["/added", "/removed", "/modified"]
        .iter()
        .filter_map(|path| value.pointer(path)?.as_u64())
        .filter_map(|count| usize::try_from(count).ok())
        .sum();
    if all > MAX_LISTED {
        out.push(line(MORE, vec![("count", (all - MAX_LISTED).to_string())]));
    }
    out.push(line(COMPARED, args));
    out
}

/// The lines of a DWG copy: what it lacks, what changed, and the file.
fn dwg(value: &Value) -> Vec<HistoryLine> {
    let of = |message, path| {
        let items = value.pointer(path).and_then(Value::as_array);
        items.into_iter().flatten().map(move |item| {
            let args = vec![("type", at(item, "/kind")), ("count", at(item, "/count"))];
            line(message, args)
        })
    };
    let mut out: Vec<_> = of(DWG_MISSING, "/missing")
        .chain(of(DWG_CHANGED, "/changed"))
        .collect();
    if out.is_empty() {
        out.push(line(DWG_COMPLETE, Vec::new()));
    }
    let curves = at(value, "/curves_without_fit_points");
    if curves != "0" {
        out.push(line(DWG_CURVES, vec![("count", curves)]));
    }
    let args = ["path", "entities", "version"].map(|key| (key, at(value, &format!("/{key}"))));
    out.push(line(DWG_WRITTEN, args.to_vec()));
    out
}

/// The lines of the drawings and layouts that could not be read.
fn failed(value: &Value) -> Vec<HistoryLine> {
    let failed = value.get("failed").and_then(Value::as_array);
    let failed = failed.into_iter().flatten().map(|sheet| {
        let names = ["/drawing", "/layout"].map(|path| at(sheet, path));
        let name = names.join(" ").trim_end().to_owned();
        line(
            NOT_PUBLISHED,
            vec![("name", name), ("code", at(sheet, "/code"))],
        )
    });
    failed.take(MAX_LISTED).collect()
}

fn sheet_set(value: &Value) -> Vec<HistoryLine> {
    let mut out = failed(value);
    let missing = count(value, "/missing");
    if missing > 0 {
        out.push(line(SHEETS_MISSING, vec![("count", missing.to_string())]));
    }
    let sheets = count(value, "/set/sheets").to_string();
    let args = vec![("path", at(value, "/path")), ("sheets", sheets)];
    out.push(line(SHEET_SET, args));
    out
}

fn published(value: &Value) -> Vec<HistoryLine> {
    let mut out = failed(value);
    if at(value, "/references_missing") != "0" {
        let count = at(value, "/references_missing");
        out.push(line(PUBLISHED_WITHOUT, vec![("count", count)]));
    }
    let pages = count(value, "/sheets").to_string();
    out.push(line(
        PUBLISHED,
        vec![("path", at(value, "/path")), ("pages", pages)],
    ));
    out
}

/// The lines that tell the result `value` of `command`; none for a command that only changes the
/// drawing.
pub(super) fn lines(command: &str, value: &Value) -> Vec<HistoryLine> {
    let area = || {
        line(
            AREA,
            vec![
                ("area", at(value, "/texts/area")),
                ("perimeter", at(value, "/texts/perimeter")),
            ],
        )
    };
    match command {
        "draftbuilder.inquiry.distance" => vec![line(
            DISTANCE,
            vec![
                ("distance", at(value, "/texts/distance")),
                ("x", at(value, "/texts/delta_x")),
                ("y", at(value, "/texts/delta_y")),
                ("angle", at(value, "/texts/angle")),
            ],
        )],
        "draftbuilder.inquiry.id" => vec![line(
            POINT,
            vec![("x", at(value, "/x")), ("y", at(value, "/y"))],
        )],
        "draftbuilder.inquiry.area" => vec![area()],
        "draftbuilder.inquiry.length" => {
            vec![line(LENGTH, vec![("length", at(value, "/total_text"))])]
        }
        "draftbuilder.inquiry.list" => {
            let items = value.get("items").and_then(Value::as_array);
            let mut out: Vec<HistoryLine> = items
                .into_iter()
                .flatten()
                .take(MAX_LISTED)
                .map(object)
                .collect();
            let more = count(value, "/items").saturating_sub(MAX_LISTED);
            if more > 0 {
                out.push(line(MORE, vec![("count", more.to_string())]));
            }
            out
        }
        "draftbuilder.inquiry.mass" => vec![
            area(),
            line(
                CENTROID,
                vec![
                    ("x", at(value, "/texts/centroid_x")),
                    ("y", at(value, "/texts/centroid_y")),
                ],
            ),
        ],
        "draftbuilder.text.find" => {
            let mut out = vec![line(
                FOUND,
                vec![
                    ("found", at(value, "/found")),
                    ("objects", count(value, "/objects").to_string()),
                ],
            )];
            let kept = count(value, "/kept");
            if at(value, "/replaced") != "0" || kept > 0 {
                out.push(line(
                    REPLACED,
                    vec![
                        ("replaced", at(value, "/replaced")),
                        ("kept", kept.to_string()),
                    ],
                ));
            }
            out
        }
        crate::block::INSERT_FILE => {
            let mut out = vec![line(
                INSERTED,
                vec![
                    ("name", at(value, "/name")),
                    ("objects", at(value, "/objects")),
                ],
            )];
            out.extend(kept(value));
            out
        }
        crate::block::MANAGE => references(value),
        crate::compare::COMPARE => compared(value),
        crate::dwg::EXPORT => dwg(value),
        crate::publish::PUBLISH => published(value),
        crate::sheet_set::CREATE | crate::sheet_set::OPEN => sheet_set(value),
        crate::sheet_set::EDIT => failed(value),
        crate::block::WRITE => vec![line(
            WRITTEN,
            vec![
                ("path", at(value, "/path")),
                ("entities", at(value, "/entities")),
            ],
        )],
        _ => Vec::new(),
    }
}
