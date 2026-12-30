//! What Homebrew noted about an app when it installed it.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::Error;

/// Where Homebrew keeps what it installed, on Apple silicon and on Intel.
const FOLDERS: [&str; 2] = ["/opt/homebrew/Caskroom", "/usr/local/Caskroom"];

/// Fails if Homebrew needs an administrator to uninstall `cask`. It calls the system's own `sudo`,
/// which nir can't answer, and would stop halfway.
pub(crate) fn check(cask: &str) -> Result<(), Error> {
  let note = |folder: &&str| -> PathBuf {
    let folder = Path::new(folder).join(cask);
    folder.join(".metadata/INSTALL_RECEIPT.json")
  };
  let note = FOLDERS
    .iter()
    .map(note)
    .find_map(|path| std::fs::read(path).ok())
    .filter(|_| !cask.is_empty() && !cask.contains('/'))
    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    .ok_or(Error::Unreadable("the Homebrew installation receipt"))?;
  if needs_administrator(&note, |path| path.exists()) {
    Err(Error::Homebrew)
  } else {
    Ok(())
  }
}

/// Whether uninstalling takes an administrator. What is not known counts as if it did.
fn needs_administrator(note: &Value, exists: impl Fn(&Path) -> bool) -> bool {
  let Some(artifacts) = note["uninstall_artifacts"].as_array() else {
    return true;
  };
  let mut parts = artifacts.iter().filter_map(Value::as_object).flatten();
  parts.any(|(kind, value)| match kind.as_str() {
    // Mole runs Homebrew without it.
    "zap" => false,
    "keyboard_layout" => true,
    "uninstall" => {
      let mut steps = list(value).iter().filter_map(Value::as_object).flatten();
      steps.any(|(step, value)| match step.as_str() {
        "quit" | "signal" | "login_item" | "trash" | "rmdir" | "on_upgrade" => false,
        "script" | "early_script" => asks(value),
        "launchctl" => list(value).iter().any(|service| {
          let Some(service) = service.as_str().filter(|service| !service.contains('*')) else {
            return true;
          };
          ["LaunchAgents", "LaunchDaemons"].iter().any(|folder| {
            exists(
              &Path::new("/Library")
                .join(folder)
                .join(format!("{service}.plist")),
            )
          })
        }),
        _ => true,
      })
    }
    _ => asks(value),
  })
}

/// Homebrew writes a list of one without the list.
fn list(value: &Value) -> &[Value] {
  value
    .as_array()
    .map_or(std::slice::from_ref(value), Vec::as_slice)
}

/// Whether anything in `value` says it uses `sudo`.
fn asks(value: &Value) -> bool {
  match value {
    Value::Array(values) => values.iter().any(asks),
    Value::Object(values) => values.iter().any(|(key, value)| {
      (key == "sudo" && !matches!(value, Value::Bool(false) | Value::Null)) || asks(value)
    }),
    _ => false,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn needs(artifacts: &str) -> bool {
    let note = format!(r#"{{"uninstall_artifacts": {artifacts}}}"#);
    let note = serde_json::from_str(&note).expect("the test writes good JSON");
    needs_administrator(&note, |path| path.ends_with("LaunchDaemons/here.plist"))
  }

  #[test]
  fn an_app_that_only_quits_and_goes_needs_no_administrator() {
    assert!(!needs(
      r#"[{"uninstall": [{"quit": "a.b", "script": {"executable": "x", "sudo": false}}]},
          {"app": ["A.app"]}, {"binary": ["a", {"target": "b"}]},
          {"uninstall": [{"launchctl": "gone"}]},
          {"zap": [{"delete": "/Library/A"}]}]"#
    ));
  }

  #[test]
  fn what_touches_the_system_or_is_not_known_needs_one() {
    for artifacts in [
      r#"[{"uninstall": [{"pkgutil": "a.b"}]}]"#,
      r#"[{"uninstall": [{"delete": "/Library/A"}]}]"#,
      r#"[{"uninstall": {"kext": "a.b"}}]"#,
      r#"[{"uninstall": [{"launchctl": ["gone", "here"]}]}]"#,
      r#"[{"uninstall": [{"launchctl": "a.*"}]}]"#,
      r#"[{"uninstall": [{"script": {"executable": "x", "sudo": true}}]}]"#,
      r#"[{"uninstall": [{"something_new": "a"}]}]"#,
      r#"[{"uninstall_preflight_steps": [{"steps": [{"sudo": "if_needed"}]}]}]"#,
      r#"[{"keyboard_layout": ["a"]}]"#,
      "null",
    ] {
      assert!(needs(artifacts), "{artifacts}");
    }
  }
}
