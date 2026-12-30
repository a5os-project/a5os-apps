use std::{env, process::Command};

fn main() {
    // Let uninstalled Cargo builds use the same schema as the desktop package.
    println!("cargo:rerun-if-changed=org.a5os.appearance.gschema.xml");
    assert!(
        Command::new("glib-compile-schemas")
            .args(["--strict", "--targetdir"])
            .arg(env::var_os("OUT_DIR").unwrap())
            .arg(".")
            .status()
            .expect("glib-compile-schemas")
            .success()
    );
}
