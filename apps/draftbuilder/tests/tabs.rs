//! The layout tabs in the window: a tab for the model space and each layout, a name for every
//! control, and a click that makes the space current.

#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_app::application::{AppConfig, Application};
use arc_app::recent::RecentFiles;
use arc_app::shell::{FrameInput, Shell};
use arc_base::{IdGenerator, Limits};
use arc_command::{FixedClock, Invocation, Permission, Session, Surface};
use arc_doc::package::LockOwner;
use arc_ui::egui::{self, accesskit};
use serde_json::json;

fn frame(
    shell: &mut Shell,
    app: &mut Application,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> Vec<accesskit::Node> {
    let size = egui::vec2(1200.0, 800.0);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let localize = draftbuilder::localizer(&[]).unwrap();
    let input = FrameInput {
        raw: egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        },
        time: 1.0,
        localize: &localize,
        language: "en",
        textures: &BTreeMap::new(),
        menu_intents: Vec::new(),
        native_menu: true,
    };
    let mut full = shell.frame(app, ctx, input).full;
    full.textures_delta.clear();
    let nodes = full.platform_output.accesskit_update.unwrap().nodes;
    nodes.into_iter().map(|(_, node)| node).collect()
}

/// The buttons named `name` that stand below the drawing; the outliner beside it lists the spaces too.
fn tab<'a>(nodes: &'a [accesskit::Node], name: &str) -> Option<&'a accesskit::Node> {
    let mut found = nodes.iter().filter(|n| n.label() == Some(name));
    found.find(|n| {
        let left = n.bounds().is_some_and(|b| b.x1 < 600.0);
        n.role() == accesskit::Role::Button && left
    })
}

#[test]
fn a_click_on_a_tab_makes_the_space_current() {
    let dir = std::env::temp_dir().join(format!("draftbuilder-tabs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let owner = LockOwner {
        user: "test".into(),
        host: "test".into(),
        application: "draftbuilder tests".into(),
        time_unix_ms: 0,
    };
    let product = draftbuilder::product(Arc::new(FixedClock(0)), owner).unwrap();
    let mut seed = 0_u64;
    let config = AppConfig {
        data_dir: dir.clone(),
        limits: Limits::DEFAULT,
        id_generators: Box::new(move || {
            seed += 1;
            IdGenerator::seeded(seed)
        }),
        recent: RecentFiles::new(4),
    };
    let mut app = Application::new(product, config);
    let id = app.new_document().unwrap();
    let mut shell = Shell::new(&app, draftbuilder::config(1).unwrap(), None);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let nodes = frame(&mut shell, &mut app, &ctx, Vec::new());
    assert!(tab(&nodes, "Model").is_none(), "no strip without a layout");

    let session = Session::new(Surface::Automation, [Permission::Edit, Permission::Read]);
    let make = json!({"operation": {"action": "new", "name": "Ground floor"}});
    let make = Invocation::new("draftbuilder.layout.edit", make);
    app.invoke(id, &session, make).unwrap();
    let nodes = frame(&mut shell, &mut app, &ctx, Vec::new());
    let unnamed = nodes
        .iter()
        .filter(|n| n.role() == accesskit::Role::Button && n.label().is_none_or(str::is_empty));
    assert_eq!(unnamed.count(), 0, "every button has a name");

    for (name, expected) in [("Ground floor", Some("Ground floor")), ("Model", None)] {
        let nodes = frame(&mut shell, &mut app, &ctx, Vec::new());
        let bounds = tab(&nodes, name).unwrap().bounds().unwrap();
        #[allow(clippy::cast_possible_truncation, reason = "a screen position")]
        let pos = egui::pos2(
            f64::midpoint(bounds.x0, bounds.x1) as f32,
            f64::midpoint(bounds.y0, bounds.y1) as f32,
        );
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let events = vec![egui::Event::PointerMoved(pos), button(true), button(false)];
        frame(&mut shell, &mut app, &ctx, events);
        let snapshot = app.tab(id).unwrap().document().snapshot();
        let current = draftbuilder_commands::layout::current_name(&snapshot);
        assert_eq!(current.as_deref(), expected);
    }
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
