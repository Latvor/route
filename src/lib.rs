//! Read-only family routing in manifest order.
mod manifest_path;
mod prose_table;
pub mod pystring;
pub mod value;
use manifest_path::{admit_definition, clean, definition_path_end, resolve, slash};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use value::{PyString, Value as V};

pub type Result<T> = std::result::Result<T, String>;
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub fn matches(t: &str, q: &str) -> bool {
    t == "*"
        || q == "*"
        || t == q
        || t.starts_with(&format!("{q}/"))
        || q.starts_with(&format!("{t}/"))
}
fn string(v: &V) -> PyString {
    match v {
        V::String(s) => s.clone(),
        V::Null => "None".into(),
        V::Bool(b) => if *b { "True" } else { "False" }.into(),
        V::Number(n) => n.to_python_string().into(),
        _ => v.to_string().into(),
    }
}
fn truth(v: &V) -> bool {
    match v {
        V::Null => false,
        V::Bool(b) => *b,
        V::String(s) => !s.is_empty(),
        V::Array(a) => !a.is_empty(),
        V::Object(m) => !m.is_empty(),
        V::Number(n) => n.as_f64() != Some(0.0),
    }
}
fn arr(v: &V) -> Vec<V> {
    v.as_array().cloned().unwrap_or_default()
}
fn default(v: &V, k: &str, d: V) -> V {
    v.get(k).cloned().unwrap_or(d)
}
fn read_bounded(p: &Path) -> std::io::Result<Vec<u8>> {
    let file = fs::File::open(p)?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("file exceeds {MAX_FILE_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}
fn load(p: &Path) -> Result<V> {
    let bytes = read_bounded(p).map_err(|e| e.to_string())?;
    value::from_slice(&bytes).map_err(|e| e.to_string())
}
fn brief(key: &PyString, f: &V) -> V {
    json!({"id":key,"name":default(f,"name",json!("")),"kind":default(f,"kind",json!("observer")),"layer":f["layer"],"status":default(f,"status",json!("active")),"artifact_types":default(f,"artifact_types",json!([])),"path":f["_path"],"calibration":f["calibration"]["status"]})
}

/// Read the existing prose API; the routing entry also preserves checked-regex errors.
pub fn prose(path: &Path) -> Option<Vec<V>> {
    read_prose(path, None).ok().flatten()
}
fn read_prose(path: &Path, root: Option<&Path>) -> Result<Option<Vec<V>>> {
    if let Some(root) = root
        && let Ok(canon_path) = fs::canonicalize(path)
    {
        let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
        if !canon_path.starts_with(&canon_root) {
            return Err("family path escapes manifest root via symlink".into());
        }
    }
    let bytes = match read_bounded(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Err(e.to_string()),
        Err(_) => return Ok(None),
    };
    match String::from_utf8(bytes) {
        Ok(text) => prose_table::prose_rows(&text),
        Err(_) => Ok(None),
    }
}
/// List in manifest order. Extended JSON preserves numeric spelling, even bare
/// NaN and Infinity and -Infinity. Keys are repo/id. Only absent repo inherits the index
/// value. Null and zero give None and 0. Strings stay literal, scalar 1E2
/// becomes 100.0, and containers retain compact JSON spelling even in limits.
/// The last duplicate replaces the first in place.
///
/// Before filtering, both modes check paths for all usable IDs. Even on POSIX,
/// both slash styles separate components and any ASCII drive prefix fails.
pub fn route(typ: &str, layer: Option<&str>, index: &str, include_reference: bool) -> Result<V> {
    route_points(&typ.into(), layer, &index.into(), include_reference)
}
/// Like [`route`], with code-point strings for the type and index.
pub fn route_points(
    typ: &PyString,
    layer: Option<&str>,
    index: &PyString,
    include_reference: bool,
) -> Result<V> {
    let mut limits = Vec::new();
    let families = load_families(index, false, &mut limits)?;
    route_families(typ, layer, index, include_reference, &families, limits)
}

type Family = (PyString, PathBuf, V);
/// Families by key, first occurrence; load_families emits each key once.
type FamilyIndex<'a> = std::collections::HashMap<&'a PyString, &'a V>;
/// Collected observers in first-encounter order, indexed by family key.
#[derive(Default)]
struct Observers {
    rows: Vec<(V, BTreeSet<PyString>)>,
    position: std::collections::HashMap<PyString, usize>,
}

fn load_families(
    index: &PyString,
    require_unique_families: bool,
    limits: &mut Vec<PyString>,
) -> Result<Vec<Family>> {
    let index_os = index.to_os();
    let input = load(Path::new(&index_os))?;
    if input.as_object().is_none() {
        return Err("index must be object".into());
    }
    if !input["manifests"].is_array() {
        return Err("index manifests must be array".into());
    }
    let absolute = std::path::absolute(&index_os).map_err(|e| e.to_string())?;
    let base = absolute.parent().ok_or("index parent missing")?;
    let mut families: Vec<Family> = Vec::new();
    let mut position = std::collections::HashMap::new();
    for entry in arr(&input["manifests"]) {
        let path = entry["path"]
            .as_pystr()
            .ok_or("manifest entry path must be a string")?;
        let path = path.to_os();
        let mp = if Path::new(&path).is_absolute() {
            PathBuf::from(&path)
        } else {
            clean(&base.join(&path))
        };
        let manifest = match load(&mp) {
            Ok(v) => v,
            Err(e) => {
                limits.push(if !mp.exists() {
                    PyString::format(
                        "manifest not found: {} ({})",
                        &[
                            PyString::from_os(mp.as_os_str()),
                            string(&default(&entry, "repo", json!("?"))),
                        ],
                    )
                } else {
                    PyString::format(
                        "manifest unreadable: {} ({})",
                        &[PyString::from_os(mp.as_os_str()), e.into()],
                    )
                });
                continue;
            }
        };
        let Some(entries) = manifest["families"].as_array() else {
            limits.push(PyString::format(
                "manifest families must be an array: {}",
                &[PyString::from_os(mp.as_os_str())],
            ));
            continue;
        };
        let repo = string(&default(
            &manifest,
            "repo",
            default(&entry, "repo", json!("?")),
        ));
        let root = default(&manifest, "root", json!("."));
        let root = root
            .as_pystr()
            .ok_or("manifest root must be string")?
            .to_os();
        let root = Path::new(&root);
        let root = if root.is_absolute() {
            root.to_owned()
        } else {
            clean(&mp.parent().ok_or("manifest parent missing")?.join(root))
        };
        for mut f in entries.iter().cloned() {
            if f.as_object().is_none() {
                return Err("family must be object".into());
            }
            let Some(id) = f["id"].as_pystr().filter(|id| !id.is_empty()) else {
                limits.push(PyString::format(
                    "manifest family has no nonempty string ID: {}",
                    &[PyString::from_os(mp.as_os_str())],
                ));
                continue;
            };
            let key = PyString::format("{}/{}", &[repo.clone(), id.clone()]);
            f["_path"] = json!(slash(&resolve(
                &root,
                f["path"].as_pystr().unwrap_or(&PyString::default())
            )?));
            if let Some(&i) = position.get(&key) {
                if require_unique_families {
                    return Err("manifest declares a duplicate family ID".into());
                }
                let (_, old_root, old) = &mut families[i];
                *old_root = root.clone();
                *old = f
            } else {
                position.insert(key.clone(), families.len());
                families.push((key, root.clone(), f))
            }
        }
    }
    Ok(families)
}

fn handoff_rows(
    key: &PyString,
    fam_root: &Path,
    f: &V,
    limits: &mut Vec<PyString>,
) -> Result<(Vec<V>, &'static str)> {
    if f["hand_offs"].is_null() {
        Ok((
            read_prose(
                Path::new(
                    &f["_path"]
                        .as_pystr()
                        .unwrap_or(&PyString::default())
                        .to_os(),
                ),
                Some(fam_root),
            )?
            .unwrap_or_else(|| {
                limits.push(PyString::format(
                    "{}: no hand_offs field and no readable section 6 table in {}",
                    &[key.clone(), string(&f["_path"])],
                ));
                vec![]
            }),
            "prose table",
        ))
    } else {
        let rows = f["hand_offs"]
            .as_array()
            .ok_or("hand_offs must be an array")?;
        Ok((rows.clone(), "declared"))
    }
}

fn resolve_handoff(
    key: &PyString,
    r: V,
    source: &str,
    families: &FamilyIndex,
    observers: &mut Observers,
    limits: &mut Vec<PyString>,
) -> Result<V> {
    use std::collections::hash_map::Entry;
    if source == "prose table" {
        for note in arr(&r["range_limits"]) {
            limits.push(PyString::format(
                "{}: hand-off '{}': {}",
                &[key.clone(), string(&r["interim"]), string(&note)],
            ));
        }
    }
    if !r.is_null() && r.as_object().is_none() {
        return Err("hand-off must be object".into());
    }
    let mut row = r.clone();
    row["select"] = if truth(&r["observers"]) {
        default(&r, "select", json!("all"))
    } else {
        r["select"].clone()
    };
    row["source"] = default(&r, "source", json!(source));
    row["observers"] = json!([]);
    if !truth(&r["observers"]) && !truth(&r["judge"]) && !truth(&r["judged_by_text"]) {
        limits.push(PyString::format(
            "{}: hand-off '{}' names neither observers nor a judge",
            &[key.clone(), string(&r["interim"])],
        ))
    }
    if !r["observers"].is_null() && !r["observers"].is_array() {
        return Err("hand-off observers must be an array".into());
    }
    for oid in arr(&r["observers"]) {
        row["observers"].as_array_mut().unwrap().push(oid.clone());
        let oid = oid.as_pystr().ok_or("observer id must be string")?;
        let Some(&o) = families.get(oid) else {
            limits.push(PyString::format(
                "{}: hand-off '{}' names {}, which is not in the index",
                &[key.clone(), string(&r["interim"]), oid.clone()],
            ));
            continue;
        };
        if default(o, "kind", json!("observer")) != "observer" {
            limits.push(PyString::format(
                "{}: hand-off '{}' names {}, whose kind is not observer",
                &[key.clone(), string(&r["interim"]), oid.clone()],
            ));
            continue;
        }
        if o["status"] == "reference" {
            limits.push(PyString::format(
                "{} is a reference family (a source copy kept for lineage), named by {}",
                &[oid.clone(), key.clone()],
            ))
        }
        let pos = match observers.position.entry(oid.to_owned()) {
            Entry::Occupied(slot) => *slot.get(),
            Entry::Vacant(slot) => {
                let mut b = brief(oid, o);
                b["packet_builder"] = o["assembler"].clone();
                b["named_by"] = json!([]);
                observers.rows.push((b, BTreeSet::new()));
                *slot.insert(observers.rows.len() - 1)
            }
        };
        let (named, sources) = &mut observers.rows[pos];
        named["named_by"]
            .as_array_mut()
            .unwrap()
            .push(json!({"assembler":key,"interim":r["interim"],"select":row["select"]}));
        sources.insert(string(&row["source"]));
    }
    row.as_object_mut()
        .ok_or("hand-off must be object")?
        .retain(|_, v| !v.is_null());
    Ok(row)
}

fn assemble(
    family: &Family,
    families: &FamilyIndex,
    observers: &mut Observers,
    limits: &mut Vec<PyString>,
) -> Result<V> {
    let (key, fam_root, f) = family;
    let (rows, source) = handoff_rows(key, fam_root, f, limits)?;
    let out_rows = rows
        .into_iter()
        .map(|row| resolve_handoff(key, row, source, families, observers, limits))
        .collect::<Result<Vec<_>>>()?;
    let mut b = brief(key, f);
    b["runs"] = f["assembler"].clone();
    b["hand_offs_source"] = json!(source);
    b["hand_offs"] = json!(out_rows);
    Ok(b)
}

fn route_families(
    typ: &PyString,
    layer: Option<&str>,
    index: &PyString,
    include_reference: bool,
    families: &[Family],
    mut limits: Vec<PyString>,
) -> Result<V> {
    let usable = |f: &V| include_reference || f["status"] != "reference";
    let matching = |f: &V| {
        arr(&f["artifact_types"]).iter().any(|v| {
            v.as_pystr().is_some_and(|t| {
                t == "*"
                    || typ == "*"
                    || t == typ
                    || t.starts_with(&PyString::format("{}/", std::slice::from_ref(typ)))
                    || typ.starts_with(&PyString::format("{}/", std::slice::from_ref(t)))
            })
        })
    };
    let drawn = |kind: &str| {
        families
            .iter()
            .filter(|(_, _, f)| {
                default(f, "kind", json!("observer")) == kind
                    && usable(f)
                    && layer.is_none_or(|l| f["layer"] == l)
                    && matching(f)
            })
            .collect::<Vec<_>>()
    };
    let mut by_key = FamilyIndex::with_capacity(families.len());
    for (k, _, f) in families {
        by_key.entry(k).or_insert(f);
    }
    let mut observers = Observers::default();
    let assemblers = families
        .iter()
        .filter(|(_, _, f)| f["kind"] == "assembler" && usable(f) && matching(f))
        .map(|family| assemble(family, &by_key, &mut observers, &mut limits))
        .collect::<Result<Vec<_>>>()?;
    let obs: Vec<V> = if assemblers.is_empty() {
        drawn("observer")
            .iter()
            .map(|(k, _, f)| {
                let mut b = brief(k, f);
                b["packet_builder"] = f["assembler"].clone();
                b["named_by"] = json!([]);
                b["source"] = json!(["artifact type draw (no assembler for this type)"]);
                b
            })
            .collect()
    } else {
        observers
            .rows
            .into_iter()
            .map(|(mut b, s)| {
                b["source"] = json!(s);
                b
            })
            .collect()
    };
    let producers: Vec<_> = drawn("producer")
        .iter()
        .map(|(k, _, f)| brief(k, f))
        .collect();
    let packets: Vec<_> = drawn("packet-builder")
        .iter()
        .map(|(k, _, f)| {
            let mut b = brief(k, f);
            b["runs"] = f["assembler"].clone();
            b
        })
        .collect();
    Ok(
        json!({"artifact_type":typ,"layer":layer,"index":index.clone().slashes(),"assemblers":assemblers,"observers":obs,"producers":producers,"packet_builders":packets,"limits":limits}),
    )
}
/// Select an active observer by exact [`route`] key. Duplicate IDs, limits,
/// ineligibility and invalid definitions fail before receipt validation.
/// Require a strict OS-normalized descendant, rejecting Windows root/device
/// aliases and detected link escapes. A missing file is allowed. A suffix like
/// `:12#s` becomes `definition_selector`. Selection proves no read or delivery.
///
/// Bare NaN, Infinity or -Infinity nested anywhere in the selected v1 receipt
/// cause an error (CLI exit 2, empty stdout). Strings, unselected data and
/// valid numbers like 1e400 are exempt. Projected lone surrogates take
/// precedence during CLI encoding (UnicodeEncodeError, exit 1).
pub fn dispatch_observer(
    typ: &PyString,
    layer: Option<&str>,
    index: &PyString,
    observer_id: &PyString,
) -> Result<V> {
    let mut limits = Vec::new();
    let families = load_families(index, true, &mut limits)?;
    let route = route_families(typ, layer, index, false, &families, limits)?;
    let limits = route["limits"].as_array().expect("route emits limits");
    if !limits.is_empty() {
        let detail = limits
            .iter()
            .map(string)
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        return Err(format!("incomplete route: {}", detail.join("; ")));
    }
    let mut observer = route["observers"]
        .as_array()
        .expect("route emits observers")
        .iter()
        .find(|row| {
            row["id"].as_pystr() == Some(observer_id)
                && row["kind"] == "observer"
                && row["status"] == "active"
        })
        .cloned()
        .ok_or("selected observer is not eligible")?;
    let (root, definition) = families
        .iter()
        .find(|(id, _, _)| id == observer_id)
        .and_then(|(_, root, family)| Some((root, family["path"].as_pystr()?)))
        .ok_or("selected observer has no definition path")?;
    let end = definition_path_end(definition)?;
    if end == 0 {
        return Err("selected observer has no definition path".into());
    }
    admit_definition(root, definition)?;
    if end < definition.len() {
        observer["definition_selector"] = json!(definition.slice(end..definition.len()));
    }
    let receipt = json!({
        "schema": "artifact-route/observer-dispatch/v1",
        "completion": "complete",
        "artifact_type": typ,
        "layer": layer,
        "index": route["index"],
        "observer": observer,
    });
    receipt.into_dispatch_receipt()
}
pub fn text(r: &V) -> PyString {
    let f = PyString::format;
    let mut out = vec![f(
        "artifact type {}{}:",
        &[
            string(&r["artifact_type"]),
            if truth(&r["layer"]) {
                f(", layer {}", &[string(&r["layer"])])
            } else {
                "".into()
            },
        ],
    )];
    for a in arr(&r["assemblers"]) {
        out.push(f(
            "  assembler {} ({}; hand-offs {})",
            &[
                string(&a["id"]),
                string(&a["status"]),
                string(&a["hand_offs_source"]),
            ],
        ));
        for h in arr(&a["hand_offs"]) {
            let join = |v: &V| PyString::join(&arr(v).iter().map(string).collect::<Vec<_>>(), ", ");
            let mut who = if truth(&h["observers"]) {
                join(&h["observers"])
            } else {
                f(
                    "judge: {}",
                    &[string(if truth(&h["judge"]) {
                        &h["judge"]
                    } else {
                        &h["judged_by_text"]
                    })],
                )
            };
            if truth(&h["tool"]) {
                who.append(&f(" ({})", &[string(&h["tool"])]))
            }
            if truth(&h["perspectives"]) {
                who.append(&f(" [perspectives {}]", &[join(&h["perspectives"])]))
            }
            out.push(f(
                "    {}: {}{}{}",
                &[
                    string(&h["interim"]),
                    who,
                    if h["select"] == "bearing" {
                        " [select bearing]".into()
                    } else {
                        "".into()
                    },
                    if h["source"] != "declared" {
                        f(" ({})", &[string(&h["source"])])
                    } else {
                        "".into()
                    },
                ],
            ));
        }
    }
    if arr(&r["assemblers"]).is_empty() {
        out.push("  no assembler for this type; observers drawn by artifact type".into())
    }
    out.push(
        format!(
            "  observers: {}; producers: {}; packet builders: {}",
            arr(&r["observers"]).len(),
            arr(&r["producers"]).len(),
            arr(&r["packet_builders"]).len()
        )
        .into(),
    );
    for limit in arr(&r["limits"]) {
        out.push(f("  limit: {}", &[string(&limit)]))
    }
    PyString::join(&out, "\n")
}
