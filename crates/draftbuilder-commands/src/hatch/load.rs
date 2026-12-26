//! HATCHLOAD (`draftbuilder.hatch.load_patterns`): takes the patterns of a PAT file into the drawing.
//!
//! A PAT file is text. A pattern starts with a line `*name, description`; each line after it is a
//! family of parallel lines, numbers separated by commas: the angle in degrees, the x and y of a point
//! on the first line, the shift of the next line along the direction and its distance across, then the
//! dashes (positive drawn, negative a gap, zero a dot). A semicolon starts a comment.

use std::io::Read;
use std::path::Path;

use arc_base::math::Point2;
use arc_base::{Error, Result};
use arc_command::{CommandSpec, Context, Permission, Prompt, PromptInput, PromptState, Step};
use arc_draft::hatch::HATCH_PATTERN;
use arc_draft::hatch_pattern::{
    HatchPattern, MAX_FILE_BYTES, MAX_LINES, MAX_PATTERNS, MAX_TEXT_BYTES, PatternLine,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{add_pattern, spec};
use crate::draw::create::{accept_all, done, machine};
use crate::error::{Message, codes};
use crate::text::{style_named, text};

/// Parameters of `draftbuilder.hatch.load_patterns`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoadPatternsParams {
    /// The PAT file, inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
}

/// The result of `draftbuilder.hatch.load_patterns`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoadPatternsResult {
    /// The names of the patterns added.
    pub added: Vec<String>,
    /// The names the drawing had already; its patterns are not changed.
    pub kept: Vec<String>,
}

const LABEL: Message = Message {
    message_id: "db-cmd-hatch-load-label",
};
const DESCRIPTION: Message = Message {
    message_id: "db-cmd-hatch-load-description",
};
/// The identifier of the command HATCHLOAD runs.
pub const LOAD_PATTERNS: &str = "draftbuilder.hatch.load_patterns";
const PATH: Message = Message {
    message_id: "db-cmd-hatch-load-path",
};

/// The patterns of the text of a PAT file.
fn parse(text: &str) -> Result<Vec<HatchPattern>> {
    let mut patterns: Vec<HatchPattern> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let refuse =
            || Error::new(codes::PATTERN_FILE_INVALID).with_detail("line", (index + 1).to_string());
        let line = line.split(';').next().unwrap_or_default();
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        if let Some(head) = line.strip_prefix('*') {
            let (name, description) = head.split_once(',').unwrap_or((head, ""));
            let (name, description) = (name.trim(), description.trim());
            if name.is_empty() || name.len() > 255 || patterns.len() == MAX_PATTERNS {
                return Err(refuse());
            }
            patterns.push(HatchPattern {
                name: name.to_owned(),
                description: Some(description.to_owned())
                    .filter(|d| !d.is_empty() && d.len() <= MAX_TEXT_BYTES),
                lines: Vec::new(),
            });
            continue;
        }
        let numbers: Option<Vec<f64>> = line
            .trim_end_matches(',')
            .split(',')
            .map(|n| n.trim().parse().ok())
            .collect();
        let numbers = numbers.ok_or_else(refuse)?;
        let [angle, x, y, shift, spacing, dashes @ ..] = numbers.as_slice() else {
            return Err(refuse());
        };
        let solid = dashes.iter().all(|d| *d == 0.0);
        let family = PatternLine {
            angle: angle % 360.0,
            origin: Point2::new(*x, *y),
            shift: *shift,
            spacing: *spacing,
            dashes: if solid { Vec::new() } else { dashes.to_vec() },
        };
        family.validate().map_err(|e| refuse().with_source(e))?;
        match patterns.last_mut() {
            Some(pattern) if pattern.lines.len() < MAX_LINES => pattern.lines.push(family),
            _ => return Err(refuse()),
        }
    }
    if patterns.is_empty() || patterns.iter().any(|p| p.lines.is_empty()) {
        return Err(Error::new(codes::PATTERN_FILE_INVALID));
    }
    Ok(patterns)
}

fn run(ctx: &mut Context<'_>, p: LoadPatternsParams) -> Result<LoadPatternsResult> {
    let mut bytes = Vec::new();
    ctx.open_read(Path::new(&p.path))?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Error::new(arc_command::error::codes::PATH_IO).with_source(e))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(
            Error::new(codes::LIMIT_EXCEEDED).with_detail("limit", MAX_FILE_BYTES.to_string())
        );
    }
    // An older file is in a code page: its numbers and names read the same, its accents may not.
    let mut result = LoadPatternsResult {
        added: Vec::new(),
        kept: Vec::new(),
    };
    for pattern in parse(&String::from_utf8_lossy(&bytes))? {
        if style_named(ctx.txn()?.snapshot(), HATCH_PATTERN, &pattern.name).is_some() {
            result.kept.push(pattern.name);
        } else {
            add_pattern(ctx, &pattern)?;
            result.added.push(pattern.name);
        }
    }
    Ok(result)
}

fn next(state: &PromptState<'_>) -> Result<Step> {
    match state.answer("path") {
        Some(PromptInput::Text(path)) => done(serde_json::json!({"path": path})),
        _ => Ok(Step::Ask(Prompt::new("path", PATH.message_id, text(1)))),
    }
}

/// The commands of the family.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec(LOAD_PATTERNS, LABEL, DESCRIPTION, run)
            .with_permissions([Permission::Edit, Permission::FileRead])
            .with_prompt(machine(next, accept_all)),
    ]
}
