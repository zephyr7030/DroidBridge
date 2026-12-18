//! Carries `release-config.properties`, the one source of the release identity, into the Runtime,
//! which checks the signed release manifest itself on both editions.

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set");
    // rust/crates/runtime -> rust/crates -> rust -> the repository root.
    let config = std::path::Path::new(&manifest)
        .ancestors()
        .nth(3)
        .expect("the crate manifest lies inside the repository")
        .join("release-config.properties");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", config.display());
    let text = std::fs::read_to_string(&config).expect("release-config.properties is readable");
    for (key, variable) in [
        ("github_owner", "DROIDBRIDGE_GITHUB_OWNER"),
        ("github_repo", "DROIDBRIDGE_GITHUB_REPO"),
        ("manifest_url", "DROIDBRIDGE_RELEASE_MANIFEST_URL"),
        ("release_key_id", "DROIDBRIDGE_RELEASE_KEY_ID"),
        (
            "release_public_key_base64",
            "DROIDBRIDGE_RELEASE_PUBLIC_KEY",
        ),
    ] {
        let value = text
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("release-config.properties names {key}"))
            .trim();
        println!("cargo:rustc-env={variable}={value}");
    }
}
