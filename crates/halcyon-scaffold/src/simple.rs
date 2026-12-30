//! Simple gizmos: somebody, such as an agent, only writes a function in Python, and the rest is added here.
//! A gizmo that is built is a scaffold like any other of the user's: it doesn't run before they have allowed it.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::manifest::{PROTOCOL, Root, find, safe_name};

const PROGRAM: &str = include_str!("simple/main.py");
/// The id of the gizmo in its scaffold.
pub const SIMPLE: &str = "gizmo";
const LONGEST_CODE: usize = 64 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SimpleInput {
    pub id: String,
    pub label: String,
    /// text, file, folder or choice.
    #[serde(rename = "type")]
    pub takes: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// Without a dot, for a file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Simple {
    pub id: String,
    pub name: String,
    /// The label of its button.
    pub action: String,
    /// How to use it, for agents.
    #[serde(default)]
    pub guide: String,
    #[serde(default)]
    pub inputs: Vec<SimpleInput>,
    /// Python, with `def run(inputs, out)`.
    pub code: String,
}

impl Simple {
    fn manifest(&self) -> Result<String, String> {
        let mut inputs = Vec::new();
        for i in &self.inputs {
            if (i.takes == "choice") != !i.choices.is_empty() {
                return Err(format!("input \"{}\": `choices` belongs to the type choice, and has to be there", i.id));
            }
            let mut t = toml::Table::from_iter([("id".into(), i.id.clone().into()), ("label".into(), i.label.clone().into()), ("type".into(), i.takes.clone().into())]);
            if i.takes == "file" && !i.extensions.is_empty() {
                t.insert("extensions".into(), i.extensions.clone().into());
            }
            inputs.push(toml::Value::Table(t));
        }
        let mut gizmo = toml::Table::from_iter([
            ("id".into(), SIMPLE.into()),
            ("label".into(), self.name.clone().into()),
            ("run".into(), self.action.clone().into()),
            ("output".into(), true.into()),
            ("speak".into(), (self.inputs.iter().filter(|i| i.takes == "text").count() == 1).into()),
            ("input".into(), inputs.into()),
        ]);
        if !self.guide.trim().is_empty() {
            gizmo.insert("guide".into(), self.guide.clone().into());
        }
        let all = toml::Table::from_iter([
            ("id".into(), self.id.clone().into()),
            ("name".into(), self.name.clone().into()),
            ("protocol".into(), i64::from(PROTOCOL).into()),
            ("run".into(), vec!["python3", "-B", "main.py"].into()),
            ("needs".into(), vec!["python3"].into()),
            ("gizmo".into(), vec![toml::Value::Table(gizmo)].into()),
        ]);
        toml::to_string(&all).map_err(|e| e.to_string())
    }

    /// Writes it into `root`, whole or not at all, and returns its folder. One with this id that was built here
    /// before is replaced, and kept in the hidden folder `.old`; anything else is left alone. Nothing of it is run.
    /// Reads and writes files, and waits for Python to read the code: not for a render loop.
    pub fn build(&self, root: &Path) -> Result<PathBuf, String> {
        safe_name(&self.id, "id")?;
        if self.code.len() > LONGEST_CODE {
            return Err("the code is too long".into());
        }
        let place = root.join(&self.id);
        let old = place.symlink_metadata().is_ok();
        let first = PROGRAM.lines().next();
        if old && fs::read_to_string(place.join("main.py")).ok().as_deref().and_then(|t| t.lines().next()) != first {
            return Err(format!("there already is something else called {}: choose another id", self.id));
        }
        check(&self.code)?;
        let no = |e: std::io::Error| format!("it could not be written: {e}");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        // Hidden folders are no scaffolds.
        let aside = root.join(format!(".new-{}-{now}", std::process::id()));
        let new = aside.join(&self.id);
        let write = || -> Result<(), String> {
            fs::create_dir_all(&new).map_err(no)?;
            fs::write(new.join("scaffold.toml"), self.manifest()?).map_err(no)?;
            fs::write(new.join("inputs.json"), serde_json::to_string_pretty(&self.inputs).map_err(|e| e.to_string())?).map_err(no)?;
            fs::write(new.join("main.py"), PROGRAM).map_err(no)?;
            fs::write(new.join("gizmo.py"), &self.code).map_err(no)?;
            if let Some(p) = find(&[Root { path: aside.clone(), builtin: false }], |_| false).problems.pop() {
                return Err(p.text);
            }
            if old {
                let kept = root.join(".old");
                fs::create_dir_all(&kept).map_err(no)?;
                fs::rename(&place, kept.join(format!("{}-{now}", self.id))).map_err(no)?;
            }
            fs::rename(&new, &place).map_err(no)
        };
        let done = write();
        let _ = fs::remove_dir_all(&aside);
        done.map(|()| place)
    }
}

/// Only reads the code: nothing in it is run.
fn check(code: &str) -> Result<(), String> {
    const READ: &str = "import ast, sys
try:
    tree = ast.parse(sys.stdin.buffer.read(), 'gizmo.py')
except (SyntaxError, ValueError) as e:
    sys.exit(f'line {getattr(e, \"lineno\", None)}: {e}')
if not any(isinstance(n, ast.FunctionDef) and n.name == 'run' and len(n.args.args) == 2 for n in tree.body):
    sys.exit('it needs a function run(inputs, out)')
";
    let no = |e: std::io::Error| format!("python3 can't be started: {e}");
    let mut child = Command::new("python3").args(["-I", "-c", READ]).current_dir("/").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(no)?;
    if let Some(mut to) = child.stdin.take() {
        let _ = to.write_all(code.as_bytes());
    }
    let done = child.wait_with_output().map_err(no)?;
    if done.status.success() { Ok(()) } else { Err(format!("the code is not right: {}", String::from_utf8_lossy(&done.stderr).trim())) }
}
