use crate::value::{PyString, Value as V};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};

type Result<T> = std::result::Result<T, String>;

fn line_suffix_rx() -> &'static python_codepoints::regex::Regex {
    static RX: OnceLock<python_codepoints::regex::Regex> = OnceLock::new();
    RX.get_or_init(|| python_codepoints::regex::Regex::new(r":\d+$").expect("constant pattern"))
}
pub(super) fn definition_path_end(path: &PyString) -> Result<usize> {
    let end = path.find('#').unwrap_or(path.len());
    Ok(line_suffix_rx()
        .find(&path.slice(0..end))?
        .map_or(end, |m| m.start))
}
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(part.as_os_str()),
        }
    }
    out
}
pub(super) fn location(base: &Path, path: &PyString) -> PathBuf {
    let path = PathBuf::from(path.to_os());
    if path.is_absolute() {
        path
    } else {
        clean(&base.join(path))
    }
}

/// An index can name sibling directories for discovery, for example
/// `"discovery_roots": ["../definitions"]`. Only the index can grant this
/// access. Dispatch always uses the original manifest root.
pub(super) fn family_path(
    root: &Path,
    path: &PyString,
    extra: Option<&V>,
) -> Result<(PathBuf, PathBuf)> {
    if let Some(roots) = extra
        && path.starts_scalar("../")
    {
        let parent = root.parent().ok_or("missing discovery parent")?;
        for dir in roots.as_array().ok_or("discovery_roots must be an array")? {
            let name = dir
                .as_str()
                .and_then(|s| s.strip_prefix("../"))
                .ok_or("expected a sibling discovery directory")?;
            if name.split('/').any(|part| {
                matches!(part, "" | "." | "..") || part.contains(['\\', ':', '#', '\0'])
            }) {
                return Err("invalid discovery directory".into());
            }
            let prefix = format!("../{name}/");
            if path.starts_scalar(&prefix) {
                let base = resolve(parent, &name.into())?;
                let canonical = fs::canonicalize(parent).map_err(|e| e.to_string())?;
                let expected = name.split('/').fold(canonical, |p, part| p.join(part));
                if !base.is_dir() || fs::canonicalize(&base).map_err(|e| e.to_string())? != expected
                {
                    return Err("discovery directory must not redirect".into());
                }
                let member = path.slice(prefix.chars().count()..path.len());
                admit_definition(&base, &member)?;
                let file = resolve(&base, &member)?;
                return Ok((base, file));
            }
        }
    }
    Ok((root.to_owned(), resolve(root, path)?))
}

fn has_drive_prefix(pts: &[u32]) -> bool {
    pts.len() >= 2
        && u8::try_from(pts[0]).is_ok_and(|b| b.is_ascii_alphabetic())
        && pts[1] == u32::from(b':')
}
fn resolve(root: &Path, rel: &PyString) -> Result<PathBuf> {
    if rel.points().contains(&0) {
        return Err("family path contains embedded NUL".into());
    }
    let sliced = rel.slice(0..definition_path_end(rel)?);
    let pts = sliced.points();
    if pts.is_empty() {
        return Ok(root.to_owned());
    }
    // Enforce platform-independent containment on both Windows and Unix/Linux:
    // reject leading `/` or `\`, and reject ASCII drive prefixes (`X:...`) even on POSIX
    // where `std::path::Path` treats `\` and `X:` as ordinary filename bytes.
    if pts[0] == u32::from(b'/') || pts[0] == u32::from(b'\\') || has_drive_prefix(pts) {
        return Err("family path must be relative to manifest root".into());
    }
    let normalized = sliced.slashes();
    let rel_os = normalized.to_os();
    let rel_path = Path::new(&rel_os);
    if rel_path.is_absolute() {
        return Err("family path must be relative to manifest root".into());
    }
    let mut segments = Vec::new();
    for part in rel_path.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(seg) => {
                if has_drive_prefix(PyString::from_os(seg).points())
                    || Path::new(seg)
                        .components()
                        .any(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
                {
                    return Err("family path must be relative to manifest root".into());
                }
                segments.push(seg);
            }
            Component::ParentDir => {
                if segments.pop().is_none() {
                    return Err("family path escapes manifest root".into());
                }
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err("family path must be relative to manifest root".into());
            }
        }
    }
    let clean_root = clean(root);
    let mut out = clean_root.clone();
    for seg in segments {
        out.push(seg);
    }
    if !out.starts_with(&clean_root) {
        return Err("family path escapes manifest root".into());
    }
    Ok(out)
}
pub(super) fn slash(p: &Path) -> PyString {
    PyString::from_os(p.as_os_str()).slashes()
}

const LINK_ESCAPE: &str = "family path escapes manifest root via symlink";
/// Admit a dispatch definition only when it stays strictly inside the
/// OS-normalized manifest root (not equal to the root and not escaping via
/// drive segments, Win32 root/device aliases, symlinks, or junctions). A
/// definition file that does not exist yet stays admissible.
pub(super) fn admit_definition(root: &Path, definition: &PyString) -> Result<()> {
    let mut prefix = clean(root);
    let resolved = resolve(root, definition)?;
    let Ok(below) = resolved.strip_prefix(&prefix) else {
        return Err("family path escapes manifest root".into());
    };
    if below.as_os_str().is_empty() {
        return Err("selected observer has no definition path".into());
    }
    let abs_root = std::path::absolute(&prefix).map_err(|e| e.to_string())?;
    let abs_resolved = std::path::absolute(&resolved).map_err(|e| e.to_string())?;
    if abs_resolved == abs_root {
        return Err("selected observer has no definition path".into());
    }
    if !abs_resolved.starts_with(&abs_root) {
        return Err("family path escapes manifest root".into());
    }
    let canon_root = existing_canonical(&prefix)?;
    for segment in below.components() {
        prefix.push(segment);
        let abs_prefix = std::path::absolute(&prefix).map_err(|e| e.to_string())?;
        if !abs_prefix.starts_with(&abs_root) {
            return Err("family path escapes manifest root".into());
        }
        if let Some(ref canon_root) = canon_root
            && existing_canonical(&prefix)?.is_some_and(|canon| !canon.starts_with(canon_root))
        {
            return Err(LINK_ESCAPE.into());
        }
    }
    Ok(())
}
/// Canonicalize an existing entry; `None` when nothing exists there. A link
/// whose target cannot be canonicalized is refused.
fn existing_canonical(path: &Path) -> Result<Option<PathBuf>> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(None);
    };
    match fs::canonicalize(path) {
        Ok(canon) => Ok(Some(canon)),
        Err(_) if meta.file_type().is_symlink() => Err(LINK_ESCAPE.into()),
        Err(_) => Ok(None),
    }
}
