//! `worldir`: compile a STEP assembly into the WorldIR engineering IR, and read robot assembly
//! operations, cell requirements and DFM findings off it.

mod bench;
mod catalogdir;
mod compile;
mod identity;
mod mcp;
mod ops;
mod report;
mod robots;
mod text;

use anyhow::Result;
use clap::{Args, Parser, Subcommand, ValueEnum};
use identity::{CatalogMatcher, Chain, IdentityProvider, IdentityTable, NoIdentity};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "worldir",
    version,
    about = "Read a CAD assembly the way a robot needs to: STEP in, typed engineering IR, \
             assembly operations and cell requirements out."
)]
struct Cli {
    #[command(flatten)]
    common: Common,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum IdentityMode {
    /// The dimensional matcher over the standards tables (plus any --identities file).
    Catalog,
    /// No standard-part identity: L2 abstains on every fastener stack.
    None,
}

#[derive(Args, Clone)]
struct Common {
    /// Directory of FastenersWB FsData CSV tables (see scripts/fetch-catalog.sh). Defaults to
    /// $WORLDIR_CATALOG_DIR, then ~/.cache/worldir/catalog; without one, fastener identity abstains.
    #[arg(long, global = true)]
    catalog: Option<PathBuf>,
    /// Identity provider.
    #[arg(long, value_enum, default_value_t = IdentityMode::Catalog, global = true)]
    identity: IdentityMode,
    /// JSON file of identities you state yourself, consulted before the matcher.
    #[arg(long, global = true)]
    identities: Option<PathBuf>,
    /// Benchmark mode: strip every name at the parser.
    #[arg(long, global = true)]
    strip_names: bool,
    /// Print JSON (the stable schemas in docs/json-output.md).
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// Compile a STEP file and summarise every IR layer.
    Compile { file: PathBuf },
    /// List parts (L0) with measured dimensions and identity.
    Parts {
        file: PathBuf,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// List L1 features: holes and shafts.
    Features {
        file: PathBuf,
        /// Only this part (entity id or unique prefix).
        #[arg(long)]
        part: Option<String>,
        #[arg(long, default_value_t = 200)]
        limit: usize,
    },
    /// List L2 interfaces: coaxial fits, fastener stacks, bearing seats.
    Interfaces {
        file: PathBuf,
        /// Cap on coaxial relations listed.
        #[arg(long, default_value_t = 200)]
        limit: usize,
    },
    /// Robot assembly operations: drive this screw along this axis to this depth.
    Ops { file: PathBuf },
    /// Robot cell requirements: reach, payload, repeatability, degrees of freedom, drivers.
    Cell {
        file: PathBuf,
        #[command(flatten)]
        robots: robots::Options,
    },
    /// Design-for-manufacture findings on made parts.
    Dfm {
        file: PathBuf,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    /// Screw-length recommendations from measured grip: too-short screws, fewer lengths.
    Advise {
        file: PathBuf,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Explain one entity by id.
    Explain { file: PathBuf, entity: String },
    /// Serve the read-only MCP tools over stdio.
    Mcp {
        /// Default assembly for tools called without a `path`.
        file: Option<PathBuf>,
    },
    /// Compile twice and check the shape hashes are identical.
    Determinism { file: PathBuf },
    /// Run the benchmark gates on a labelled assembly: T1 identity, optionally T2 and T3.
    Bench {
        file: PathBuf,
        /// Also run T2 (BOM lines).
        #[arg(long)]
        t2: bool,
        /// Also run T3 (fastener stacks).
        #[arg(long)]
        t3: bool,
        /// Failures to list.
        #[arg(long, default_value_t = 15)]
        show: usize,
    },
}

/// Catalogue, identity providers and options: everything a compile needs besides the bytes.
pub struct Session {
    pub status: catalogdir::CatalogStatus,
    catalog: catalog::Catalog,
    provider: Chain,
    opts: compile::Options,
}

impl Session {
    fn new(c: &Common) -> Result<Self> {
        let (catalog, status) = catalogdir::load(c.catalog.as_deref())?;
        let mut chain: Vec<Box<dyn IdentityProvider>> = Vec::new();
        if let Some(p) = &c.identities {
            chain.push(Box::new(IdentityTable::load(p)?));
        }
        match c.identity {
            IdentityMode::Catalog => chain.push(Box::new(CatalogMatcher {
                catalog: catalog.clone(),
            })),
            IdentityMode::None => chain.push(Box::new(NoIdentity)),
        }
        Ok(Session {
            status,
            catalog,
            provider: Chain(chain),
            opts: compile::Options {
                strip_names: c.strip_names,
            },
        })
    }

    pub fn compile(&self, path: &Path) -> Result<compile::Compiled> {
        compile::compile_file(path, &self.provider, self.provider.names(), &self.opts)
    }
}

fn emit(v: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

fn main() -> Result<()> {
    quiet_on_closed_pipe();
    run(Cli::parse())
}

/// `worldir ops x.step | head` must end quietly when the reader closes the pipe, not panic. Rust
/// ignores SIGPIPE, so a closed stdout surfaces as a panic inside `println!`; this turns exactly
/// that panic into a clean exit and leaves every other panic as it was.
fn quiet_on_closed_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        if msg.contains("Broken pipe") {
            std::process::exit(0);
        }
        default(info);
    }));
}

fn run(cli: Cli) -> Result<()> {
    match cli.cmd {
        Cmd::Mcp { file } => mcp::serve(Session::new(&cli.common)?, file),
        cmd => {
            let s = Session::new(&cli.common)?;
            let json = cli.common.json;
            match cmd {
                Cmd::Compile { file } => {
                    let c = s.compile(&file)?;
                    let v = report::summary(&c, &s.status);
                    if json {
                        emit(&v)
                    } else {
                        text::summary(&v);
                        Ok(())
                    }
                }
                Cmd::Parts {
                    file,
                    offset,
                    limit,
                } => emit(&report::parts(&s.compile(&file)?, &s.status, offset, limit)),
                Cmd::Features { file, part, limit } => {
                    let c = s.compile(&file)?;
                    let p = part.map(|q| report::resolve(&c, &q)).transpose()?;
                    emit(&report::features(&c, &s.status, p, limit))
                }
                Cmd::Interfaces { file, limit } => {
                    emit(&report::interfaces(&s.compile(&file)?, &s.status, limit))
                }
                Cmd::Ops { file } => {
                    let v = report::ops(&s.compile(&file)?, &s.status);
                    if json {
                        emit(&v)
                    } else {
                        text::ops(&v);
                        Ok(())
                    }
                }
                Cmd::Cell { file, robots } => {
                    let robots = robots.load()?;
                    let v = report::cell(&s.compile(&file)?, &s.status, &robots);
                    if json {
                        emit(&v)
                    } else {
                        text::cell(&v);
                        Ok(())
                    }
                }
                Cmd::Advise { file, limit } => emit(&report::advise(
                    &s.compile(&file)?,
                    &s.status,
                    &s.catalog,
                    limit,
                )),
                Cmd::Dfm { file, limit } => {
                    let v = report::dfm(&s.compile(&file)?, &s.status, limit);
                    if json {
                        emit(&v)
                    } else {
                        text::dfm(&v);
                        Ok(())
                    }
                }
                Cmd::Explain { file, entity } => {
                    emit(&report::explain(&s.compile(&file)?, &s.status, &entity)?)
                }
                Cmd::Determinism { file } => {
                    let bytes = std::fs::read(&file)?;
                    let v = bench::determinism(&bytes)?;
                    emit(&v)?;
                    anyhow::ensure!(v["pass"] == true, "determinism check failed");
                    Ok(())
                }
                Cmd::Bench { file, t2, t3, show } => {
                    anyhow::ensure!(
                        s.status.tables > 0,
                        "the benchmark needs the standards tables: run scripts/fetch-catalog.sh \
                         or pass --catalog"
                    );
                    let bytes = std::fs::read(&file)?;
                    let mut out = serde_json::Map::new();
                    out.insert("schema".into(), "worldir.bench.v1".into());
                    out.insert(
                        "source".into(),
                        serde_json::json!({
                            "file": file.file_name().map(|f| f.to_string_lossy().into_owned()),
                            "bytes": bytes.len(),
                            "blake3": blake3::hash(&bytes).to_hex().to_string(),
                        }),
                    );
                    out.insert(
                        "catalog".into(),
                        serde_json::json!({"tables": s.status.tables, "entries": s.status.entries,
                                           "digest": s.status.digest}),
                    );
                    out.insert("t1".into(), bench::t1(&bytes, &s.catalog, show)?);
                    if t2 {
                        out.insert("t2".into(), bench::t2(&bytes, &s.catalog)?);
                    }
                    if t3 {
                        out.insert("t3".into(), bench::t3(&bytes, &s.catalog)?);
                    }
                    emit(&Value::Object(out))
                }
                Cmd::Mcp { .. } => unreachable!(),
            }
        }
    }
}
