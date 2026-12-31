//! What Homebrew noted about an app when it installed it.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{Access, access};
use rustix::process::getuid;
use serde_json::Value;

use crate::Error;

/// Where Homebrew keeps what it installed, on Apple silicon and on Intel.
const FOLDERS: [&str; 2] = ["/opt/homebrew/Caskroom", "/usr/local/Caskroom"];

/// Fails if Homebrew needs an administrator to uninstall `cask`, which put `app` there. It calls the system's own `sudo`,
/// which nir can't answer, and would stop halfway.
pub(crate) fn check(cask: &str, app: &Path) -> Result<(), Error> {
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
  if needs_administrator(&note, |path| path.exists()) || is_locked(app, getuid().as_raw()) {
    Err(Error::Homebrew)
  } else {
    Ok(())
  }
}

/// Whether `app` holds something the person, whose id is `person`, can't delete. An app that updates
/// itself as the administrator may leave folders like that.
fn is_locked(app: &Path, person: u32) -> bool {
  let writable = |folder: &Path| access(folder, Access::WRITE_OK | Access::EXEC_OK).is_ok();
  if !app.parent().is_some_and(writable) {
    return true;
  }
  let mut folders = vec![app.to_path_buf()];
  while let Some(folder) = folders.pop() {
    let Ok(about) = folder.symlink_metadata() else {
      continue;
    };
    if !about.is_dir() {
      continue;
    }
    // Homebrew opens up the ones the person owns.
    let own = about.uid() == person;
    let Ok(entries) = std::fs::read_dir(&folder) else {
      if own {
        continue;
      }
      return true;
    };
    let mut empty = true;
    for entry in entries.flatten() {
      empty = false;
      if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
        folders.push(entry.path());
      }
    }
    if !own && !empty && !writable(&folder) {
      return true;
    }
  }
  false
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
    // Code of the cask, which the receipt only names.
    "uninstall_preflight" | "uninstall_postflight" => true,
    "uninstall_preflight_steps" | "uninstall_postflight_steps" => {
      asks(value)
        || any(value, &|key, value| {
          let kind = value.as_str().unwrap_or_default();
          key == "type" && ["delete_keychain_certificate", "set_ownership"].contains(&kind)
        })
    }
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
  any(value, &|key, value| {
    key == "sudo" && !matches!(value, Value::Bool(false) | Value::Null)
  })
}

/// Whether `test` holds for a key and its value anywhere in `value`.
fn any(value: &Value, test: &dyn Fn(&str, &Value) -> bool) -> bool {
  match value {
    Value::Array(values) => values.iter().any(|value| any(value, test)),
    Value::Object(values) => values
      .iter()
      .any(|(key, value)| test(key, value) || any(value, test)),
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
          {"postflight": null}, {"uninstall_postflight_steps": [{"steps": [{"type": "remove"}]}]},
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
      r#"[{"uninstall_preflight": null}]"#,
      r#"[{"uninstall_postflight": null}]"#,
      r#"[{"uninstall_postflight_steps": [{"steps": [{"type": "set_ownership"}]}]}]"#,
      r#"[{"uninstall_preflight_steps": [{"steps": [{"type": "delete_keychain_certificate"}]}]}]"#,
      r#"[{"keyboard_layout": ["a"]}]"#,
      "null",
    ] {
      assert!(needs(artifacts), "{artifacts}");
    }
  }

  #[test]
  fn an_app_with_a_folder_of_someone_else_is_locked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("nir-locked-{}", std::process::id()));
    let inner = dir.join("A.app/Contents");
    std::fs::create_dir_all(&inner).expect("a folder for the test");
    let person = getuid().as_raw();
    let close = |mode| {
      std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(mode)).expect("the mode")
    };
    let app = dir.join("A.app");
    close(0o555);
    // With another id, what the person owns looks like someone else's.
    let empty = is_locked(&app, person + 1);
    close(0o755);
    std::fs::write(inner.join("file"), "").expect("a file");
    let open = is_locked(&app, person + 1);
    close(0o555);
    let (own, other) = (is_locked(&app, person), is_locked(&app, person + 1));
    close(0o755);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((empty, open, own, other), (false, false, false, true));
    assert!(is_locked(Path::new("/Library/A.app"), person));
  }
}
