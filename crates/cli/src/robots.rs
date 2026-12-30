//! Local ratings for the cell comparison. Only the requested URDF chain
//! contributes to the reach bound. Meshes, packages and Xacro are never opened.
use anyhow::{bail, ensure, Context, Result};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub struct Options {
    /// Compare a robot's TOML ratings with the cell. May be repeated.
    #[arg(long, value_name = "ROBOT.toml")]
    robot: Vec<PathBuf>,
    /// Take axes and reach from this URDF, with one --robot for the other ratings.
    #[arg(long, requires_all = ["robot", "base", "tool"], value_name = "ARM.urdf")]
    robot_urdf: Option<PathBuf>,
    /// Start of the chain, a URDF link.
    #[arg(long, requires = "robot_urdf", value_name = "LINK")]
    base: Option<String>,
    /// End of the chain, a URDF link descended from the base.
    #[arg(long, requires = "robot_urdf", value_name = "LINK")]
    tool: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Ratings {
    name: String,
    dof: Option<u8>,
    max_reach_mm: Option<f64>,
    max_payload_g: f64,
    repeatability_mm: f64,
}

pub struct Arm {
    pub name: String,
    pub dof: u8,
    pub max_reach_mm: f64,
    pub max_payload_g: f64,
    pub repeatability_mm: f64,
    pub urdf: Option<(String, String)>,
}

impl Options {
    pub fn load(&self) -> Result<Vec<Arm>> {
        ensure!(
            self.robot_urdf.is_none() || self.robot.len() == 1,
            "--robot-urdf needs exactly one --robot for payload and repeatability"
        );
        self.robot
            .iter()
            .map(|file| {
                self.read(file)
                    .with_context(|| format!("reading robot {}", file.display()))
            })
            .collect()
    }

    fn read(&self, file: &Path) -> Result<Arm> {
        let r: Ratings = toml::from_str(&fs::read_to_string(file)?)?;
        ensure!(
            !r.name.trim().is_empty() && !r.name.contains(char::is_control),
            "invalid robot name"
        );
        let (dof, reach, urdf) = if let Some(path) = &self.robot_urdf {
            let base = self.base.as_deref().context("missing --base")?;
            let tool = self.tool.as_deref().context("missing --tool")?;
            let xml = fs::read_to_string(path).with_context(|| path.display().to_string())?;
            let (axes, mm) = chain(&xml, base, tool).with_context(|| path.display().to_string())?;
            (axes, mm, Some((base.to_owned(), tool.to_owned())))
        } else {
            (
                r.dof.context("missing dof")?,
                r.max_reach_mm.context("missing max_reach_mm")?,
                None,
            )
        };
        ensure!(dof > 0, "the robot has no movable joints");
        for (key, value) in [
            ("max_reach_mm", reach),
            ("max_payload_g", r.max_payload_g),
            ("repeatability_mm", r.repeatability_mm),
        ] {
            ensure!(
                value.is_finite() && value > 0.0,
                "{key} must be finite and positive"
            );
        }
        Ok(Arm {
            name: r.name,
            dof,
            max_reach_mm: reach,
            max_payload_g: r.max_payload_g,
            repeatability_mm: r.repeatability_mm,
            urdf,
        })
    }
}

fn offset(xyz: &str) -> Result<f64> {
    let mut coords = xyz.split_whitespace();
    let mut length = 0.0_f64;
    for _ in 0..3 {
        let n: f64 = coords
            .next()
            .context("expected three xyz coordinates")?
            .parse()?;
        ensure!(n.is_finite(), "non-finite joint offset");
        length = length.hypot(n);
    }
    ensure!(coords.next().is_none(), "expected three xyz coordinates");
    Ok(length)
}

fn link<'a>(joint: Node<'a, '_>, end: &str) -> Result<&'a str> {
    let mut elements = joint.children().filter(|n| n.has_tag_name(end));
    let name = elements
        .next()
        .and_then(|n| n.attribute("link"))
        .with_context(|| format!("missing {end} link"))?;
    ensure!(elements.next().is_none(), "multiple {end} links on a joint");
    Ok(name)
}

/// Walk from tool to base so that fixed tool offsets count but side branches do not.
fn chain(xml: &str, base: &str, tool: &str) -> Result<(u8, f64)> {
    let doc = Document::parse(xml)?;
    let robot = doc.root_element();
    ensure!(robot.has_tag_name("robot"), "expected a URDF robot");
    let mut links = BTreeSet::new();
    for node in robot.children().filter(|n| n.has_tag_name("link")) {
        let name = node.attribute("name").context("missing link name")?;
        ensure!(
            !name.is_empty() && links.insert(name),
            "empty or duplicate link {name}"
        );
    }
    for name in [base, tool] {
        ensure!(links.contains(name), "unknown URDF link {name}");
    }
    let mut parents = BTreeMap::new();
    for joint in robot.children().filter(|n| n.has_tag_name("joint")) {
        let parent = link(joint, "parent")?;
        let child = link(joint, "child")?;
        ensure!(
            links.contains(parent) && links.contains(child),
            "unknown link in {parent} to {child}"
        );
        ensure!(
            parents.insert(child, (parent, joint)).is_none(),
            "multiple parents for {child}"
        );
    }

    // Follow the ancestry past the base to detect cycles through the base itself.
    let mut path = Vec::new();
    let mut current = tool;
    while let Some(&(parent, joint)) = parents.get(current) {
        ensure!(path.len() < links.len(), "cycle at link {current}");
        path.push((parent, joint));
        current = parent;
    }
    let last = path
        .iter()
        .position(|(parent, _)| *parent == base)
        .with_context(|| format!("no chain from {base} to {tool}"))?;
    let mut axes = 0_u8;
    let mut metres = 0.0;
    for &(parent, joint) in &path[..=last] {
        let mut origins = joint.children().filter(|n| n.has_tag_name("origin"));
        if let Some(xyz) = origins.next().and_then(|n| n.attribute("xyz")) {
            metres += offset(xyz)?;
        }
        ensure!(origins.next().is_none(), "multiple origins after {parent}");
        let kind = joint.attribute("type").context("missing joint type")?;
        ensure!(
            !joint.children().any(|n| n.has_tag_name("mimic")),
            "coupled joint after {parent}"
        );
        match kind {
            "fixed" | "revolute" | "continuous" => {}
            "prismatic" => {
                // The offset alone would underestimate an extended slide.
                let limit = joint
                    .children()
                    .find(|n| n.has_tag_name("limit"))
                    .context("missing slide limits")?;
                let lo: f64 = limit
                    .attribute("lower")
                    .context("missing lower slide limit")?
                    .parse()?;
                let hi: f64 = limit
                    .attribute("upper")
                    .context("missing upper slide limit")?
                    .parse()?;
                ensure!(
                    lo.is_finite() && hi.is_finite() && lo <= hi,
                    "invalid slide limits"
                );
                metres += lo.abs().max(hi.abs());
            }
            _ => bail!("unsupported joint type {kind} after {parent}"),
        }
        if kind != "fixed" {
            axes = axes.checked_add(1).context("too many axes")?;
        }
    }
    Ok((axes, metres * 1000.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLIDE: &str = r#"<robot name="slide">
      <link name="base"/><link name="tool"/>
      <joint name="rail" type="prismatic"><parent link="base"/><child link="tool"/>
        <origin xyz="0.3 0.4 0"/><limit lower="-0.125" upper="0.1" effort="1" velocity="1"/>
      </joint></robot>"#;

    #[test]
    fn slide_adds_the_larger_absolute_end_stop() {
        assert_eq!(chain(SLIDE, "base", "tool").unwrap(), (1, 625.0));
        for invalid in [
            SLIDE.replace("-0.125", "0.2"),
            SLIDE.replace("0.3 0.4 0", "NaN 0 0"),
            SLIDE.replace("0.3 0.4 0", "0.3 0.4"),
            SLIDE.replace("prismatic", "floating"),
        ] {
            assert!(chain(&invalid, "base", "tool").is_err());
        }
    }

    #[test]
    fn a_cycle_that_crosses_the_base_is_not_a_chain() {
        let xml = SLIDE.replace(
            "</robot>",
            r#"<joint name="back" type="fixed">
            <parent link="tool"/><child link="base"/></joint></robot>"#,
        );
        assert!(chain(&xml, "base", "tool").is_err());
    }
}
