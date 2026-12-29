//! End to end, offline: the synthetic fixtures through the real binary.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture(name: &str) -> String {
    root()
        .join("tests/fixtures/step")
        .join(name)
        .display()
        .to_string()
}

fn catalog() -> String {
    root().join("tests/fixtures/catalog").display().to_string()
}

fn worldir(args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_worldir"));
    // Never pick up a catalogue the developer happens to have cached.
    c.env(
        "WORLDIR_CATALOG_DIR",
        root().join("target/no-such-catalogue"),
    );
    c.args(args);
    c
}

fn json_of(args: &[&str]) -> Value {
    let out = worldir(args).output().expect("run worldir");
    assert!(
        out.status.success(),
        "worldir {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON on stdout")
}

fn is_id(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit()))
}

#[test]
fn compile_summarises_every_layer() {
    let v = json_of(&[
        "compile",
        &fixture("plate_bracket.step"),
        "--catalog",
        &catalog(),
        "--json",
    ]);
    assert_eq!(v["schema"], "worldir.compile.v1");
    let l = &v["layers"];
    assert_eq!(l["L0"]["parts"], 3);
    assert_eq!(l["L0"]["instances"], 4);
    assert_eq!(l["L1"]["holes"], 4);
    assert_eq!(l["L2"]["fastener_stacks"], 2);
    assert_eq!(l["L3"]["screw_operations"], 2);
    assert_eq!(l["L4_identity"]["bolts"], 1);
    assert_eq!(v["identity"]["catalog"]["tables"], 2);
}

#[test]
fn ops_drive_each_screw_down_its_axis_to_its_depth() {
    let v = json_of(&[
        "ops",
        &fixture("plate_bracket.step"),
        "--catalog",
        &catalog(),
        "--json",
    ]);
    assert_eq!(v["schema"], "worldir.ops.v1");
    let ops = v["screw_operations"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    for op in ops {
        assert_eq!(op["op"], "drive_screw");
        assert_eq!(op["bolt_id"], "iso4762:M3x8");
        assert_eq!(op["tool"], "hex 2.5 mm");
        // Head on top, so the screw advances down -Z, seats on the bracket at z = 9.
        assert_eq!(op["drive"]["direction"], json!([0.0, 0.0, -1.0]));
        assert_eq!(op["drive"]["seat_point"][2], 9.0);
        assert_eq!(op["drive"]["tip_point"][2], 1.0);
        assert_eq!(op["depth_mm"], 8.0);
        assert_eq!(op["grip_mm"], 3.0);
        assert_eq!(op["engagement_mm"], 5.0);
        assert_eq!(op["end"]["kind"], "tapped");
        assert!(is_id(&op["stack"]) && is_id(&op["bolt_instance"]));
        // Bracket (clamped) and plate (tapped) go in first.
        assert_eq!(op["after"].as_array().unwrap().len(), 2);
    }
    let places = v["place_operations"].as_array().unwrap();
    assert_eq!(
        places.len(),
        2,
        "plate and bracket are placed; screws are driven"
    );
}

#[test]
fn cell_needs_four_axes_when_every_screw_shares_one_direction() {
    let v = json_of(&[
        "cell",
        &fixture("plate_bracket.step"),
        "--catalog",
        &catalog(),
        "--json",
    ]);
    assert_eq!(v["schema"], "worldir.cell.v1");
    assert_eq!(v["dof"], 4);
    assert_eq!(v["approaches"].as_array().unwrap().len(), 1);
    assert_eq!(v["approaches"][0]["operations"], 2);
    // Ø3.0 screw in a Ø3.4 clearance hole: 0.4 mm, a quarter of which is demanded.
    assert_eq!(v["repeatability_mm"], 0.1);
    assert!(is_id(&v["tightest_fit_coaxial"]));
    let scara = v["robot_classes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["class"] == "SCARA, 4-axis")
        .unwrap();
    assert_eq!(scara["suitable"], true);
    // Payload abstains: no volume in STEP.
    assert!(v["payload_g"].is_null());
    assert!(v["abstentions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["what"] == "payload"));
}

fn arm(name: &str) -> String {
    root()
        .join("tests/fixtures/robots")
        .join(name)
        .display()
        .to_string()
}

#[test]
fn cell_compares_each_named_robot_without_changing_the_classes() {
    let step = fixture("plate_bracket.step");
    let cat = catalog();
    let args = ["cell", &step, "--catalog", &cat, "--json"];
    let plain = json_of(&args);
    let mut cmd = args.to_vec();
    let (bench, gantry) = (arm("bench.toml"), arm("gantry.toml"));
    cmd.extend(["--robot", &bench, "--robot", &gantry]);
    let v = json_of(&cmd);
    assert_eq!(v["schema"], "worldir.cell.v1");
    assert_eq!(v["robot_classes"], plain["robot_classes"]);
    assert_eq!(v["abstentions"], plain["abstentions"]);
    assert_eq!(v["robots"][0]["name"], "Bench arm");
    assert_eq!(v["robots"][0]["suitable"], true);
    assert!(v["robots"][0]["why_not"].is_null());
    let why = v["robots"][1]["why_not"].as_str().unwrap();
    assert!(why.contains("3 axes, needs 4") && why.contains("repeatability"));
}

#[test]
fn cell_uses_only_the_selected_urdf_chain() {
    for (urdf, dof, reach) in [("planar.urdf", 4, 800.0), ("six.urdf", 6, 1000.0)] {
        let v = json_of(&[
            "cell",
            &fixture("plate_bracket.step"),
            "--catalog",
            &catalog(),
            "--robot",
            &arm("bench.toml"),
            "--robot-urdf",
            &arm(urdf),
            "--base",
            "base",
            "--tool",
            "tool",
            "--json",
        ]);
        let a = &v["robots"][0];
        assert_eq!(a["dof"], dof);
        assert_eq!(a["max_reach_mm"], reach);
        assert_eq!(a["max_payload_g"], 2000.0);
        assert_eq!(a["repeatability_mm"], 0.1);
        assert_eq!(a["suitable"], true);
        assert!(v["notes"].as_array().unwrap().iter().any(|n| {
            let note = n.as_str().unwrap();
            note.contains("joint limits") && note.contains("self-collision")
        }));
    }
}

#[test]
fn cell_rejects_an_unrelated_tool_and_ambiguous_ratings() {
    let step = fixture("plate_bracket.step");
    let (bench, gantry, urdf) = (arm("bench.toml"), arm("gantry.toml"), arm("planar.urdf"));
    let args = [
        "cell",
        &step,
        "--robot-urdf",
        &urdf,
        "--base",
        "base",
        "--tool",
        "tool",
    ];
    for extra in [&[][..], &["--robot", &bench, "--robot", &gantry][..]] {
        assert!(!worldir(&args)
            .args(extra)
            .output()
            .unwrap()
            .status
            .success());
    }
    let out = worldir(&[
        "cell",
        &step,
        "--robot",
        &bench,
        "--robot-urdf",
        &urdf,
        "--base",
        "camera",
        "--tool",
        "tool",
    ])
    .output()
    .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("camera"));
}

#[test]
fn without_identity_no_stack_is_invented() {
    let v = json_of(&[
        "ops",
        &fixture("plate_bracket.step"),
        "--catalog",
        &catalog(),
        "--identity",
        "none",
        "--json",
    ]);
    assert!(v["screw_operations"].as_array().unwrap().is_empty());
    assert!(v["abstentions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["what"] == "screw operations"));
}

#[test]
fn without_tables_fastener_identity_abstains_and_says_so() {
    let v = json_of(&["compile", &fixture("plate_bracket.step"), "--json"]);
    assert_eq!(v["identity"]["catalog"]["tables"], 0);
    assert!(v["identity"]["catalog"]["note"].is_string());
    assert_eq!(v["layers"]["L2"]["fastener_stacks"], 0);
}

#[test]
fn a_stated_identity_brings_a_pin_into_a_coaxial_transition_fit() {
    let ids = root().join("tests/fixtures/identities.json");
    let v = json_of(&[
        "interfaces",
        &fixture("pin_block.step"),
        "--identities",
        &ids.display().to_string(),
        "--json",
    ]);
    let c = &v["coaxial"].as_array().unwrap()[0];
    assert_eq!(c["fit"]["class"], "transition");
    assert_eq!(c["fit"]["amount_mm"], 0.01);
    assert_eq!(v["identity"]["providers"], json!(["table", "catalog"]));
}

#[test]
fn a_bearing_pressed_into_its_housing_is_one_seat_with_interference() {
    // ISO 15 bearings are compiled in, so this needs no tables at all.
    let v = json_of(&["interfaces", &fixture("bearing_housing.step"), "--json"]);
    let seats = v["bearing_seats"].as_array().unwrap();
    assert_eq!(seats.len(), 1);
    assert_eq!(seats[0]["bearing_id"], "iso15:625");
    assert_eq!(seats[0]["fit_outer"]["class"], "interference");
    assert_eq!(seats[0]["fit_outer"]["amount_mm"], 0.02);
}

#[test]
fn features_report_tapped_and_clearance_holes() {
    let v = json_of(&["features", &fixture("plate_bracket.step"), "--json"]);
    let f = v["features"].as_array().unwrap();
    let tapped = f
        .iter()
        .filter(|h| h["thread"]["kind"] == "tap_drill")
        .count();
    let through = f.iter().filter(|h| h["through"] == true).count();
    assert_eq!(tapped, 2, "two Ø2.5 M3 tap-drill holes in the plate");
    assert_eq!(through, 2, "two Ø3.4 through holes in the bracket");
}

#[test]
fn explain_resolves_a_stack_by_prefix_and_rejects_nonsense() {
    let ops = json_of(&[
        "ops",
        &fixture("plate_bracket.step"),
        "--catalog",
        &catalog(),
        "--json",
    ]);
    let stack = ops["screw_operations"][1]["stack"]
        .as_str()
        .unwrap()
        .to_owned();
    let v = json_of(&[
        "explain",
        &fixture("plate_bracket.step"),
        &stack,
        "--catalog",
        &catalog(),
    ]);
    assert_eq!(v["kind"], "fastener_stack");
    assert_eq!(v["layer"], "L2");
    assert_eq!(v["entity"]["drive_direction"], json!([0.0, 0.0, -1.0]));
    let bad = worldir(&["explain", &fixture("plate_bracket.step"), "zzzz"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

#[test]
fn dfm_cites_parts_and_holes() {
    let v = json_of(&[
        "dfm",
        &fixture("plate_bracket.step"),
        "--catalog",
        &catalog(),
        "--json",
    ]);
    assert_eq!(v["schema"], "worldir.dfm.v1");
    for f in v["findings"].as_array().unwrap() {
        assert!(is_id(&f["part"]));
        assert!(f["holes"].as_array().unwrap().iter().all(is_id));
    }
    assert_eq!(v["skipped_identified_parts"].as_array().unwrap().len(), 1);
}

#[test]
fn advise_considers_every_identified_joint_and_invents_nothing() {
    let v = json_of(&[
        "advise",
        &fixture("plate_bracket.step"),
        "--catalog",
        &catalog(),
    ]);
    assert_eq!(v["schema"], "worldir.advise.v1");
    assert_eq!(v["joints_considered"], 2);
    assert_eq!(v["of_stacks"], 2);
    // An M3x8 clamping 3 mm leaves 5 mm of thread: inside 1-3 diameters, and one length in use,
    // so there is nothing to change.
    assert_eq!(v["total"], 0);
    // Without tables there are no stacks, so nothing to weigh, and nothing is made up.
    let bare = json_of(&["advise", &fixture("plate_bracket.step")]);
    assert_eq!(bare["joints_considered"], 0);
    assert_eq!(bare["total"], 0);
}

#[test]
fn two_compiles_hash_identically() {
    let v = json_of(&["determinism", &fixture("plate_bracket.step")]);
    assert_eq!(v["pass"], true);
}

/// The MCP smoke test: initialize, list tools, call them over stdio.
#[test]
fn mcp_server_answers_over_stdio_with_cited_ids() {
    let mut child = worldir(&["mcp", "--catalog", &catalog()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let ask = |stdin: &mut std::process::ChildStdin,
               out: &mut BufReader<std::process::ChildStdout>,
               msg: Value|
     -> Value {
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };

    let init = ask(
        &mut stdin,
        &mut out,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "worldir");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

    // A notification gets no reply; the next answer must belong to the next request.
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .unwrap();

    let list = ask(
        &mut stdin,
        &mut out,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    );
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "summary",
            "parts",
            "features",
            "interfaces",
            "fastener_operations",
            "cell_requirements",
            "dfm_findings",
            "fastener_advice",
            "explain"
        ]
    );
    assert!(list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["annotations"]["readOnlyHint"] == true));

    let path = fixture("plate_bracket.step");
    let r = ask(
        &mut stdin,
        &mut out,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "fastener_operations", "arguments": {"path": path}}}),
    );
    assert_eq!(r["result"]["isError"], false);
    let v = &r["result"]["structuredContent"];
    assert_eq!(v["schema"], "worldir.ops.v1");
    let stack = v["screw_operations"][0]["stack"].clone();
    assert!(is_id(&stack));
    // The text content is the same JSON.
    let text: Value =
        serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(&text, v);

    let e = ask(
        &mut stdin,
        &mut out,
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": {"name": "explain", "arguments": {"path": path, "entity": stack}}}),
    );
    assert_eq!(e["result"]["structuredContent"]["kind"], "fastener_stack");

    let cell = ask(
        &mut stdin,
        &mut out,
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": {"name": "cell_requirements", "arguments": {"path": path}}}),
    );
    assert_eq!(cell["result"]["structuredContent"]["dof"], 4);

    // Missing evidence is an abstention, a tool failure is an error result, a bad method an error.
    let bad = ask(
        &mut stdin,
        &mut out,
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": {"name": "explain", "arguments": {"path": path, "entity": "ffffffffffff"}}}),
    );
    assert_eq!(bad["result"]["isError"], true);
    let unknown = ask(
        &mut stdin,
        &mut out,
        json!({"jsonrpc": "2.0", "id": 7, "method": "nope"}),
    );
    assert_eq!(unknown["error"]["code"], -32601);

    drop(stdin);
    assert!(child.wait().unwrap().success());
}
