//! What an assistant reads of the commands: names and descriptions in words, in a short tool list.

#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

mod common;

use std::io::Write;
use std::process::{Command, Stdio};

use common::Harness;
use serde_json::{Value, json};

/// The answers of `draftbuilder-cli mcp` on a new package to `requests`, after the greeting.
fn answers(requests: &[Value]) -> Vec<Value> {
    let h = Harness::new();
    let mut cli = Command::new(env!("CARGO_BIN_EXE_draftbuilder-cli"))
        .arg("mcp")
        .arg(h.path("a.draftb"))
        .args(["--create", "--allow-edit", "--write-root"])
        .arg(&h.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let hello = json!({
        "jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}},
    });
    {
        let mut input = cli.stdin.take().unwrap();
        for request in std::iter::once(&hello).chain(requests) {
            writeln!(input, "{request}").unwrap();
        }
    }
    let output = cli.wait_with_output().unwrap();
    let lines = output.stdout.split(|b| *b == b'\n');
    lines
        .filter(|l| !l.is_empty())
        .skip(1)
        .map(|l| serde_json::from_slice(l).unwrap())
        .collect()
}

fn call(id: u32, tool: &str, arguments: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": arguments}})
}

fn content(answer: &Value) -> Value {
    serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn every_command_has_a_name_and_a_description_in_words() {
    let circle = "draftbuilder.draw.circle";
    let answers = answers(&[
        call(1, "list_commands", &json!({})),
        call(2, "describe_command", &json!({"command": circle})),
    ]);
    let listed = content(&answers[0]);
    let commands = listed["commands"].as_array().unwrap();
    assert!(commands.iter().any(|c| c["id"] == circle));
    let described = content(&answers[1]);
    for command in commands.iter().chain([&described]) {
        for key in ["label", "description"] {
            let text = command[key].as_str().unwrap();
            assert!(
                !text.starts_with("db-cmd-"),
                "{} {key}: {text}",
                command["id"]
            );
        }
    }
}

#[test]
fn the_tool_list_stays_short() {
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}});
    let text = answers(&[list])[0].to_string();
    assert!(text.len() < 8_000, "{} bytes", text.len());
}
