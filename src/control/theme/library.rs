//! The CLI and the picker use the same resolver. Only the CLI may import
//! an explicit path. The app receives a validated local ID over its socket.
use super::{Error, Skin, ThemeKey};
use crate::ui::theme::{
    Design,
    pack::{self, Source},
};
use serde_json::{Value, json};
use std::path::Path;

fn row(theme: &Design) -> Value {
    json!({
        "key": theme.key, "name": theme.name, "guide": theme.guide.name,
        "role": theme.guide.role, "base":theme.id, "graphs":theme.graphs,
        "custom":matches!(theme.key,ThemeKey::Local(_))
    })
}

pub(super) fn catalog(as_json: bool) -> String {
    let mut themes = Skin::ALL.map(|s| row(&s.design())).to_vec();
    let mut issues = Vec::new();
    match pack::installed() {
        Ok(keys) => {
            for key in keys {
                match key.load() {
                    Ok(design) => themes.push(row(&design)),
                    Err(error) => issues.push(json!({"key":key, "error":error})),
                }
            }
        }
        Err(error) => issues.push(json!({"key":"Themes", "error":error})),
    }
    if as_json {
        return json!({"schema_version":1,"command":"list","version":env!("CARGO_PKG_VERSION"),
            "theme_schema":1,"default":Skin::default(),"themes":themes,"issues":issues})
        .to_string();
    }
    let mut lines = Vec::new();
    for row in themes {
        let field = |id: &str| row[id].as_str().unwrap_or_default();
        let tag = if row["custom"] == true {
            " (local)"
        } else if field("key") == Skin::default().key() {
            " (default)"
        } else {
            ""
        };
        lines.push(format!(
            "{:<14} {:<18} {} · {}{tag}",
            field("key"),
            field("name"),
            field("guide"),
            field("role")
        ));
    }
    for issue in issues {
        lines.push(format!(
            "{} · {}",
            issue["key"].as_str().unwrap_or_default(),
            issue["error"].as_str().unwrap_or_default()
        ));
    }
    lines.join("\n")
}

pub(super) fn select(value: &str) -> Result<ThemeKey, &'static str> {
    if let Some(skin) = Skin::parse(value) {
        return Ok(skin.into());
    }
    // Local IDs cannot shadow a preset ID or voice. Check IDs before
    // resolving aliases, which would decode the artwork of every preset.
    let keys = pack::installed();
    if let Ok(keys) = &keys
        && let Some(key) = keys.iter().find(|k| k.key().eq_ignore_ascii_case(value))
    {
        return Ok(*key);
    }
    if let Some(skin) = Skin::ALL.into_iter().find(|s| {
        s.name().eq_ignore_ascii_case(value) || s.guide().name().eq_ignore_ascii_case(value)
    }) {
        return Ok(skin.into());
    }
    let keys = keys.map_err(|_| "Cannot read the Themes folder.")?;
    let mut matches = keys.into_iter().filter(|key| {
        key.load().is_ok_and(|theme| {
            theme.name.eq_ignore_ascii_case(value) || theme.guide.name.eq_ignore_ascii_case(value)
        })
    });
    let key = matches.next().ok_or(Skin::USAGE)?;
    if matches.next().is_some() {
        return Err("Several themes match that name. Choose an ID from winres theme list.");
    }
    Ok(key)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Edit {
    New {
        id: String,
        base: Skin,
        out: Option<String>,
    },
    Validate(String),
    Install {
        path: String,
        preview: bool,
    },
}

impl Edit {
    pub fn parse(
        action: &str,
        mut args: impl Iterator<Item = impl AsRef<str>>,
    ) -> Result<Self, &'static str> {
        const USAGE: &str =
            "Choose a theme ID or folder and check options with winres theme --help.";
        let mut next = || args.next().map(|s| s.as_ref().to_owned());
        let value = next()
            .filter(|v| !v.is_empty() && !v.starts_with('-'))
            .ok_or(USAGE)?;
        match action {
            "new" => {
                let mut base = None;
                let mut out = None;
                while let Some(flag) = next() {
                    let value = next()
                        .filter(|s| !s.is_empty() && !s.starts_with('-'))
                        .ok_or(USAGE)?;
                    match flag.as_str() {
                        "--base" if base.is_none() => {
                            base = Some(
                                Skin::parse(&value)
                                    .ok_or("Choose a built-in base from winres theme list.")?,
                            );
                        }
                        "--out" if out.is_none() => out = Some(value),
                        _ => return Err(USAGE),
                    }
                }
                Ok(Self::New {
                    id: value,
                    base: base.unwrap_or_default(),
                    out,
                })
            }
            "validate" if next().is_none() => Ok(Self::Validate(value)),
            "install" => {
                let preview = match next().as_deref() {
                    None => false,
                    Some("--dry-run") if next().is_none() => true,
                    _ => return Err(USAGE),
                };
                Ok(Self::Install {
                    path: value,
                    preview,
                })
            }
            _ => Err(USAGE),
        }
    }

    pub fn run(self, as_json: bool) -> Result<String, Error> {
        let invalid = |err| (1, err);
        let write_error = |err| (2, err);
        let (command, design, preview, installed) = match self {
            Self::New { id, base, out } => {
                let source = Source::starter(&id, base).map_err(invalid)?;
                source
                    .write(out.as_deref().map(Path::new), false)
                    .map_err(write_error)?;
                ("new", source.design, false, out.is_none())
            }
            Self::Validate(value) => {
                let (design, installed) = match ThemeKey::parse(&value) {
                    Some(ThemeKey::Preset(skin)) => (Design::builtin(skin), true),
                    Some(key) => (Source::installed(key).map_err(invalid)?.design, true),
                    None => (
                        Source::open(Path::new(&value)).map_err(invalid)?.design,
                        false,
                    ),
                };
                ("validate", design, false, installed)
            }
            Self::Install { path, preview } => {
                let source = Source::open(Path::new(&path)).map_err(invalid)?;
                source.write(None, preview).map_err(write_error)?;
                ("install", source.design, preview, !preview)
            }
        };
        let warnings = design.warnings();
        if as_json {
            let mut data = row(&design);
            data["schema_version"] = 1.into();
            data["command"] = command.into();
            data["dry_run"] = preview.into();
            data["installed"] = installed.into();
            data["changed"] = (command != "validate" && !preview).into();
            data["warnings"] = json!(warnings);
            data["revision"] = format!("{:016x}", design.revision).into();
            Ok(data.to_string())
        } else {
            let label = match (command, preview) {
                ("validate", _) => "Valid",
                ("new", _) => "Created",
                (_, true) => "Ready to install",
                _ => "Installed",
            };
            let mut summary = format!(
                "{label} · {} ({}) · {} · based on {}",
                design.name,
                design.key.key(),
                design.guide.name(),
                design.id.name()
            );
            if command == "new" && installed {
                summary.push_str(&format!(
                    "\nEdit %LOCALAPPDATA%/WinRes/Themes/{}/theme.json",
                    design.key.key()
                ));
            }
            for warning in warnings {
                summary.push_str(&format!("\nWarning · {warning}"));
            }
            Ok(summary)
        }
    }
}
