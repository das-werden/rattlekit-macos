// Modified by das-werden for native macOS support in rattlekit-macos.
//! The settings, from `initializationOptions` or the `rattle` section of the client's configuration.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// VS Code sends a path that isn't set as `""`, and sends every setting again right after the start.
fn path_or_none<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| !s.trim().is_empty()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// `bazel run //pkg:name.dev`: a cached trial.
    Dev,
    /// `bazel build //pkg:name`: the verdict.
    Build,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Opt in to the native macOS standalone driver, bypassing Bazel.
    #[serde(deserialize_with = "path_or_none")]
    pub macos_root: Option<String>,
    pub macos_python: String,
    /// The Bazel (or Bazelisk) command.
    pub bazel: String,
    pub proof_mode: Mode,
    pub proof_on_save: bool,
    /// Run `rattle build --unproved` on a copy as you type.
    pub check_on_change: bool,
    /// The `rattle` compiler, for the check as you type. Found under the Rattle module by default.
    #[serde(deserialize_with = "path_or_none")]
    pub compiler: Option<String>,
    /// Extra arguments for Bazel, like `--config=ci`.
    pub bazel_args: Vec<String>,
    /// Run checks under `nice -n N` when above 0.
    pub niceness: u8,
    pub timeout_secs: u64,
    pub code_lens: bool,
    /// Run rattle-lint's static rules on open files.
    pub lint: bool,
    /// Rattle's formatter, `rattle_format`. Found, or built, in the Rattle checkout by default.
    #[serde(deserialize_with = "path_or_none")]
    pub formatter: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            macos_root: None,
            macos_python: "/opt/homebrew/bin/python3".into(),
            bazel: "bazel".into(),
            proof_mode: Mode::Dev,
            proof_on_save: true,
            check_on_change: true,
            compiler: None,
            bazel_args: Vec::new(),
            niceness: 0,
            timeout_secs: 900,
            code_lens: true,
            lint: true,
            formatter: None,
        }
    }
}

impl Config {
    /// Reads each setting on its own, so that one with a wrong value takes its default and leaves
    /// the others alone. Also gives what to tell the user of those.
    pub fn read(value: &Value) -> (Config, Vec<String>) {
        let defaults = match serde_json::to_value(Config::default()) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        };
        let (mut good, mut problems) = (defaults.clone(), Vec::new());
        for (name, default) in &defaults {
            // A client may send `null` for one that isn't set.
            let Some(given) = value.get(name).filter(|v| !v.is_null()) else { continue };
            let mut one = Map::new();
            one.insert(name.clone(), given.clone());
            if serde_json::from_value::<Config>(Value::Object(one)).is_ok() {
                good.insert(name.clone(), given.clone());
            } else {
                problems.push(format!("The setting `rattle.{name}` can't be {given}, so its default is used: {default}."));
            }
        }
        (serde_json::from_value(Value::Object(good)).unwrap_or_default(), problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_wrong_setting_spoils_no_other() {
        let (c, problems) = Config::read(&json!({"timeoutSecs": -1, "proofOnSave": false, "proofMode": "fast", "bazel": "bz", "niceness": null, "compiler": "", "server": {"path": ""}}));
        assert!(!c.proof_on_save && c.bazel == "bz");
        assert_eq!((c.timeout_secs, c.proof_mode, c.niceness, c.compiler), (900, Mode::Dev, 0, None));
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.contains(&"The setting `rattle.timeoutSecs` can't be -1, so its default is used: 900.".to_string()));
        assert_eq!(Config::read(&json!({})), (Config::default(), Vec::new()));
        assert_eq!(Config::read(&json!({"proofMode": "build"})).0.proof_mode, Mode::Build);
    }
}
