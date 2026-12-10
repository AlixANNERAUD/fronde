//! Starting at login, with an XDG autostart entry (a `.desktop` file in the user's
//! `autostart` directory).

use anyhow::Context as _;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Where the entry goes: `$XDG_CONFIG_HOME/autostart`, else `~/.config/autostart`. A relative
/// variable is ignored, as the XDG base directory rules say.
pub fn file(config_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    let base = match config_home {
        Some(path) if path.is_absolute() => path,
        _ => home.filter(|home| home.is_absolute())?.join(".config"),
    };
    Some(base.join("autostart/fronde.desktop"))
}

/// The entry that starts `program` hidden. `None` for a path that an entry cannot hold.
pub fn entry(program: &Path) -> Option<String> {
    let program = program.to_str()?;
    if program.contains(char::is_control) {
        return None;
    }
    // Two layers of the Desktop Entry rules: the quoted argument of `Exec` escapes these with a
    // backslash, then a string value doubles every backslash. `%` starts a field code.
    let mut quoted = String::new();
    for character in program.chars() {
        match character {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            other => quoted.push(other),
        }
    }
    Some(format!(
        "[Desktop Entry]\nType=Application\nName=Fronde\nExec=\"{quoted}\" {}\nTerminal=false\n",
        crate::HIDDEN
    ))
}

/// Writes the entry for `program` in `file`, or removes it.
pub fn set(file: &Path, program: &Path, enabled: bool) -> anyhow::Result<()> {
    if !enabled {
        return match fs::remove_file(file) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(error).with_context(|| format!("cannot remove {}", file.display()))
            }
            _ => Ok(()),
        };
    }
    let text = entry(program)
        .with_context(|| format!("cannot write {program:?} in an autostart entry"))?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    fs::write(file, text).with_context(|| format!("cannot write {}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_follows_the_configuration_directory() {
        let home = Some(PathBuf::from("/home/a"));
        assert_eq!(
            file(None, home.clone()).unwrap(),
            Path::new("/home/a/.config/autostart/fronde.desktop")
        );
        assert_eq!(
            file(Some("/c".into()), home.clone()).unwrap(),
            Path::new("/c/autostart/fronde.desktop")
        );
        assert_eq!(
            file(Some("relative".into()), home.clone()),
            file(None, home)
        );
        assert_eq!(file(None, None), None);
    }

    #[test]
    fn the_program_is_quoted() {
        let exec = |program: &str| {
            let entry = entry(Path::new(program)).unwrap();
            let line = entry
                .lines()
                .find(|line| line.starts_with("Exec="))
                .unwrap();
            line.to_owned()
        };
        assert_eq!(
            exec("/usr/bin/fronde-desktop"),
            r#"Exec="/usr/bin/fronde-desktop" --hidden"#
        );
        assert_eq!(
            exec(r#"/a b/$x "y" 100%\"#),
            r#"Exec="/a b/\\$x \\"y\\" 100%%\\\\" --hidden"#
        );
        assert_eq!(entry(Path::new("/a\nExec=evil")), None);
    }

    #[test]
    fn enabling_writes_the_entry_and_disabling_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("autostart/fronde.desktop");
        let program = Path::new("/opt/Fronde.AppImage");
        set(&file, program, true).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), entry(program).unwrap());
        set(&file, program, false).unwrap();
        assert!(!file.exists());
        set(&file, program, false).unwrap();
    }
}
