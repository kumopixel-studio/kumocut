use std::io::Cursor;

use serde_json::{Value, json};
use tempfile::TempDir;

use kumocut_mcp::serve;

#[test]
fn mcp_initialize_list_and_tool_roundtrip() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("mcp_demo.timeline.json");

    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({
            "jsonrpc":"2.0",
            "id":3,
            "method":"tools/call",
            "params":{
                "name":"project_init",
                "arguments":{
                    "project": project_path.to_string_lossy(),
                    "name": "mcp_ep01",
                    "preset": "short-drama-9x16"
                }
            }
        }),
        json!({
            "jsonrpc":"2.0",
            "id":4,
            "method":"tools/call",
            "params":{
                "name":"timeline_inspect",
                "arguments":{
                    "project": project_path.to_string_lossy()
                }
            }
        }),
    ];

    let mut input = String::new();
    for r in requests {
        input.push_str(&serde_json::to_string(&r).unwrap());
        input.push('\n');
    }

    let mut output = Vec::new();
    serve(Cursor::new(input.as_bytes()), &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();

    // Notification produces no reply -> 4 responses total
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "kumocut");
    let tools = lines[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 18);
    assert_eq!(lines[2]["result"]["isError"], false);
    assert_eq!(lines[3]["result"]["isError"], false);

    let inspected: Value =
        serde_json::from_str(lines[3]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(inspected["name"], "mcp_ep01");
    assert_eq!(inspected["width"], 1080);
    assert_eq!(inspected["height"], 1920);
}
