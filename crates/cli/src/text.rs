//! Human-readable renderings of the JSON payloads. The JSON (`--json`) is the contract; these are
//! a convenience and may change.

use serde_json::Value;

fn s(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(x) => x.clone(),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{}", f as i64)
            } else {
                format!("{f:.3}")
            }
        }
        Value::Array(a) => {
            let parts: Vec<String> = a.iter().map(s).collect();
            format!("[{}]", parts.join(", "))
        }
        other => other.to_string(),
    }
}

fn short(id: &Value) -> String {
    id.as_str().map_or("-".into(), str::to_owned)
}

fn identity_line(v: &Value) {
    let cat = &v["identity"]["catalog"];
    println!(
        "identity      providers {}  catalogue {} tables, {} entries",
        s(&v["identity"]["providers"]),
        s(&cat["tables"]),
        s(&cat["entries"])
    );
}

fn abstentions(v: &Value) {
    if let Some(a) = v["abstentions"].as_array() {
        if !a.is_empty() {
            println!("\nabstained on");
            for x in a {
                println!("  - {}: {}", s(&x["what"]), s(&x["reason"]));
            }
        }
    }
}

pub fn summary(v: &Value) {
    let l = &v["layers"];
    println!(
        "assembly      {}  ({} bytes)",
        s(&v["source"]["file"]),
        s(&v["source"]["bytes"])
    );
    println!(
        "document      {} / {} / {}",
        s(&v["document"]["schema"]),
        s(&v["document"]["units"]),
        s(&v["document"]["producer"])
    );
    identity_line(v);
    println!(
        "L0 geometry   {} parts ({} unique shapes), {} instances, {} faces, {:.1}% analytic",
        s(&l["L0"]["parts"]),
        s(&l["L0"]["unique_shapes"]),
        s(&l["L0"]["instances"]),
        s(&l["L0"]["faces"]),
        l["L0"]["analytic_fraction"].as_f64().unwrap_or(0.0) * 100.0
    );
    println!(
        "L1 features   {} holes, {} shafts",
        s(&l["L1"]["holes"]),
        s(&l["L1"]["shafts"])
    );
    println!(
        "L2 interfaces {} coaxial, {} fastener stacks, {} bearing seats, {} unresolved axis groups",
        s(&l["L2"]["coaxial"]),
        s(&l["L2"]["fastener_stacks"]),
        s(&l["L2"]["bearing_seats"]),
        s(&l["L2"]["unresolved_axis_groups"])
    );
    println!(
        "L3 assembly   {} screw ops, {} place ops, {} precedence edges",
        s(&l["L3"]["screw_operations"]),
        s(&l["L3"]["place_operations"]),
        s(&l["L3"]["precedence_edges"])
    );
    let i = &l["L4_identity"];
    println!(
        "identity      {} parts: {} bolts, {} nuts, {} washers, {} bearings",
        s(&i["identified_parts"]),
        s(&i["bolts"]),
        s(&i["nuts"]),
        s(&i["washers"]),
        s(&i["bearings"])
    );
    println!("determinism   {}", s(&v["determinism_aggregate"]));
    abstentions(v);
}

pub fn ops(v: &Value) {
    println!("assembly      {}", s(&v["source"]["file"]));
    identity_line(v);
    let screws = v["screw_operations"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    println!("\n{} screw operation(s)", screws.len());
    for o in &screws {
        let dir = o["drive"]["direction"].clone();
        println!(
            "  drive {} ({})  along {}  depth {} mm  grip {} mm  tool {}",
            short(&o["bolt_instance"]),
            s(&o["bolt_id"]),
            if dir.is_null() {
                format!("±{}", s(&o["axis"]["direction_unsigned"]))
            } else {
                s(&dir)
            },
            s(&o["depth_mm"]),
            s(&o["grip_mm"]),
            s(&o["tool"])
        );
        println!(
            "        stack {}  ends {}  after {} placement(s)",
            short(&o["stack"]),
            s(&o["end"]["kind"]),
            o["after"].as_array().map_or(0, Vec::len)
        );
    }
    let places = v["place_operations"].as_array().map_or(0, Vec::len);
    println!("\n{places} place operation(s)");
    abstentions(v);
}

pub fn cell(v: &Value) {
    println!("assembly      {}", s(&v["source"]["file"]));
    println!("envelope      {} mm", s(&v["envelope_mm"]));
    println!("reach         >= {} mm", s(&v["reach_mm"]));
    println!("payload       {} g", s(&v["payload_g"]));
    println!(
        "repeatability {} mm  (set by {})",
        s(&v["repeatability_mm"]),
        s(&v["tightest_fit"])
    );
    println!("dof           {}", s(&v["dof"]));
    for a in v["approaches"].as_array().into_iter().flatten() {
        println!(
            "  {} screw(s) along {}",
            s(&a["operations"]),
            s(&a["direction"])
        );
    }
    for d in v["drivers"].as_array().into_iter().flatten() {
        println!("  tool {} × {}", s(&d["tool"]), s(&d["operations"]));
    }
    for (key, label, name) in [
        ("robot_classes", "robot classes", "class"),
        ("robots", "robots", "name"),
    ] {
        let Some(rows) = v[key].as_array() else {
            continue;
        };
        println!("\n{label}");
        for c in rows {
            let ok = c["suitable"].as_bool().unwrap_or(false);
            println!(
                "  {:<24} {}",
                s(&c[name]),
                if ok {
                    "suitable".to_owned()
                } else {
                    format!("no: {}", s(&c["why_not"]))
                }
            );
        }
    }
    for n in v["notes"].as_array().into_iter().flatten() {
        println!("note: {}", s(n));
    }
    abstentions(v);
}

pub fn dfm(v: &Value) {
    println!(
        "{} finding(s): {} blocking, {} advisory  ({} identified parts skipped as purchased)",
        s(&v["total"]),
        s(&v["blocking"]),
        s(&v["advisory"]),
        v["skipped_identified_parts"].as_array().map_or(0, Vec::len)
    );
    for f in v["findings"].as_array().into_iter().flatten() {
        println!(
            "\n[{}] {}  part {} {}",
            s(&f["severity"]),
            s(&f["rule"]),
            short(&f["part"]),
            f["label"].as_str().unwrap_or("")
        );
        println!("  {}", s(&f["detail"]));
    }
    abstentions(v);
}
