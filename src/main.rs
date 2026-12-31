use artifact_route::pystring::PyString;
use artifact_route::value::Value;
use machine_config::{EnvPolicy, MachinePaths};
use std::env;
use std::io::Write;

struct RouteArgs {
    typ: PyString,
    layer: Option<PyString>,
    index: PyString,
    reference: bool,
    json: bool,
    dispatch: Option<PyString>,
}

fn default_index() -> Result<PyString, String> {
    if let Some(path) = env::var_os("ROUTE_INDEX") {
        return Ok(PyString::from_os(&path));
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let path = MachinePaths::load_adjacent_to(&exe, true)
        .and_then(|paths| paths.get_absolute_path("ROUTE_INDEX", EnvPolicy::FileOnly))
        .map_err(|_| "cannot read ROUTE_INDEX from machine-paths.conf")?
        .ok_or("select --index or ROUTE_INDEX")?;
    Ok(PyString::from_os(path.as_os_str()))
}

fn parse_args(mut args: impl Iterator<Item = PyString>) -> Result<Option<RouteArgs>, String> {
    let mut index = None;
    let mut typ = None;
    let mut layer = None;
    let mut reference = false;
    let mut json = false;
    let mut dispatch = None;
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .find('=')
            .map(|i| (arg.slice(0..i), Some(arg.slice(i + 1..arg.len()))))
            .unwrap_or((arg.clone(), None));
        match flag.as_str().unwrap_or("") {
            "--help" | "-h" => {
                if inline.is_some() {
                    return Err(format!("flag does not take a value: {}", arg.quote(true)));
                }
                return Ok(None);
            }
            "--index" => {
                index = Some(
                    inline
                        .or_else(|| args.next())
                        .ok_or("--index requires a value")?,
                )
            }
            "--dispatch-observer" => {
                if dispatch.is_some() {
                    return Err("select exactly one dispatch observer".into());
                }
                dispatch = Some(
                    inline
                        .or_else(|| args.next())
                        .filter(|id| !id.is_empty())
                        .ok_or("--dispatch-observer requires an ID")?,
                );
            }
            "--layer" => {
                layer = Some(
                    inline
                        .or_else(|| args.next())
                        .ok_or("--layer requires a value")?,
                )
            }
            "--include-reference" => {
                if inline.is_some() {
                    return Err(format!("flag does not take a value: {}", arg.quote(true)));
                }
                reference = true;
            }
            "--json" => {
                if inline.is_some() {
                    return Err(format!("flag does not take a value: {}", arg.quote(true)));
                }
                json = true;
            }
            _ if !arg.starts_scalar("-") && typ.is_none() => typ = Some(arg),
            _ => return Err(format!("unrecognized argument: {}", arg.quote(true))),
        }
    }
    let typ = typ.ok_or("artifact type required")?;
    if layer.as_ref().is_some_and(|l| {
        ![
            Some("artifact_quality"),
            Some("alignment"),
            Some("exploration"),
        ]
        .contains(&l.as_str())
    }) {
        return Err("invalid layer".into());
    }
    let index = match index {
        Some(path) => path,
        None => default_index()?,
    };
    Ok(Some(RouteArgs {
        typ,
        layer,
        index,
        reference,
        json,
        dispatch,
    }))
}

fn render(result: &Value, json: bool) -> Result<String, String> {
    const ENCODING_ERROR: &str = "UnicodeEncodeError: utf-8 cannot encode isolated surrogate";
    if json {
        if result.has_lone() {
            return Err(ENCODING_ERROR.into());
        }
        Ok(result.pretty(false))
    } else {
        let text = artifact_route::text(result);
        if text.has_lone() {
            return Err(ENCODING_ERROR.into());
        }
        Ok(text.to_string())
    }
}

fn run() -> Result<(), String> {
    let args = env::args_os().skip(1).map(|arg| PyString::from_os(&arg));
    let Some(RouteArgs {
        typ,
        layer,
        index,
        reference,
        json,
        dispatch,
    }) = parse_args(args)?
    else {
        println!(
            "route TYPE [--index INDEX] [--layer LAYER] [--include-reference] [--json | --dispatch-observer ID]\nIndex precedence: --index, ROUTE_INDEX in the environment, then ROUTE_INDEX in machine-paths.conf beside the executable."
        );
        return Ok(());
    };
    let layer = layer.as_ref().and_then(PyString::as_str);
    let r = if let Some(observer_id) = dispatch.as_ref() {
        artifact_route::dispatch_observer(&typ, layer, &index, observer_id)?
    } else {
        artifact_route::route_points(&typ, layer, &index, reference)?
    };
    let output = render(&r, json || dispatch.is_some())?;
    let output = format!("{output}\n");
    #[cfg(windows)]
    let output = output.replace("\r\n", "\n").replace('\n', "\r\n");
    std::io::stdout()
        .lock()
        .write_all(output.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("route: {e}");
        std::process::exit(if e.starts_with("UnicodeEncodeError:") {
            1
        } else {
            2
        })
    }
}
