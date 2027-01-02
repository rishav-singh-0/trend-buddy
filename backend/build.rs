use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

fn fingerprint(path: &Path, hash: &mut DefaultHasher) {
    if path.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            fingerprint(&path, hash);
        }
    } else {
        path.file_name().hash(hash);
        fs::read(path).unwrap().hash(hash);
    }
}

fn main() {
    let strategies = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("strategies");
    println!("cargo:rerun-if-changed={}", strategies.display());
    let mut entries = fs::read_dir(&strategies)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    entries.sort();
    let mut modules = String::new();
    let mut historical = String::new();
    let mut builds = String::new();
    println!("cargo:rerun-if-changed=Cargo.lock");
    for (index, path) in entries.into_iter().enumerate() {
        if !path.join("Cargo.toml").is_file() {
            continue;
        }
        let src = path.join("src");
        let has_scheduled = src.join("backtest.rs").is_file();
        let has_historical = src.join("historical_backtest.rs").is_file();
        if has_scheduled {
            let name = path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .replace('-', "_");
            modules.push_str(&format!("use {name} as strategy_{index};\n"));
        } else if has_historical {
            let library = src.join("lib.rs");
            modules.push_str(&format!(
                "#[allow(dead_code)] #[path = {library:?}] mod strategy_{index};\n"
            ));
        }
        if has_scheduled {
            let mut hash = DefaultHasher::new();
            for input in [
                &src,
                &path.join("Cargo.toml"),
                &strategies.join("core/src"),
                &strategies.join("core/Cargo.toml"),
                &PathBuf::from("Cargo.lock"),
            ] {
                fingerprint(input, &mut hash);
            }
            builds.push_str(&format!(
                "(\"{:016x}\", &strategy_{index}::backtest::BACKTEST),\n",
                hash.finish()
            ));
        }
        if has_historical {
            historical.push_str(&format!(
                "&strategy_{index}::historical_backtest::BACKTEST,\n"
            ));
        }
    }
    modules.push_str(&format!(
        "pub(crate) const CLOSE_BUILDS: &[(&str, &CloseBacktest)] = &[{builds}];\n\
         pub(crate) const HISTORICAL: &[&HistoricalBacktest] = &[{historical}];\n"
    ));
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("strategies.rs"),
        modules,
    )
    .unwrap();
}
