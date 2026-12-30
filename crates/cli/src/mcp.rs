//! `worldir mcp`: a small, read-only Model Context Protocol server over stdio.
//!
//! Newline-delimited JSON-RPC 2.0 on stdin/stdout, diagnostics on stderr. No SDK and no async
//! runtime: the protocol surface an agent needs here is `initialize`, `tools/list` and `tools/call`,
//! and serde_json covers it.
//!
//! Every tool reads a compiled assembly and writes nothing. Each answer is the same JSON the CLI
//! prints (see `docs/json-output.md`): every entity is cited by its IR id, and anything the
//! evidence does not support is listed under `abstentions` instead of being filled in.

use crate::catalogdir::CatalogStatus;
use crate::compile::Compiled;
use crate::Session;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

pub struct Server {
    session: Session,
    default_file: Option<PathBuf>,
    cache: HashMap<PathBuf, (u64, Option<SystemTime>, Compiled)>,
}

fn path_arg() -> Value {
    json!({"type": "string", "description": "Path to a STEP (.step/.stp) assembly. Optional if the server was started with a file."})
}

pub fn tools() -> Vec<Value> {
    let t = |name: &str, title: &str, desc: &str, extra: Value| {
        let mut props = json!({"path": path_arg()});
        if let (Value::Object(p), Value::Object(e)) = (&mut props, extra.clone()) {
            p.extend(e);
        }
        let required: Vec<&str> = if name == "explain" {
            vec!["entity"]
        } else {
            vec![]
        };
        json!({
            "name": name,
            "title": title,
            "description": desc,
            "inputSchema": {"type": "object", "properties": props, "required": required, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false},
        })
    };
    vec![
        t("summary", "Assembly summary",
          "Compile the assembly and report counts per IR layer (L0 geometry, L1 features, L2 interfaces, L3 operations, identity), the determinism aggregate and what the compile abstained on. Start here.",
          json!({})),
        t("parts", "Parts",
          "List unique parts (L0) with shape hash, bounding box, measured dimensions, instances and standard-part identity where one was resolved.",
          json!({"offset": {"type": "integer", "minimum": 0, "default": 0},
                 "limit": {"type": "integer", "minimum": 1, "maximum": 1000, "default": 50}})),
        t("features", "Features",
          "List L1 features: holes (bores) and shafts, with diameter, depth, through/blind, counterbore or countersink, tap-drill thread hint and the fastener each hole could take. Filter to one part with `part`.",
          json!({"part": {"type": "string", "description": "Part entity id (32 hex) or a unique prefix."},
                 "limit": {"type": "integer", "minimum": 1, "maximum": 5000, "default": 200}})),
        t("interfaces", "Interfaces",
          "List L2 interfaces between instances: coaxial relations with measured fits, fastener stacks (bolt, clamped members, terminator, grip, engagement) and bearing seats.",
          json!({"limit": {"type": "integer", "minimum": 1, "maximum": 5000, "default": 200, "description": "Cap on coaxial relations returned."}})),
        t("fastener_operations", "Fastener operations",
          "Robot assembly operations: for each fastener stack, drive this screw along this direction to this depth with this tool, after placing the listed members; plus a place operation for every other instance.",
          json!({})),
        t("cell_requirements", "Robot cell requirements",
          "What a robot cell must be capable of: reach, payload, repeatability (from the tightest fastener insertion), degrees of freedom (from distinct screw axes; SCARA vs 6-axis), drivers, and which robot classes qualify.",
          json!({})),
        t("dfm_findings", "DFM findings",
          "Design-for-manufacture findings on made (unidentified) parts: thread engagement, edge distance, hole spacing, counterbore geometry. Each cites its part and holes and states the threshold applied.",
          json!({"limit": {"type": "integer", "minimum": 1, "maximum": 5000, "default": 100}})),
        t("fastener_advice", "Fastener length advice",
          "Recommendations from measured grip length: screws too short to reach one thread diameter of engagement, and where fewer screw lengths would build the same machine. Each cites its stacks and states its evidence.",
          json!({"limit": {"type": "integer", "minimum": 1, "maximum": 1000, "default": 50}})),
        t("explain", "Explain an entity",
          "Explain one IR entity by id (part, instance, face, hole, coaxial relation, fastener stack, bearing seat): its fields, the entities it relates to, and why it exists.",
          json!({"entity": {"type": "string", "description": "Entity id, 32 hex digits, or a unique prefix of 8 or more."}})),
    ]
}

impl Server {
    pub fn new(session: Session, default_file: Option<PathBuf>) -> Self {
        Server {
            session,
            default_file,
            cache: HashMap::new(),
        }
    }

    fn compiled(&mut self, args: &Value) -> Result<(&Compiled, &CatalogStatus, &catalog::Catalog)> {
        let path = match args.get("path").and_then(Value::as_str) {
            Some(p) => PathBuf::from(p),
            None => self
                .default_file
                .clone()
                .context("no `path` given and the server was started without a file")?,
        };
        let meta =
            std::fs::metadata(&path).with_context(|| format!("reading {}", path.display()))?;
        let (len, mtime) = (meta.len(), meta.modified().ok());
        let stale = match self.cache.get(&path) {
            Some((l, m, _)) => *l != len || *m != mtime,
            None => true,
        };
        if stale {
            let c = self.session.compile(Path::new(&path))?;
            self.cache.insert(path.clone(), (len, mtime, c));
        }
        let c = &self.cache.get(&path).expect("just inserted").2;
        Ok((c, &self.session.status, &self.session.catalog))
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        let usize_arg = |k: &str, d: usize| {
            args.get(k)
                .and_then(Value::as_u64)
                .map_or(d, |v| v as usize)
        };
        let (offset, limit_parts, limit_feat, limit_dfm) = (
            usize_arg("offset", 0),
            usize_arg("limit", 50),
            usize_arg("limit", 200),
            usize_arg("limit", 100),
        );
        let part = args.get("part").and_then(Value::as_str).map(str::to_owned);
        let entity = args
            .get("entity")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let (c, cat, catalog) = self.compiled(args)?;
        Ok(match name {
            "summary" => crate::report::summary(c, cat),
            "parts" => crate::report::parts(c, cat, offset, limit_parts),
            "features" => {
                let p = match part {
                    Some(q) => Some(crate::report::resolve(c, &q)?),
                    None => None,
                };
                crate::report::features(c, cat, p, limit_feat)
            }
            "interfaces" => crate::report::interfaces(c, cat, limit_feat),
            "fastener_operations" => crate::report::ops(c, cat),
            "cell_requirements" => crate::report::cell(c, cat, &[]),
            "dfm_findings" => crate::report::dfm(c, cat, limit_dfm),
            "fastener_advice" => crate::report::advise(c, cat, catalog, usize_arg("limit", 50)),
            "explain" => {
                let q = entity.context("`entity` is required")?;
                crate::report::explain(c, cat, &q)?
            }
            other => anyhow::bail!("unknown tool {other}"),
        })
    }

    /// Handle one JSON-RPC message; `None` for notifications.
    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let id = id?; // notifications get no reply
        let result: std::result::Result<Value, (i64, String)> = match method {
            "initialize" => {
                let asked = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(PROTOCOL_VERSIONS[0]);
                let version = if PROTOCOL_VERSIONS.contains(&asked) {
                    asked
                } else {
                    PROTOCOL_VERSIONS[0]
                };
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "worldir", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "Read-only tools over a STEP assembly compiled to the WorldIR engineering IR. \
                        Call `summary` first. Cite entity ids from the answers; treat `abstentions` as \
                        things the evidence does not support, never fill them in.",
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                if !tools().iter().any(|t| t["name"] == name) {
                    Err((-32602, format!("unknown tool {name:?}")))
                } else {
                    Ok(match self.call(name, &args) {
                        Ok(v) => json!({
                            "content": [{"type": "text", "text": serde_json::to_string(&v).unwrap_or_default()}],
                            "structuredContent": v,
                            "isError": false,
                        }),
                        Err(e) => json!({
                            "content": [{"type": "text", "text": format!("{e:#}")}],
                            "isError": true,
                        }),
                    })
                }
            }
            "" => Err((-32600, "invalid request: no method".into())),
            other => Err((-32601, format!("method not found: {other}"))),
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        })
    }
}

pub fn serve(session: Session, default_file: Option<PathBuf>) -> Result<()> {
    let mut server = Server::new(session, default_file);
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    eprintln!("worldir mcp: ready on stdio");
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch.iter().filter_map(|m| server.handle(m)).collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            Ok(msg) => server.handle(&msg),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null,
                                  "error": {"code": -32700, "message": format!("parse error: {e}")}})),
        };
        if let Some(r) = reply {
            serde_json::to_writer(&mut out, &r)?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
    }
    Ok(())
}
