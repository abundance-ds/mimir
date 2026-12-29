fn main() {
    let target = std::env::var("TARGET").unwrap();
    let script = "../scripts/prepare-github-cli.mjs";
    println!("cargo:rerun-if-changed={script}");
    let status = std::process::Command::new("node")
        .args([script, &target])
        .status()
        .expect("Node.js is required to prepare Mimir's bundled GitHub helper");
    assert!(status.success(), "Could not prepare Mimir's GitHub helper");
    tauri_build::build()
}
