use std::fs;

// Commands come straight from generate_handler! so the ACL manifest cannot drift from lib.rs.
fn handler_commands(src: &str) -> Vec<String> {
    let Some(i) = src.find("generate_handler![") else { return vec![] };
    let rest = &src[i + "generate_handler![".len()..];
    let body = &rest[..rest.find(']').unwrap_or(rest.len())];
    body.split(',')
        .map(|c| c.trim().rsplit("::").next().unwrap_or("").to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

fn main() {
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed=capabilities/default.json");
    let cmds = handler_commands(&fs::read_to_string("src/lib.rs").expect("src/lib.rs"));
    // Fail loudly: a command without its permission would be silently rejected at runtime.
    let cap = fs::read_to_string("capabilities/default.json").expect("capabilities/default.json");
    for c in &cmds {
        let perm = format!("\"allow-{}\"", c.replace('_', "-"));
        assert!(cap.contains(&perm), "capabilities/default.json is missing {perm} for command `{c}`");
    }
    // leaked: the API wants &'static str and the script exits right after
    let refs: &'static [&'static str] = Vec::leak(cmds.into_iter().map(|c| &*c.leak()).collect());
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(refs)),
    )
    .expect("tauri build failed");
}
