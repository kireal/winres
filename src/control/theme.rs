//! Local control for people and skills. A failed live update never falls
//! back to editing preferences under the running app.
mod library;
use super::{Command, Reply, directory, exchange, settings};
use crate::ui::{Skin, ThemeKey};
use library::{Edit, catalog};
use serde_json::json;
use std::{io, path::Path};

pub(super) const USAGE: &str = "WinRes · themes and companions

  winres theme list [--json]
  winres theme status [--json]
  winres theme set ID [--dry-run] [--json]
  winres theme new ID [--base BUILTIN] [--out NEW_FOLDER] [--json]
  winres theme validate ID|./FOLDER|FILE.json [--json]
  winres theme install FOLDER|FILE.json [--dry-run] [--json]

New copies the chosen preset and its PNGs under %LOCALAPPDATA%/WinRes/Themes/ID
or in a new folder supplied with --out. Install copies only the manifest and referenced
PNGs. Neither command overwrites a folder or switches the current theme.
Use set again after edits to reload the file and its images.

Use an ID, quoted theme name or companion name from the list.
Set applies now and saves for the next launch. If WinRes is closed,
it saves the choice without starting the app. A dry run changes nothing.
All commands accept --private. No measurements or host names are returned.";

type Error = (i32, String);
const UNAVAILABLE: &str = "Cannot confirm the theme. Check winres theme status before retrying.";
const LEGACY: &str = "The running WinRes does not support themes. Open WinRes 0.6.2 or later.";

fn unavailable() -> Error {
    (3, UNAVAILABLE.into())
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    List,
    Status,
    Set(ThemeKey, bool),
    Edit(Edit),
}

fn parse(args: &[String]) -> Result<Action, &'static str> {
    let mut args = args
        .iter()
        .map(String::as_str)
        .filter(|s| !matches!(*s, "--private" | "--json"));
    let action = match args.next() {
        Some("list") => Action::List,
        None | Some("status") => Action::Status,
        Some("set") => {
            let value = args.next().ok_or(Skin::USAGE)?;
            let skin = library::select(value)?;
            let dry_run = match args.next() {
                None => false,
                Some("--dry-run") => true,
                _ => return Err("Unexpected theme option. Run winres theme --help."),
            };
            Action::Set(skin, dry_run)
        }
        Some(cmd @ ("new" | "validate" | "install")) => {
            return Edit::parse(cmd, args).map(Action::Edit);
        }
        _ => return Err("Unknown theme command. Run winres theme --help."),
    };
    if args.next().is_some() {
        return Err("Unexpected theme option. Run winres theme --help.");
    }
    Ok(action)
}

fn reply(answer: super::Answer) -> Result<settings::Status, Error> {
    match answer {
        Ok(Reply::Settings(status)) if status.theme.is_some() => Ok(status),
        Ok(Reply::Settings(_)) => Err((2, LEGACY.into())),
        Ok(Reply::Viewer(_) | Reply::Restored(_)) => Err(unavailable()),
        Err(message) => Err((2, message)),
    }
}

// Only a missing listener on a read-only probe may select next-launch mode.
// A Windows pipe has one owner. Never create an edit lock on status or dry run.
fn active(dir: &Path) -> Result<Option<settings::Status>, Error> {
    match exchange(dir, &Command::Settings(settings::Request::default())) {
        Ok(answer) => Ok(Some(reply(answer)?)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            match crate::platform::check_dir(dir) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(unavailable()),
                Ok(()) => Ok(None),
            }
        }
        Err(_) => Err(unavailable()),
    }
}

pub(super) fn run(args: &[String], as_json: bool) -> Result<String, Error> {
    let action = parse(args).map_err(|e| (1, e.to_owned()))?;
    if action == Action::List {
        return Ok(catalog(as_json));
    }
    if let Action::Edit(edit) = action {
        return edit.run(as_json);
    }
    let dir = directory().map_err(|_| unavailable())?;
    let live = active(&dir)?;
    let mut saved = ThemeKey::saved().map_err(|e| (3, e.to_owned()))?;
    let mut changed = false;
    let mut would_change = false;
    let mut fallback = false;
    let (command, theme, dry_run, name, guide, revision) =
        if let Action::Set(target, preview) = action {
            let design = target.load().map_err(|e| (1, e))?;
            if live.is_some() {
                let request = settings::Request {
                    settings: settings::Operation::Configure,
                    theme: Some(target),
                    dry_run: preview,
                    ..Default::default()
                };
                let state =
                    reply(exchange(&dir, &Command::Settings(request)).map_err(|_| unavailable())?)?;
                if state.theme != Some(target)
                    || state.dry_run != preview
                    || state.custom != settings::Custom::for_design(&design)
                {
                    return Err(unavailable());
                }
                changed = state.changed;
                would_change = state.would_change;
            } else if preview {
                would_change = target != saved;
            } else {
                changed = target.save().map_err(|e| (2, e.to_owned()))?;
                would_change = changed;
            }
            if !preview {
                saved = ThemeKey::saved().map_err(|_| unavailable())?;
                if saved != target {
                    return Err(unavailable());
                }
            }
            (
                "set",
                target,
                preview,
                design.name.clone(),
                design.guide.name.clone(),
                settings::Custom::for_design(&design).map(|d| d.revision),
            )
        } else if let Some(state) = &live {
            let (name, guide) = state.labels().ok_or_else(unavailable)?;
            (
                "status",
                state.theme.ok_or_else(unavailable)?,
                false,
                name.into(),
                guide.into(),
                state.custom.as_ref().map(|d| d.revision.clone()),
            )
        } else {
            let design = saved.load().unwrap_or_else(|_| {
                fallback = true;
                Skin::default().design()
            });
            (
                "status",
                design.key,
                false,
                design.name.clone(),
                design.guide.name.clone(),
                settings::Custom::for_design(&design).map(|d| d.revision),
            )
        };
    if as_json {
        return Ok(json!({
            "schema_version":1, "command":command, "theme":theme, "name":name,
            "guide":guide, "running":live.is_some(), "saved_theme":saved,
            "changed":changed, "would_change":would_change, "dry_run":dry_run,
            "revision":revision,"fallback":fallback
        })
        .to_string());
    }
    let scope = if live.is_some() {
        "Running"
    } else {
        "Next launch"
    };
    let prefix = if dry_run { "Preview · " } else { "" };
    let mut out = format!("{prefix}{scope} · {name} · {guide} ({})", theme.key());
    if theme != saved {
        out.push_str(&format!(" · Saved {}", saved.key()));
    }
    if fallback {
        out.push_str(" (unavailable)");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_and_picker_accept_the_same_keys_names_and_guides() {
        let catalog: serde_json::Value = serde_json::from_str(&catalog(true)).unwrap();
        assert_eq!(catalog["default"], Skin::default().key());
        let themes = catalog["themes"].as_array().unwrap();
        assert_eq!(themes.len(), Skin::ALL.len());
        for (id, row) in Skin::ALL.into_iter().zip(themes) {
            for field in ["key", "name", "guide"] {
                let args = [
                    "set".into(),
                    row[field].as_str().unwrap().into(),
                    "--dry-run".into(),
                ];
                assert_eq!(parse(&args), Ok(Action::Set(id.into(), true)));
            }
        }
        for invalid in [
            "set",
            "set --dry-run",
            "set unknown",
            "set terminal",
            "set dash",
            "set night extra",
            "set cascade --byte off",
            "list --dry-run",
            "status studio",
            "change quill",
            "new sky --base missing",
            "validate ./sky extra",
            "install ./sky --force",
            "new sky --out x --out y",
        ] {
            assert!(
                parse(
                    &invalid
                        .split_whitespace()
                        .map(String::from)
                        .collect::<Vec<_>>()
                )
                .is_err()
            );
        }
    }

    #[test]
    fn older_apps_never_report_a_fictitious_default_theme() {
        let legacy = serde_json::json!({"view":"this-pc","interval_ms":1000,"monitor":"swarm",
            "recording":"load","byte":true,"local_containers":false,"paused":false,
            "dry_run":false,"changed":false,"would_change":false});
        let state: settings::Status = serde_json::from_value(legacy).unwrap();
        assert_eq!(state.theme, None);
        let data: serde_json::Value = serde_json::from_str(&settings::format(
            &settings::Request::default(),
            &state,
            true,
        ))
        .unwrap();
        assert!(data["theme"].is_null() && data["guide"].is_null());
        assert_eq!(reply(Ok(Reply::Settings(state))).unwrap_err().0, 2);
    }
}
